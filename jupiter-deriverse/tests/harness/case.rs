use anyhow::Result;

use super::{
    COMPUTE_UNIT_LIMIT, ERR_FAILED_TO_SWAP, ERR_INVALID_QUANTITY, prepared::Prepared,
    types::Outcome,
};

pub struct CaseResult {
    pub row: Option<String>,
    pub mismatch: Option<String>,
    pub declined: Option<u64>,
    pub compute_units: u64,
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

            if executed.compute_units >= COMPUTE_UNIT_LIMIT {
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
