use anyhow::{Context as _, Result};
use drv_models::{
    instruction_data::SwapData,
    state::{token::TokenState, types::account_type::INSTR},
};
use jupiter_amm_interface::{
    Amm, AmmContext, ClockRef, FeeMode, KeyedAccount, Quote, QuoteParams, Swap, SwapMode,
    SwapParams,
};
use jupiter_deriverse::{
    Deriverse, InstructionBuilderParams, ParamsWrapper, from_swap, helper::Helper, program_id,
};
use mollusk_svm::result::ProgramResult;
use serde_json::to_value;
use solana_instruction::Instruction;
use solana_program_error::ProgramError;
use solana_pubkey::Pubkey;
use spl_associated_token_account::get_associated_token_address_with_program_id;

use super::{
    LocalProgram, MolluskState, Snapshot, SvmAccount, SvmInstruction,
    constants::{ASSET_MINT, CRNCY_MINT},
    from_svm_account, to_svm_instruction, token_account, token_amount, wallet,
};

const TRADER: Pubkey = Pubkey::from_str_const("7Lq3kS2qYk8Z3nKq2eQb2RTVAhCrPPyX2PuMsXgPoWDF");
const FUNDING: u64 = 1_000_000_000_000_000;
pub struct Fixture {
    pub state: MolluskState,
    pub deriverse: Deriverse,
    pub asset_mint: Pubkey,
    pub crncy_mint: Pubkey,
    pub asset_ata: Pubkey,
    pub crncy_ata: Pubkey,
}

impl Fixture {
    /// The market the committed snapshot was captured for.
    pub fn load() -> Result<Self> {
        Self::load_market(ASSET_MINT, CRNCY_MINT)
    }

    /// Any instrument the snapshot holds. Mint order matters: the instrument
    /// PDA is derived from the asset/currency token ids in that order.
    pub fn load_market(asset_mint: Pubkey, crncy_mint: Pubkey) -> Result<Self> {
        // The captured mainnet ELF predates the remaining-sum rounding fix, so
        // the comparison runs against a local build of the contract.
        let mut state = Snapshot::committed()?.into_mollusk_with(&[LocalProgram::contract()])?;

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

pub fn instrument_address(
    state: &MolluskState,
    asset_mint: &Pubkey,
    crncy_mint: &Pubkey,
) -> Result<Pubkey> {
    let token_id = |mint: &Pubkey| -> Result<u32> {
        let account = state
            .account(&mint.new_token_acc())
            .with_context(|| format!("token state for {mint} not in snapshot"))?;

        Ok(bytemuck::from_bytes::<TokenState>(&account.data[..size_of::<TokenState>()]).id)
    };

    Ok(Pubkey::new_spot_acc(
        INSTR,
        token_id(asset_mint)?,
        token_id(crncy_mint)?,
    ))
}

pub struct Executed {
    pub spent: u64,
    pub received: u64,
    pub compute_units: u64,
}

pub enum Outcome {
    Filled(Executed),
    Rejected(Rejection),
}

pub struct Rejection {
    /// The `drv-errors` code, when the program returned one.
    pub code: Option<u32>,
    pub detail: String,
}

impl Fixture {
    pub fn execute(&self, input_mint: Pubkey, output_mint: Pubkey, amount: u64) -> Result<Outcome> {
        let (source_token_account, destination_token_account) = if input_mint == CRNCY_MINT {
            (self.crncy_ata, self.asset_ata)
        } else {
            (self.asset_ata, self.crncy_ata)
        };

        let jupiter_program_id = Pubkey::default();
        let swap = self
            .deriverse
            .get_swap_and_account_metas(&SwapParams {
                swap_mode: SwapMode::ExactIn,
                in_amount: amount,
                out_amount: 0,
                source_mint: input_mint,
                destination_mint: output_mint,
                source_token_account,
                destination_token_account,
                token_transfer_authority: TRADER,
                user: TRADER,
                payer: TRADER,
                quote_mint_to_referrer: None,
                jupiter_program_id: &jupiter_program_id,
                missing_dynamic_accounts_as_default: false,
            })
            .map_err(|err| anyhow::anyhow!("get_swap_and_account_metas: {err}"))?;

        let data: SwapData = from_swap(swap.swap, amount);
        let instruction = Instruction::new_with_bytes(
            program_id::id(),
            bytemuck::bytes_of(&data),
            swap.account_metas,
        );

        let instruction = to_svm_instruction(&instruction);
        let accounts = self.state.accounts_for(&instruction);

        let source_before = token_amount(
            self.state
                .account(&source_token_account)
                .context("source ata")?,
        );
        let destination_before = token_amount(
            self.state
                .account(&destination_token_account)
                .context("destination ata")?,
        );

        let result = self
            .state
            .mollusk
            .process_instruction(&instruction, &accounts);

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
            spent: source_before - resulting(&source_token_account)?,
            received: resulting(&destination_token_account)? - destination_before,
            compute_units: result.compute_units_consumed,
        }))
    }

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

/// A fixture with everything that does not depend on the amount already built.
///
/// `get_swap_and_account_metas`, the instruction's account metas and the
/// resolved account set are identical for every case in a direction - only the
/// amount inside the instruction data changes. Rebuilding them per case meant
/// re-cloning the whole account set, the 784 KB maps account included, for
/// every single sample.
///
/// Holds a `Mollusk`, which is neither `Send` nor `Sync` (it carries an
/// `Rc<RefCell<LogCollector>>`), so this is per-thread state rather than
/// something to share.
pub struct Prepared<'a> {
    /// Borrowed, not owned: a `Fixture` carries the `Mollusk`, and building one
    /// re-reads the snapshot and re-JITs the contract. A worker builds one per
    /// market and reuses it for every side and every chunk it draws.
    fixture: &'a Fixture,
    input_mint: Pubkey,
    output_mint: Pubkey,
    instruction: SvmInstruction,
    /// The base state, untouched: `process_instruction` borrows it and hands
    /// back a fresh set rather than writing through.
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

        // The amount goes in the instruction data, never the metas, so one
        // call covers every case.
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
        // Only the amount differs between cases, and `SwapData` is a fixed-size
        // Pod, so the existing buffer is rewritten in place.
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
