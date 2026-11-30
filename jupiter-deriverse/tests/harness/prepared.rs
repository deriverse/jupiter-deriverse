use anyhow::{Context as _, Result};
use jupiter_amm_interface::{Amm, Quote, Swap, SwapMode, SwapParams};
use jupiter_deriverse::{from_swap, program_id};
use mollusk_svm::result::ProgramResult;
use solana_instruction::Instruction;
use solana_program_error::ProgramError;
use solana_pubkey::Pubkey;

use super::{
    SvmAccount, SvmInstruction, TRADER,
    fixture::Fixture,
    helpers::to_svm_instruction,
    helpers::token_amount,
    types::{Executed, Outcome, Rejection},
};

pub struct Prepared<'a> {
    fixture: &'a Fixture,
    input_mint: Pubkey,
    output_mint: Pubkey,
    instruction: SvmInstruction,
    accounts: Vec<(Pubkey, SvmAccount)>,
    swap: Swap,
    source_ata: Pubkey,
    destination_ata: Pubkey,
    source_before: u64,
    destination_before: u64,
}

impl<'a> Prepared<'a> {
    pub fn from_fixture(
        fixture: &'a Fixture,
        input_mint: Pubkey,
        output_mint: Pubkey,
    ) -> Result<Self> {
        let (source_ata, destination_ata) = if input_mint == fixture.crncy_mint {
            (fixture.crncy_ata, fixture.asset_ata)
        } else {
            (fixture.asset_ata, fixture.crncy_ata)
        };

        let jupiter_program_id = Pubkey::default();
        let swap = fixture
            .deriverse
            .get_swap_and_account_metas(&SwapParams {
                swap_mode: SwapMode::ExactIn,
                in_amount: 0,
                out_amount: 0,
                source_mint: input_mint,
                destination_mint: output_mint,
                source_token_account: source_ata,
                destination_token_account: destination_ata,
                token_transfer_authority: TRADER,
                user: TRADER,
                payer: TRADER,
                quote_mint_to_referrer: None,
                jupiter_program_id: &jupiter_program_id,
                missing_dynamic_accounts_as_default: false,
            })
            .map_err(|err| anyhow::anyhow!("get_swap_and_account_metas: {err}"))?;

        let instruction = to_svm_instruction(&Instruction::new_with_bytes(
            program_id::id(),
            bytemuck::bytes_of(&from_swap(swap.swap.clone(), 0)),
            swap.account_metas,
        ));

        let accounts = fixture.state.accounts_for(&instruction);

        let source_before = token_amount(
            fixture
                .state
                .account(&source_ata)
                .context("source ata missing from the base state")?,
        );
        let destination_before = token_amount(
            fixture
                .state
                .account(&destination_ata)
                .context("destination ata missing from the base state")?,
        );

        Ok(Self {
            fixture,
            input_mint,
            output_mint,
            instruction,
            accounts,
            swap: swap.swap,
            source_ata,
            destination_ata,
            source_before,
            destination_before,
        })
    }

    pub fn quote(&self, amount: u64) -> Result<Quote> {
        self.fixture
            .quote(self.input_mint, self.output_mint, amount)
    }

    pub fn execute(&mut self, amount: u64) -> Result<Outcome> {
        let data = from_swap(self.swap.clone(), amount);
        self.instruction
            .data
            .copy_from_slice(bytemuck::bytes_of(&data));

        let result = self
            .fixture
            .state
            .mollusk
            .process_instruction(&self.instruction, &self.accounts);

        if !result.program_result.is_ok() {
            let code = match &result.program_result {
                ProgramResult::Failure(ProgramError::Custom(code)) => Some(*code),
                _ => None,
            };

            return Ok(Outcome::Rejected(Rejection {
                code,
                detail: format!("{:?}", result.program_result),
            }));
        }

        let resulting = |pubkey: &Pubkey| -> Result<u64> {
            result
                .resulting_accounts
                .iter()
                .find(|(key, _)| key == pubkey)
                .map(|(_, account)| token_amount(account))
                .with_context(|| format!("{pubkey} missing from the resulting accounts"))
        };

        Ok(Outcome::Filled(Executed {
            spent: self.source_before - resulting(&self.source_ata)?,
            received: resulting(&self.destination_ata)? - self.destination_before,
            compute_units: result.compute_units_consumed,
        }))
    }
}
