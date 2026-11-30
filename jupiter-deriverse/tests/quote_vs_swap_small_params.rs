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

use crate::harness::run_test::run;

const CRNCY_AMOUNTS: [u64; 6] = [0, 1, 1_000, 1_000_000, 25_000_000, 500_000_000];

const ASSET_AMOUNTS: [u64; 6] = [0, 1, 100, 10_000, 41_425, 1_000_000];

#[test]
fn quote_matches_engine_buying_asset() -> Result<()> {
    run(
        "crncy -> asset",
        CRNCY_MINT,
        ASSET_MINT,
        CRNCY_AMOUNTS.into_iter(),
        true,
    )
}

#[test]
fn quote_matches_engine_selling_asset() -> Result<()> {
    run(
        "asset -> crncy",
        ASSET_MINT,
        CRNCY_MINT,
        ASSET_AMOUNTS.into_iter(),
        true,
    )
}

#[test]
fn base_state_is_untouched_by_a_swap() -> Result<()> {
    let fixture = Fixture::load()?;
    let instr_addr = instrument_address(&fixture.state, &fixture.asset_mint, &fixture.crncy_mint)?;

    let header_of = |state: &MolluskState| -> InstrAccountHeader {
        let account = state.account(&instr_addr).expect("instrument");

        *bytemuck::from_bytes::<InstrAccountHeader>(
            &account.data[..size_of::<InstrAccountHeader>()],
        )
    };

    let before = header_of(&fixture.state);
    let crncy_before = token_amount(fixture.state.account(&fixture.crncy_ata).unwrap());

    for _ in 0..5 {
        fixture.execute(CRNCY_MINT, ASSET_MINT, 25_000_000)?;
    }

    let after = header_of(&fixture.state);

    assert_eq!(after.last_px, before.last_px);
    assert_eq!(after.asset_tokens.value, before.asset_tokens.value);
    assert_eq!(after.crncy_tokens.value, before.crncy_tokens.value);
    assert_eq!(after.best_bid, before.best_bid);
    assert_eq!(after.best_ask, before.best_ask);
    assert_eq!(
        token_amount(fixture.state.account(&fixture.crncy_ata).unwrap()),
        crncy_before,
    );

    Ok(())
}
