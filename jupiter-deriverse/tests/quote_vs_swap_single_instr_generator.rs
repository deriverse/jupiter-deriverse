use anyhow::Result;
use drv_models::state::instrument::InstrAccountHeader;
use solana_pubkey::Pubkey;

mod harness;

use harness::{
    MolluskState,
    constants::{ASSET_MINT, CRNCY_MINT},
    fixture::{Fixture, Outcome, instrument_address},
    token_amount,
};

use crate::harness::{run_test::run, samples::SampleSpace};
#[test]
fn quote_matches_engine_buying_asset() -> Result<()> {
    run(
        "crncy -> asset",
        CRNCY_MINT,
        ASSET_MINT,
        SampleSpace::new(100_000 * 10_000, u64::MAX)
            .add_rule(1, 10_000)
            .add_rule(100, 9_800)
            .add_rule(1, 10_000)
            .into_iter(),
        false,
    )
}
