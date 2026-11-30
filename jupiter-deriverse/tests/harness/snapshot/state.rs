use std::collections::{HashMap, HashSet};

use mollusk_svm::Mollusk;
use solana_pubkey::Pubkey;

use crate::harness::{
    AccountMap, INSTRUCTIONS_SYSVAR_ID, SvmAccount, SvmInstruction, helpers::from_svm_account,
};

pub struct MolluskState {
    pub mollusk: Mollusk,
    pub accounts: HashMap<Pubkey, SvmAccount>,
    pub(super) sysvars: HashMap<Pubkey, SvmAccount>,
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
