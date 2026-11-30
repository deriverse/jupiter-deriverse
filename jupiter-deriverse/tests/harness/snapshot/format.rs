use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
};

use anyhow::{Context as _, Result};
use base64::{Engine, prelude::BASE64_STANDARD};
use mollusk_svm::Mollusk;
use serde::Deserialize;
use solana_pubkey::Pubkey;

use jupiter_deriverse::program_id::{self, VERSION};

use super::{LocalProgram, MolluskState};
use crate::harness::{SNAPSHOT, SvmAccount, snapshot_path};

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
        Self::read(snapshot_path(SNAPSHOT))
    }

    pub fn into_mollusk(self) -> Result<MolluskState> {
        self.into_mollusk_with(&[])
    }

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

fn parse_pubkey(value: &str, what: &str) -> Result<Pubkey> {
    value
        .parse()
        .with_context(|| format!("snapshot holds an unparseable {what}: {value:?}"))
}
