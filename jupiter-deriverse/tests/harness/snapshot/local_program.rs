use std::path::PathBuf;

use solana_pubkey::Pubkey;

use jupiter_deriverse::program_id;

use crate::harness::{CONTRACT_ELF, snapshot_path};

pub struct LocalProgram {
    pub program_id: Pubkey,
    pub path: PathBuf,
}

impl LocalProgram {
    pub fn contract() -> Self {
        Self {
            program_id: program_id::ID,
            path: snapshot_path(CONTRACT_ELF),
        }
    }
}
