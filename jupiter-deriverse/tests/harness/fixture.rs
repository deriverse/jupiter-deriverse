use anyhow::{Context as _, Result};
use jupiter_amm_interface::{
    Amm, AmmContext, ClockRef, FeeMode, KeyedAccount, QuoteParams, SwapMode,
};
use jupiter_deriverse::{Deriverse, InstructionBuilderParams, ParamsWrapper};
use serde_json::to_value;
use solana_pubkey::Pubkey;
use spl_associated_token_account::get_associated_token_address_with_program_id;

use super::{
    FUNDING, TRADER,
    helpers::from_svm_account,
    helpers::instrument_address,
    helpers::{token_account, wallet},
    snapshot::{LocalProgram, MolluskState, Snapshot},
};

pub struct Fixture {
    pub state: MolluskState,
    pub deriverse: Deriverse,
    pub asset_mint: Pubkey,
    pub crncy_mint: Pubkey,
    pub asset_ata: Pubkey,
    pub crncy_ata: Pubkey,
}

impl Fixture {
    pub fn load_market(asset_mint: Pubkey, crncy_mint: Pubkey) -> Result<Self> {
        let mut state = Snapshot::committed()?.into_mollusk_with(&[LocalProgram::contract()])?;

        state.mollusk.logger = None;

        let asset_program = state
            .account(&asset_mint)
            .context("asset mint not in snapshot")?
            .owner;
        let crncy_program = state
            .account(&crncy_mint)
            .context("crncy mint not in snapshot")?
            .owner;

        let asset_ata =
            get_associated_token_address_with_program_id(&TRADER, &asset_mint, &asset_program);
        let crncy_ata =
            get_associated_token_address_with_program_id(&TRADER, &crncy_mint, &crncy_program);

        state.set_account(TRADER, wallet());
        state.set_account(
            asset_ata,
            token_account(&asset_mint, &TRADER, FUNDING, asset_program),
        );
        state.set_account(
            crncy_ata,
            token_account(&crncy_mint, &TRADER, FUNDING, crncy_program),
        );

        let instr_addr = instrument_address(&state, &asset_mint, &crncy_mint)?;
        let keyed = KeyedAccount {
            key: instr_addr,
            account: from_svm_account(
                state
                    .account(&instr_addr)
                    .context("instrument not in snapshot")?,
            ),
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

        deriverse
            .update(&state.account_map())
            .map_err(|err| anyhow::anyhow!("update: {err}"))?;

        Ok(Fixture {
            state,
            deriverse,
            asset_mint,
            crncy_mint,
            asset_ata,
            crncy_ata,
        })
    }
}

impl Fixture {
    pub fn quote(
        &self,
        input_mint: Pubkey,
        output_mint: Pubkey,
        amount: u64,
    ) -> Result<jupiter_amm_interface::Quote> {
        self.deriverse
            .quote(&QuoteParams {
                amount,
                input_mint,
                output_mint,
                swap_mode: SwapMode::ExactIn,
                fee_mode: FeeMode::Normal,
            })
            .map_err(|err| anyhow::anyhow!("quote: {err}"))
    }
}
