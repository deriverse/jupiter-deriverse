use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::Result;
use rayon::{ThreadPoolBuilder, prelude::*};

use super::{
    CHUNKS_PER_THREAD, case::case, fixture::Fixture, job::Job, prepared::Prepared, reporting::Done,
    reporting::report, types::Task,
};

pub fn run(jobs: &[Job], log: bool) -> Result<()> {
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

    let builds = AtomicUsize::new(0);

    let finished: Vec<Done> = pool.install(|| {
        tasks
            .par_iter()
            .enumerate()
            .map(|(index, task)| -> Result<Done> {
                let job = &jobs[task.job];
                let (input_mint, output_mint) = job.side.mints(&job.market);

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
