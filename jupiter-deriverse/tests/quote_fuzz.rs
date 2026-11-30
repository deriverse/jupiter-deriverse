//! Quote-vs-engine fuzz across markets and sides.
//!
//! Not a `#[test]`: the target is declared `harness = false`, so this is an
//! ordinary binary with its own `main`. Run it with
//!
//! ```bash
//! cargo test --release --test quote_fuzz
//! RAYON_NUM_THREADS=4 cargo test --release --test quote_fuzz -- --log
//! ```
//!
//! Every (market, side) pair is cut into chunks and all of them go into a
//! single rayon pool at once, so a job with a small sample space cannot leave
//! workers idle while another finishes - work-stealing balances across markets
//! and sides, not only within one.

use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

use anyhow::Result;
use rayon::{ThreadPoolBuilder, prelude::*};
use solana_pubkey::Pubkey;

mod harness;

use harness::{
    LocalProgram, Snapshot,
    constants::{CB_BTC, SOL, USDC, USDT},
    fixture::{Fixture, Prepared},
    liquidity::{Liquidity, liquidity},
    run_test::{CaseResult, HEADER, Notes, case},
    samples::SampleSpace,
};

/// Chunks per worker. Only a balancing knob now: workers pull chunks from a
/// shared cursor, so this no longer decides how many fixtures get built.
const CHUNKS_PER_THREAD: usize = 1;

/// Where the amounts both sides declined are written, relative to the crate.
/// Only this target writes it: `cargo test` runs test binaries concurrently,
/// so a shared path would be a race.
const DECLINES: &str = "fuzz-reports/declines.txt";

/// Every amount from zero to here is tried one atom at a time; past it the
/// remaining budget is spread evenly to the upper bound.
///
/// `Market::tests` is per side, so the run is `3 markets * 2 sides * tests`.
/// At a sustained 12,568 cases/s on ten threads, 1.25M per side is ~7.5M cases
/// and about ten minutes.
const DENSE_BAND: u64 = 10_000;

/// The upper bound is the market's absorbable input plus this much headroom,
/// so the space reaches just past what can actually trade.
const HEADROOM: f64 = 1.01;

#[derive(Clone, Copy)]
pub struct Market {
    pub name: &'static str,
    pub asset_mint: Pubkey,
    pub crncy_mint: Pubkey,
    /// Cases per side. Must exceed `DENSE_BAND`, which the dense band spends.
    pub tests: usize,
}

impl Market {
    pub const SOL_USDC: Self = Self {
        name: "SOL/USDC",
        asset_mint: SOL,
        crncy_mint: USDC,
        tests: 1_250_000,
    };

    pub const CB_BTC_USDC: Self = Self {
        name: "cbBTC/USDC",
        asset_mint: CB_BTC,
        crncy_mint: USDC,
        tests: 1_250_000,
    };

    pub const USDT_USDC: Self = Self {
        name: "USDT/USDC",
        asset_mint: USDT,
        crncy_mint: USDC,
        tests: 1_250_000,
    };

    /// Every market the committed snapshot holds.
    pub const ALL: [Self; 3] = [Self::SOL_USDC, Self::CB_BTC_USDC, Self::USDT_USDC];
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Buy,
    Sell,
}

impl Side {
    pub const BOTH: [Self; 2] = [Self::Buy, Self::Sell];

    fn mints(self, market: &Market) -> (Pubkey, Pubkey) {
        match self {
            Self::Buy => (market.crncy_mint, market.asset_mint),
            Self::Sell => (market.asset_mint, market.crncy_mint),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Buy => "crncy -> asset",
            Self::Sell => "asset -> crncy",
        }
    }

    /// Buying pays currency, selling pays the asset, so each side has its own
    /// ceiling.
    fn max_input(self, liquidity: &Liquidity) -> u64 {
        match self {
            Self::Buy => liquidity.buy,
            Self::Sell => liquidity.sell,
        }
    }
}

pub struct Job {
    pub market: Market,
    pub side: Side,
    pub space: SampleSpace,
}

impl Job {
    pub fn new(market: Market, side: Side, space: SampleSpace) -> Self {
        Self {
            market,
            side,
            space,
        }
    }

    /// Both sides of a market, each bounded by what that side can absorb.
    pub fn both_sides(market: Market, liquidity: &Liquidity, tests: usize) -> Result<Vec<Self>> {
        Side::BOTH
            .into_iter()
            .map(|side| {
                Ok(Self::new(
                    market,
                    side,
                    space(side.max_input(liquidity), tests)?,
                ))
            })
            .collect()
    }

    fn label(&self) -> String {
        format!("{} {}", self.market.name, self.side.label())
    }
}

struct Task<'a> {
    job: usize,
    amounts: &'a [u64],
}

/// A finished chunk, folded on the worker and tagged so the pieces can be put
/// back in amount order: workers draw tasks in whatever order they come free.
///
/// Folded rather than carried back per case: a `CaseResult` is ~72 bytes, so
/// ten million of them would be most of a gigabyte held twice over while
/// regrouping. Only the few that have something to say survive the chunk.
struct Done {
    task: usize,
    job: usize,
    cases: usize,
    peak_compute_units: u64,
    mismatches: Vec<String>,
    declined: Vec<u64>,
    /// Only populated under `--log`, which is for small runs.
    rows: Vec<String>,
}

impl Done {
    fn fold(&mut self, result: CaseResult) {
        self.cases += 1;
        self.peak_compute_units = self.peak_compute_units.max(result.compute_units);

        if let Some(row) = result.row {
            self.rows.push(row);
        }
        if let Some(mismatch) = result.mismatch {
            self.mismatches.push(mismatch);
        }
        if let Some(amount) = result.declined {
            self.declined.push(amount);
        }
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let log = args.iter().any(|arg| arg == "--log");

    // `--tests N` overrides every market's budget, for a quick pass.
    let override_tests: Option<usize> = args
        .iter()
        .position(|arg| arg == "--tests")
        .and_then(|at| args.get(at + 1))
        .map(|value| value.parse())
        .transpose()?;

    // One read, reused for every market's ceiling; the jobs build their own
    // fixtures on the workers.
    let state = Snapshot::committed()?.into_mollusk_with(&[LocalProgram::contract()])?;
    let mut jobs = Vec::new();

    for market in Market::ALL {
        let liquidity = liquidity(&state, &market.asset_mint, &market.crncy_mint)?;
        let tests = override_tests.unwrap_or(market.tests);

        println!(
            "{name:<12} px {px:<16} cap +/-{cap:<15} absorbs {buy} crncy / {sell} asset{similar}",
            name = market.name,
            px = liquidity.market_px,
            cap = liquidity.price_cap,
            buy = liquidity.buy,
            sell = liquidity.sell,
            similar = if liquidity.similar_assets {
                "  (similar assets)"
            } else {
                ""
            },
        );

        jobs.extend(Job::both_sides(market, &liquidity, tests)?);
    }

    drop(state);

    fuzz(&jobs, log)
}

/// Step 1 across the dense band, then the rest of the budget spread evenly out
/// to `max_input * HEADROOM`.
///
/// The dense band spends `DENSE_BAND` of the budget, so the coarse step is
/// whatever is left of the range divided by whatever is left of the budget.
fn space(max_input: u64, tests: usize) -> Result<SampleSpace> {
    let dense = DENSE_BAND as usize;

    anyhow::ensure!(
        tests > dense,
        "{tests} cases cannot cover a {dense}-wide dense band; raise `tests`",
    );

    let upper = (max_input as f64 * HEADROOM) as u64;

    anyhow::ensure!(
        upper > DENSE_BAND,
        "a side absorbing only {max_input} is narrower than the \
         {DENSE_BAND}-wide dense band",
    );

    let coarse = ((upper - DENSE_BAND) / (tests - dense) as u64).max(1);

    let mut space = SampleSpace::new(0, upper);
    space.add_rule(1, dense).add_rule(coarse, tests - dense);

    Ok(space)
}

fn fuzz(jobs: &[Job], log: bool) -> Result<()> {
    let amounts: Vec<Vec<u64>> = jobs.iter().map(|job| job.space.iter().collect()).collect();
    let total: usize = amounts.iter().map(Vec::len).sum();

    let threads = rayon::current_num_threads();
    let chunk = total.div_ceil(threads * CHUNKS_PER_THREAD).max(1);

    let tasks: Vec<Task<'_>> = amounts
        .iter()
        .enumerate()
        .flat_map(|(job, amounts)| {
            amounts
                .chunks(chunk)
                .map(move |amounts| Task { job, amounts })
        })
        .collect();

    println!(
        "{total} cases over {} jobs, {} tasks, {threads} threads",
        jobs.len(),
        tasks.len(),
    );
    for job in jobs {
        println!("  {}", job.label());
    }

    let pool = ThreadPoolBuilder::new().num_threads(threads).build()?;

    // One `Fixture` per chunk, and one chunk per thread, so the snapshot is
    // read exactly `threads` times. `map_init` cannot promise that: its state
    // is created per work-split, and rayon re-arms splitting on every steal,
    // so it built over a thousand fixtures for this run.
    let builds = AtomicUsize::new(0);

    let finished: Vec<Done> = pool.install(|| {
        tasks
            .par_iter()
            .enumerate()
            .map(|(index, task)| -> Result<Done> {
                let job = &jobs[task.job];
                let (input_mint, output_mint) = job.side.mints(&job.market);

                // `Mollusk` is neither `Send` nor `Sync`, so it cannot be
                // shared: a chunk builds its own and keeps it for the chunk.
                let fixture = Fixture::load_market(job.market.asset_mint, job.market.crncy_mint)?;
                builds.fetch_add(1, Ordering::Relaxed);

                let mut prepared = Prepared::from_fixture(&fixture, input_mint, output_mint)?;

                let label = job.label();
                let mut done = Done {
                    task: index,
                    job: task.job,
                    cases: 0,
                    peak_compute_units: 0,
                    mismatches: Vec::new(),
                    declined: Vec::new(),
                    rows: Vec::new(),
                };

                for &amount in task.amounts {
                    done.fold(case(&mut prepared, &label, amount, log)?);
                }

                Ok(done)
            })
            .collect::<Result<Vec<_>>>()
    })?;

    println!("fixtures built: {}", builds.load(Ordering::Relaxed));

    report(jobs, &amounts, finished, log, total)
}

fn report(
    jobs: &[Job],
    amounts: &[Vec<u64>],
    mut finished: Vec<Done>,
    log: bool,
    total: usize,
) -> Result<()> {
    // Chunks were created in amount order per job, so ordering by task index
    // restores it.
    finished.sort_by_key(|done| done.task);

    let mut mismatches = Notes::default();
    let mut declined: Vec<(String, Vec<u64>)> = Vec::new();

    for (index, job) in jobs.iter().enumerate() {
        let chunks = finished.iter().filter(|done| done.job == index);

        let mut cases = 0;
        let mut peak_compute_units = 0;
        let mut job_declined = Vec::new();

        println!("\n{} - {} cases", job.label(), amounts[index].len());
        if log {
            println!("{HEADER}");
        }

        for chunk in chunks {
            cases += chunk.cases;
            peak_compute_units = peak_compute_units.max(chunk.peak_compute_units);

            for row in &chunk.rows {
                println!("{row}");
            }
            for mismatch in &chunk.mismatches {
                mismatches.note(mismatch.clone());
            }
            job_declined.extend(chunk.declined.iter().copied());
        }

        println!("peak compute units: {peak_compute_units}");

        // Every amount must have produced a verdict, or a chunk went missing.
        anyhow::ensure!(
            cases == amounts[index].len(),
            "{}: {cases} verdicts for {} amounts",
            job.label(),
            amounts[index].len(),
        );

        declined.push((job.label(), job_declined));
    }

    println!();

    let path = write_declines(&declined)?;
    let count: usize = declined.iter().map(|(_, amounts)| amounts.len()).sum();

    if count == 0 {
        println!("no cases where both declined");
    } else {
        println!("{count} cases where both declined -> {}", path.display());
    }

    mismatches.assert_empty(total);

    Ok(())
}

/// The amounts quote and engine both refused, one per line under a header per
/// job. Written even when empty, so a stale file from an earlier run is never
/// mistaken for this one's.
fn write_declines(declined: &[(String, Vec<u64>)]) -> Result<PathBuf> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(DECLINES);

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let mut file = fs::File::create(&path)?;

    for (label, amounts) in declined {
        writeln!(file, "# {label}: {} declined", amounts.len())?;

        for amount in amounts {
            writeln!(file, "{amount}")?;
        }
    }

    Ok(path)
}
