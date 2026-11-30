use std::{
    fs,
    io::Write as _,
    path::{Path, PathBuf},
};

use anyhow::Result;

use super::{DECLINES, HEADER, case::CaseResult, job::Job};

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

pub struct Done {
    pub task: usize,
    pub job: usize,
    pub cases: usize,
    pub peak_compute_units: u64,
    pub mismatches: Vec<String>,
    pub declined: Vec<u64>,
    pub rows: Vec<String>,
}

impl Done {
    pub fn fold(&mut self, result: CaseResult) {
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

pub fn write_declines(declined: &[(String, Vec<u64>)]) -> Result<PathBuf> {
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

pub fn report(
    jobs: &[Job],
    amounts: &[Vec<u64>],
    mut finished: Vec<Done>,
    log: bool,
    total: usize,
) -> Result<()> {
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

        anyhow::ensure!(
            cases == amounts[index].len(),
            "{}: {cases} verdicts for {} amounts",
            job.label(),
            amounts[index].len(),
        );

        declined.push((job.label(), job_declined));
    }

    println!("-");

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
