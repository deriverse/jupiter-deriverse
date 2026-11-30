#![allow(dead_code)]

pub mod case;
pub mod fixture;
pub mod helpers;
pub mod job;
pub mod prepared;
pub mod reporting;
pub mod runner;
pub mod sample_space;
pub mod snapshot;
pub mod types;

use std::{collections::HashMap, path::PathBuf};

pub use mollusk_account::Account as SvmAccount;
pub use mollusk_instruction::Instruction as SvmInstruction;
use solana_account::Account;
use solana_pubkey::Pubkey;

pub type AccountMap = HashMap<Pubkey, Box<Account>>;

pub mod mints {
    use solana_pubkey::Pubkey;

    pub const SOL: Pubkey = Pubkey::from_str_const("So11111111111111111111111111111111111111112");
    pub const USDC: Pubkey = Pubkey::from_str_const("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v");
    pub const CB_BTC: Pubkey =
        Pubkey::from_str_const("cbbtcf3aa214zXHbiAZQwf4122FBYbraNdFqgw4iMij");
    pub const USDT: Pubkey = Pubkey::from_str_const("Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB");
}

pub const SNAPSHOT: &str = "slot-475862802.json";

pub const CONTRACT_ELF: &str = "smart_contract.so";

pub const CB_BTC: Pubkey = Pubkey::from_str_const("cbbtcf3aa214zXHbiAZQwf4122FBYbraNdFqgw4iMij");

pub const TRADER: Pubkey = Pubkey::from_str_const("7Lq3kS2qYk8Z3nKq2eQb2RTVAhCrPPyX2PuMsXgPoWDF");
pub const FUNDING: u64 = 1_000_000_000_000_000;
pub const LAMPORTS_PER_SOL: u64 = 1_000_000_000;

pub const INSTRUCTIONS_SYSVAR_ID: Pubkey =
    Pubkey::from_str_const("Sysvar1nstructions1111111111111111111111111");

pub const TOKEN_ACCOUNT_MINT: std::ops::Range<usize> = 0..32;
pub const TOKEN_ACCOUNT_OWNER: std::ops::Range<usize> = 32..64;
pub const TOKEN_ACCOUNT_AMOUNT: std::ops::Range<usize> = 64..72;
pub const TOKEN_ACCOUNT_STATE: usize = 108;
pub const TOKEN_ACCOUNT_LEN: usize = 165;
pub const TOKEN_ACCOUNT_INITIALIZED: u8 = 1;

pub const DENSE_BAND: u64 = 10_000;
pub const HEADROOM: f64 = 1.01;
pub const CHUNKS_PER_THREAD: usize = 1;
pub const DECLINES: &str = "fuzz-reports/declines.txt";
pub const COMPUTE_UNIT_LIMIT: u64 = 1_400_000;

pub const ERR_FAILED_TO_SWAP: u32 = 295;
pub const ERR_INVALID_QUANTITY: u32 = 130;

pub const HEADER: &str = "        amount      quoted out      engine out       engine in        CU";

pub fn snapshot_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("mollusk_snapshots")
        .join(name)
}
