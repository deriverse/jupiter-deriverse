//! Replaying a captured mainnet state inside Mollusk.
//!
//! A snapshot is produced by the protocol repo (`RpcFetcher::fetch_and_save`)
//! and committed here as JSON. It carries the accounts of one or more
//! instruments *and* the on-chain ELFs of every program they touch, so this
//! crate can run the real engine against real state with nothing but
//! `cargo test` - no RPC, no local contract build.
//!
//! This is the read half only: capturing a snapshot needs to know every PDA an
//! instrument owns, which lives in the protocol repo.
//!
//! The engine's own quote math is the thing under test, so the comparison runs
//! each case against an *untouched* snapshot: [`MolluskState`] keeps the
//! captured accounts in a plain map and hands
//! `Mollusk::process_instruction` a borrowed slice, which returns the mutated
//! accounts rather than writing them back. A `MolluskContext` would persist
//! them, making case `n` depend on case `n - 1`.
//!
//! This lives under `tests/` rather than `src/`: the harness is not part of
//! the shipped crate, and as an integration test it links the library built
//! *without* `cfg(test)`, so `program_id::ID` is the mainnet deployment the
//! snapshot was captured against. Inside `src/` it would have needed
//! `--features mainnet-test` to avoid deriving every PDA off the devnet id.

// Each test binary pulls in the whole harness but uses only part of it.
#![allow(dead_code)]

pub mod fixture;
pub mod liquidity;
pub mod run_test;
pub mod samples;

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result};
use base64::{Engine, prelude::BASE64_STANDARD};
pub use mollusk_account::Account as SvmAccount;
use mollusk_instruction::AccountMeta as SvmAccountMeta;
pub use mollusk_instruction::Instruction as SvmInstruction;
use mollusk_svm::Mollusk;
use serde::Deserialize;
use solana_account::Account;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;

use jupiter_deriverse::program_id::{self, VERSION};

pub type AccountMap = HashMap<Pubkey, Box<Account>>;

#[derive(Deserialize)]
pub struct Snapshot {
    pub program_id: String,
    pub version: u32,
    pub rpc_url: String,
    pub captured_at: u64,
    pub program_slot: u64,
    pub accounts_slot: u64,
    pub sysvars: Sysvars,
    pub programs: Vec<ProgramEntry>,
    pub accounts: Vec<AccountEntry>,
}

#[derive(Deserialize)]
pub struct Sysvars {
    pub clock: ClockEntry,
    pub rent: RentEntry,
}

#[derive(Deserialize)]
pub struct ClockEntry {
    pub slot: u64,
    pub epoch_start_timestamp: i64,
    pub epoch: u64,
    pub leader_schedule_epoch: u64,
    pub unix_timestamp: i64,
}

#[derive(Deserialize)]
pub struct RentEntry {
    pub lamports_per_byte: u64,
}

#[derive(Deserialize)]
pub struct ProgramEntry {
    pub program_id: String,
    pub loader: String,
    pub elf: String,
}

#[derive(Deserialize)]
pub struct AccountEntry {
    pub pubkey: String,
    pub lamports: u64,
    pub owner: String,
    pub executable: bool,
    pub rent_epoch: u64,
    pub data: String,
}

impl Snapshot {
    pub fn read(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let json = fs::read_to_string(path)
            .with_context(|| format!("failed to read {}", path.display()))?;

        serde_json::from_str(&json).with_context(|| format!("failed to parse {}", path.display()))
    }

    pub fn committed() -> Result<Self> {
        Self::read(snapshot_path(constants::SNAPSHOT))
    }

    pub fn into_mollusk(self) -> Result<MolluskState> {
        self.into_mollusk_with(&[])
    }

    /// Replace captured ELFs with builds from disk.
    ///
    /// The snapshot carries whatever was deployed when it was taken, so a fix
    /// that has not shipped yet is absent from it. Pointing the contract at a
    /// local build is how the quote is compared against the engine it is
    /// meant to match rather than the one currently on chain.
    pub fn into_mollusk_with(self, local: &[LocalProgram]) -> Result<MolluskState> {
        anyhow::ensure!(
            self.program_id == program_id::ID.to_string() && self.version == VERSION.0,
            "snapshot was captured against program {} version {}, but this build targets {} \
             version {} - rebuild with `--features mainnet-test`, or recapture the snapshot",
            self.program_id,
            self.version,
            program_id::ID,
            VERSION.0,
        );

        let mut mollusk = Mollusk::default();

        mollusk.logger = None;

        let mut overridden = HashSet::new();

        for program in local {
            // Deployed under whatever loader the capture recorded, so the
            // local ELF is loaded the same way.
            let captured = self.program(&program.program_id).with_context(|| {
                format!(
                    "snapshot holds no entry for {}, so its loader is unknown",
                    program.program_id,
                )
            })?;
            let loader = parse_pubkey(&captured.loader, "loader")?;

            let elf = fs::read(&program.path).with_context(|| {
                format!(
                    "failed to read the local ELF for {} from {}",
                    program.program_id,
                    program.path.display(),
                )
            })?;

            eprintln!(
                "snapshot: {} runs the local ELF ({} bytes) instead of the captured one ({} bytes)",
                program.program_id,
                elf.len(),
                captured.elf.len() / 4 * 3,
            );

            mollusk.add_program_with_loader_and_elf(&program.program_id, &loader, &elf);
            overridden.insert(program.program_id);
        }

        for program in &self.programs {
            let program_id = parse_pubkey(&program.program_id, "program id")?;

            if overridden.contains(&program_id) {
                continue;
            }

            let loader = parse_pubkey(&program.loader, "loader")?;
            let elf = BASE64_STANDARD
                .decode(&program.elf)
                .with_context(|| format!("bad base64 ELF for {program_id}"))?;

            mollusk.add_program_with_loader_and_elf(&program_id, &loader, &elf);
        }

        mollusk.warp_to_slot(self.sysvars.clock.slot);
        mollusk.sysvars.clock.slot = self.sysvars.clock.slot;
        mollusk.sysvars.clock.epoch_start_timestamp = self.sysvars.clock.epoch_start_timestamp;
        mollusk.sysvars.clock.epoch = self.sysvars.clock.epoch;
        mollusk.sysvars.clock.leader_schedule_epoch = self.sysvars.clock.leader_schedule_epoch;
        mollusk.sysvars.clock.unix_timestamp = self.sysvars.clock.unix_timestamp;
        mollusk.sysvars.rent.lamports_per_byte = self.sysvars.rent.lamports_per_byte;

        let mut accounts = HashMap::with_capacity(self.accounts.len());

        for entry in self.accounts {
            let pubkey = parse_pubkey(&entry.pubkey, "account")?;
            let data = BASE64_STANDARD
                .decode(&entry.data)
                .with_context(|| format!("bad base64 data for {pubkey}"))?;

            accounts.insert(
                pubkey,
                SvmAccount {
                    lamports: entry.lamports,
                    data,
                    owner: parse_pubkey(&entry.owner, "account owner")?,
                    executable: entry.executable,
                    rent_epoch: entry.rent_epoch,
                },
            );
        }

        let sysvars = mollusk
            .sysvars
            .get_all_keyed_sysvar_accounts()
            .into_iter()
            .collect();

        Ok(MolluskState {
            mollusk,
            accounts,
            sysvars,
            accounts_slot: self.accounts_slot,
        })
    }

    fn program(&self, program_id: &Pubkey) -> Option<&ProgramEntry> {
        let wanted = program_id.to_string();

        self.programs
            .iter()
            .find(|program| program.program_id == wanted)
    }

    pub fn into_mollusk_no_logger(self) -> Result<MolluskState> {
        self.into_mollusk().map(|mut mollusk_state| {
            mollusk_state.mollusk.logger = None;
            mollusk_state
        })
    }
}

/// An ELF from disk, standing in for whatever the snapshot captured.
pub struct LocalProgram {
    pub program_id: Pubkey,
    pub path: PathBuf,
}

impl LocalProgram {
    /// The protocol contract, built in the protocol repo and committed next to
    /// the snapshot.
    pub fn contract() -> Self {
        Self {
            program_id: program_id::ID,
            path: snapshot_path(constants::CONTRACT_ELF),
        }
    }
}

pub struct MolluskState {
    pub mollusk: Mollusk,
    pub accounts: HashMap<Pubkey, SvmAccount>,
    sysvars: HashMap<Pubkey, SvmAccount>,
    pub accounts_slot: u64,
}

impl MolluskState {
    pub fn account(&self, pubkey: &Pubkey) -> Option<&SvmAccount> {
        self.accounts.get(pubkey)
    }

    pub fn set_account(&mut self, pubkey: Pubkey, account: SvmAccount) {
        self.accounts.insert(pubkey, account);
    }

    pub fn accounts_for(&self, instruction: &SvmInstruction) -> Vec<(Pubkey, SvmAccount)> {
        let mut seen = HashSet::new();
        let mut accounts = Vec::with_capacity(instruction.accounts.len());

        for meta in &instruction.accounts {
            if meta.pubkey == INSTRUCTIONS_SYSVAR_ID || !seen.insert(meta.pubkey) {
                continue;
            }

            let account = self
                .accounts
                .get(&meta.pubkey)
                .or_else(|| self.sysvars.get(&meta.pubkey))
                .cloned()
                .or_else(|| self.program_stub(&meta.pubkey))
                .unwrap_or_default();

            accounts.push((meta.pubkey, account));
        }

        accounts
    }

    fn program_stub(&self, pubkey: &Pubkey) -> Option<SvmAccount> {
        let loader = self
            .mollusk
            .program_cache
            .load_program(pubkey)?
            .account_owner();

        Some(SvmAccount {
            owner: loader,
            executable: true,
            ..Default::default()
        })
    }

    pub fn account_map(&self) -> AccountMap {
        self.accounts
            .iter()
            .map(|(pubkey, account)| (*pubkey, Box::new(from_svm_account(account))))
            .collect()
    }
}

const INSTRUCTIONS_SYSVAR_ID: Pubkey =
    Pubkey::from_str_const("Sysvar1nstructions1111111111111111111111111");

pub fn from_svm_account(account: &SvmAccount) -> Account {
    Account {
        lamports: account.lamports,
        data: account.data.clone(),
        owner: account.owner,
        executable: account.executable,
        rent_epoch: account.rent_epoch,
    }
}

pub fn to_svm_account(account: &Account) -> SvmAccount {
    SvmAccount {
        lamports: account.lamports,
        data: account.data.clone(),
        owner: account.owner,
        executable: account.executable,
        rent_epoch: account.rent_epoch,
    }
}

pub fn to_svm_instruction(instruction: &Instruction) -> SvmInstruction {
    SvmInstruction {
        program_id: instruction.program_id,
        accounts: instruction
            .accounts
            .iter()
            .map(|meta| SvmAccountMeta {
                pubkey: meta.pubkey,
                is_signer: meta.is_signer,
                is_writable: meta.is_writable,
            })
            .collect(),
        data: instruction.data.clone(),
    }
}

pub mod constants {
    use solana_pubkey::Pubkey;

    pub const SNAPSHOT: &str = "slot-475716297.json";

    /// A local contract build, overriding the ELF the snapshot captured.
    pub const CONTRACT_ELF: &str = "smart_contract.so";

    pub const SOL: Pubkey = Pubkey::from_str_const("So11111111111111111111111111111111111111112");
    pub const USDC: Pubkey = Pubkey::from_str_const("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v");
    pub const CB_BTC: Pubkey =
        Pubkey::from_str_const("cbbtcf3aa214zXHbiAZQwf4122FBYbraNdFqgw4iMij");
    pub const USDT: Pubkey = Pubkey::from_str_const("Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB");

    /// The market `Fixture::load` defaults to, for the tests that only need
    /// one.
    pub const ASSET_MINT: Pubkey = CB_BTC;
    pub const CRNCY_MINT: Pubkey = USDC;
}

pub fn snapshot_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("mollusk_snapshots")
        .join(name)
}

fn parse_pubkey(value: &str, what: &str) -> Result<Pubkey> {
    value
        .parse()
        .with_context(|| format!("snapshot holds an unparseable {what}: {value:?}"))
}

// ---------------------------------------------------------------------------
// Token accounts
// ---------------------------------------------------------------------------

/// Offsets into an SPL token account. Written out rather than going through
/// `spl_token_interface::state::Account`, whose `Pubkey` comes from a
/// `solana-pubkey` a major behind this crate's.
mod token_account_layout {
    pub const MINT: std::ops::Range<usize> = 0..32;
    pub const OWNER: std::ops::Range<usize> = 32..64;
    pub const AMOUNT: std::ops::Range<usize> = 64..72;
    /// `AccountState`; 1 is `Initialized`.
    pub const STATE: usize = 108;
    pub const LEN: usize = 165;
}

/// An initialized SPL token account: no delegate, not native, no close
/// authority, which is what the zeroed `COption` tags already encode.
///
/// A wrong layout cannot pass silently - the token program rejects the
/// account and the swap fails.
pub fn token_account(mint: &Pubkey, owner: &Pubkey, amount: u64, program: Pubkey) -> SvmAccount {
    use token_account_layout as layout;

    let mut data = vec![0u8; layout::LEN];
    data[layout::MINT].copy_from_slice(mint.as_ref());
    data[layout::OWNER].copy_from_slice(owner.as_ref());
    data[layout::AMOUNT].copy_from_slice(&amount.to_le_bytes());
    data[layout::STATE] = 1;

    SvmAccount {
        lamports: LAMPORTS_PER_SOL,
        data,
        owner: program,
        executable: false,
        rent_epoch: 0,
    }
}

/// The `amount` an SPL token account holds.
pub fn token_amount(account: &SvmAccount) -> u64 {
    let bytes = &account.data[token_account_layout::AMOUNT];

    u64::from_le_bytes(bytes.try_into().expect("token account too short"))
}

/// A funded, system-owned wallet to sign with.
pub fn wallet() -> SvmAccount {
    SvmAccount {
        lamports: LAMPORTS_PER_SOL * 100,
        data: Vec::new(),
        owner: solana_system_interface::program::ID,
        executable: false,
        rent_epoch: 0,
    }
}

const LAMPORTS_PER_SOL: u64 = 1_000_000_000;
