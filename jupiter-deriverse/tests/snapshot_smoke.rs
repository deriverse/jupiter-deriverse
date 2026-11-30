//! Smoke tests for the Mollusk snapshot harness: the committed snapshot loads,
//! and this crate's `Amm` runs end to end off the captured state.

use anyhow::Result;
use solana_pubkey::Pubkey;

use jupiter_deriverse::program_id;

use drv_models::state::{instrument::InstrAccountHeader, types::account_type::INSTR};
use jupiter_amm_interface::{Amm, AmmContext, ClockRef, KeyedAccount};
use serde_json::to_value;

use jupiter_deriverse::{
    Deriverse, InstructionBuilderParams, ParamsWrapper, helper::Helper,
    instrument::OffChainInstrAccountHeader,
};

mod harness;

use harness::{
    Snapshot,
    constants::{ASSET_MINT, CRNCY_MINT},
    from_svm_account,
};

#[test]
fn snapshot_loads() -> Result<()> {
    let state = Snapshot::committed()?.into_mollusk()?;

    println!(
        "{} accounts at slot {}",
        state.accounts.len(),
        state.accounts_slot
    );

    for program in [
        program_id::ID,
        spl_token_interface::ID,
        spl_associated_token_account::ID,
    ] {
        assert!(
            state.mollusk.program_cache.load_program(&program).is_some(),
            "program {program} missing from the snapshot",
        );
    }

    let asset = state
        .account(&ASSET_MINT.new_token_acc())
        .expect("asset token state");
    let crncy = state
        .account(&CRNCY_MINT.new_token_acc())
        .expect("crncy token state");

    let asset_id = bytemuck::from_bytes::<drv_models::state::token::TokenState>(
        &asset.data[..size_of::<drv_models::state::token::TokenState>()],
    )
    .id;
    let crncy_id = bytemuck::from_bytes::<drv_models::state::token::TokenState>(
        &crncy.data[..size_of::<drv_models::state::token::TokenState>()],
    )
    .id;

    let instr_addr = Pubkey::new_spot_acc(INSTR, asset_id, crncy_id);
    let instr = state.account(&instr_addr).expect("instrument account");
    let header =
        bytemuck::from_bytes::<InstrAccountHeader>(&instr.data[..size_of::<InstrAccountHeader>()]);

    println!("token ids    {asset_id}/{crncy_id}");
    println!("instr        {instr_addr}");
    println!("market px    {}", header.market_px());
    println!("best bid/ask {}/{}", header.best_bid, header.best_ask);
    println!(
        "reserves     {} asset / {} crncy",
        header.asset_tokens.value, header.crncy_tokens.value
    );

    assert_eq!(header.asset_mint, ASSET_MINT);
    assert_eq!(header.crncy_mint, CRNCY_MINT);
    assert_eq!(header.asset_token_id, asset_id);
    assert_eq!(header.crncy_token_id, crncy_id);

    Ok(())
}

#[test]
fn deriverse_quotes_off_the_snapshot() -> Result<()> {
    let state = Snapshot::committed()?.into_mollusk()?;

    let asset = state.account(&ASSET_MINT.new_token_acc()).unwrap();
    let crncy = state.account(&CRNCY_MINT.new_token_acc()).unwrap();
    let asset_id = bytemuck::from_bytes::<drv_models::state::token::TokenState>(
        &asset.data[..size_of::<drv_models::state::token::TokenState>()],
    )
    .id;
    let crncy_id = bytemuck::from_bytes::<drv_models::state::token::TokenState>(
        &crncy.data[..size_of::<drv_models::state::token::TokenState>()],
    )
    .id;
    let instr_addr = Pubkey::new_spot_acc(INSTR, asset_id, crncy_id);

    let keyed = KeyedAccount {
        key: instr_addr,
        account: from_svm_account(state.account(&instr_addr).unwrap()),
        params: Some(to_value(ParamsWrapper {
            instruction_builder_params: InstructionBuilderParams { ata_init: false },
        })?),
    };

    let mut deriverse = Deriverse::from_keyed_account(
        &keyed,
        &AmmContext {
            clock_ref: ClockRef::default(),
        },
    )
    .map_err(|err| anyhow::anyhow!("from_keyed_account: {err}"))?;

    let wanted = deriverse.get_accounts_to_update();
    let map = state.account_map();
    for pubkey in &wanted {
        assert!(
            map.contains_key(pubkey),
            "snapshot is missing {pubkey}, which update() requires",
        );
    }

    deriverse
        .update(&map)
        .map_err(|err| anyhow::anyhow!("update: {err}"))?;

    let quote = deriverse
        .quote(&jupiter_amm_interface::QuoteParams {
            amount: 25_000_000,
            input_mint: CRNCY_MINT,
            output_mint: ASSET_MINT,
            swap_mode: jupiter_amm_interface::SwapMode::ExactIn,
            fee_mode: jupiter_amm_interface::FeeMode::Normal,
        })
        .map_err(|err| anyhow::anyhow!("quote: {err}"))?;

    println!("quote for 25_000_000 crncy atoms: {quote:?}");
    assert!(quote.out_amount > 0, "quote filled nothing");

    Ok(())
}
