use anyhow::Result;
use rayon::prelude::*;
use solana_pubkey::Pubkey;

use crate::harness::{
    MolluskState,
    fixture::{Fixture, Outcome, Prepared},
};

#[derive(Default)]
pub struct Notes(Vec<String>);

impl Notes {
    pub fn note(&mut self, message: String) {
        self.0.push(message);
    }

    pub fn assert_empty(self, total: usize) {
        if self.0.is_empty() {
            println!("\n{total} cases, no disagreements");
            return;
        }

        panic!(
            "{} of {total} cases disagree:\n  {}",
            self.0.len(),
            self.0.join("\n  "),
        );
    }
}

/// One case's verdict, in a form that can cross threads.
///
/// Classified on the worker rather than carried back whole: at a few hundred
/// thousand cases, shipping every `Quote` and `Outcome` home to be sorted out
/// serially costs more memory than the run needs, and almost all of them have
/// nothing to say.
pub struct CaseResult {
    pub row: Option<String>,
    pub mismatch: Option<String>,
    /// The amount, for a case where quote and engine both declined.
    pub declined: Option<u64>,
    pub compute_units: u64,
}

/// Enough chunks to keep workers balanced, few enough that fixture
/// construction stays negligible.
/// drv-errors codes the engine may reject with while `quote` declines the
/// trade in its own way. Note drv-errors assigns 295 to two variants
/// (`FailedToSwap` and `InvalidSplTokenProgramId`); on a swap path it is the
/// former.
const ERR_FAILED_TO_SWAP: u32 = 295;
const ERR_INVALID_QUANTITY: u32 = 130;

const CHUNKS_PER_THREAD: usize = 4;

pub const HEADER: &str = "        amount      quoted out      engine out       engine in        CU";

pub fn run<I: Iterator<Item = u64>>(
    direction: &str,
    input_mint: Pubkey,
    output_mint: Pubkey,
    amounts: I,
    log: bool,
) -> Result<()> {
    // Cases are independent - every one starts from the same untouched
    // snapshot - so they fan out with no coordination. `Mollusk` is neither
    // `Send` nor `Sync`, so each worker builds its own `Prepared` via
    // `map_init`, whose state type carries no `Send` bound. Set
    // `RAYON_NUM_THREADS` to cap the pool.
    let amounts: Vec<u64> = amounts.collect();
    let total = amounts.len();

    println!("\n{direction}: {total} cases");
    if log {
        println!("{HEADER}");
    }

    // Chunked rather than `map_init`, which builds its state per work-split
    // and not per thread: at 10 threads it was constructing ~1,100 fixtures
    // for 30k cases, and each one re-parses the 6 MB snapshot, re-decodes the
    // ELFs and re-JITs the contract. A few chunks per thread keeps the builds
    // down to a handful while leaving work-stealing something to balance.
    let chunks = (rayon::current_num_threads() * CHUNKS_PER_THREAD).max(1);
    let chunk = total.div_ceil(chunks).max(1);

    let results: Vec<CaseResult> = amounts
        .par_chunks(chunk)
        .map(|amounts| -> Result<Vec<CaseResult>> {
            let fixture = Fixture::load()?;
            let mut prepared = Prepared::from_fixture(&fixture, input_mint, output_mint)?;

            amounts
                .iter()
                .map(|&amount| case(&mut prepared, direction, amount, log))
                .collect()
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect();

    let mut mismatches = Notes::default();
    let mut declined = Vec::new();
    let mut peak_compute_units = 0;

    for result in results {
        if let Some(row) = result.row {
            println!("{row}");
        }
        if let Some(mismatch) = result.mismatch {
            mismatches.note(mismatch);
        }
        if let Some(amount) = result.declined {
            declined.push(amount);
        }
        peak_compute_units = peak_compute_units.max(result.compute_units);
    }

    println!("peak compute units: {peak_compute_units}");
    if !declined.is_empty() {
        println!("{} cases where both declined: {declined:?}", declined.len());
    }
    mismatches.assert_empty(total);

    Ok(())
}

pub fn case(
    prepared: &mut Prepared,
    direction: &str,
    amount: u64,
    log: bool,
) -> Result<CaseResult> {
    let quoted = prepared.quote(amount);
    let executed = prepared.execute(amount)?;

    let case = format!("{direction} amount={amount}");
    let mut result = CaseResult {
        row: None,
        mismatch: None,
        declined: None,
        compute_units: 0,
    };

    match (quoted, executed) {
        (Ok(quote), Outcome::Filled(executed)) => {
            result.compute_units = executed.compute_units;

            if log {
                result.row = Some(format!(
                    "{amount:>14}  {:>14}  {:>14}  {:>14}  {:>8}",
                    quote.out_amount, executed.received, executed.spent, executed.compute_units,
                ));
            }

            // A quote the router cannot land is worse than no quote.
            if executed.compute_units >= 1_400_000 {
                anyhow::bail!(
                    "{case}: {} CU exceeds a transaction's budget",
                    executed.compute_units,
                );
            }

            if quote.out_amount != executed.received {
                result.mismatch = Some(mismatch(
                    &case,
                    "out_amount",
                    quote.out_amount,
                    executed.received,
                ));
            } else if quote.in_amount != executed.spent {
                result.mismatch = Some(mismatch(
                    &case,
                    "in_amount",
                    quote.in_amount,
                    executed.spent,
                ));
            }
        }

        // The interesting asymmetries: one side thinks there is a trade here
        // and the other does not.
        (Ok(quote), Outcome::Rejected(rejection)) => {
            if log {
                result.row = Some(format!(
                    "{amount:>14}  {:>14}  {:>14}  {:>14}  {:>8}",
                    quote.out_amount, "rejected", "-", "-",
                ));
            }

            let declined = match rejection.code {
                Some(ERR_FAILED_TO_SWAP) => quote.out_amount == 0,
                Some(ERR_INVALID_QUANTITY) => quote.in_amount == 0 && quote.out_amount == 0,
                _ => false,
            };

            if declined {
                result.declined = Some(amount);
            } else {
                result.mismatch = Some(format!(
                    "{case}: quote returned in_amount {} / out_amount {} but the engine \
                     rejected the swap ({})",
                    quote.in_amount, quote.out_amount, rejection.detail,
                ));
            }
        }

        (Err(err), Outcome::Filled(executed)) => {
            result.compute_units = executed.compute_units;

            if log {
                result.row = Some(format!(
                    "{amount:>14}  {:>14}  {:>14}  {:>14}  {:>8}",
                    "error", executed.received, executed.spent, executed.compute_units,
                ));
            }

            result.mismatch = Some(format!(
                "{case}: quote failed ({err}) but the engine filled {} out",
                executed.received,
            ));
        }

        (Err(_), Outcome::Rejected(_)) => {
            if log {
                result.row = Some(format!(
                    "{amount:>14}  {:>14}  {:>14}  {:>14}  {:>8}",
                    "error", "rejected", "-", "-",
                ));
            }
        }
    }

    Ok(result)
}

fn mismatch(case: &str, field: &str, quoted: u64, executed: u64) -> String {
    format!(
        "{case}: {field} quoted {quoted}, engine {executed} (off by {})",
        quoted.abs_diff(executed),
    )
}
