use anyhow::{Context as _, Result};
use drv_models::state::{
    instrument::InstrAccountHeader,
    masks::instr_mask::{InstrFlag, SimpleInstrMask},
    token::TokenState,
    types::account_type::{INSTR, SPOT_ASK_ORDERS, SPOT_BID_ORDERS, SPOT_LINES},
};
use jupiter_deriverse::{
    helper::Helper, instrument::OffChainInstrAccountHeader, order_book::OrderBook,
    orders_linked_list::OrdersSugar,
};
use mollusk_instruction::AccountMeta as SvmAccountMeta;
use solana_account::Account;
use solana_instruction::Instruction;
use solana_pubkey::Pubkey;

use super::{
    LAMPORTS_PER_SOL, SvmAccount, SvmInstruction, TOKEN_ACCOUNT_AMOUNT, TOKEN_ACCOUNT_INITIALIZED,
    TOKEN_ACCOUNT_LEN, TOKEN_ACCOUNT_MINT, TOKEN_ACCOUNT_OWNER, TOKEN_ACCOUNT_STATE,
    snapshot::MolluskState,
};

pub fn from_svm_account(account: &SvmAccount) -> Account {
    Account {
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

pub fn token_account(mint: &Pubkey, owner: &Pubkey, amount: u64, program: Pubkey) -> SvmAccount {
    let mut data = vec![0u8; TOKEN_ACCOUNT_LEN];
    data[TOKEN_ACCOUNT_MINT].copy_from_slice(mint.as_ref());
    data[TOKEN_ACCOUNT_OWNER].copy_from_slice(owner.as_ref());
    data[TOKEN_ACCOUNT_AMOUNT].copy_from_slice(&amount.to_le_bytes());
    data[TOKEN_ACCOUNT_STATE] = TOKEN_ACCOUNT_INITIALIZED;

    SvmAccount {
        lamports: LAMPORTS_PER_SOL,
        data,
        owner: program,
        executable: false,
        rent_epoch: 0,
    }
}

pub fn token_amount(account: &SvmAccount) -> u64 {
    let bytes = &account.data[TOKEN_ACCOUNT_AMOUNT];

    u64::from_le_bytes(bytes.try_into().expect("token account too short"))
}

pub fn wallet() -> SvmAccount {
    SvmAccount {
        lamports: LAMPORTS_PER_SOL * 100,
        data: Vec::new(),
        owner: solana_system_interface::program::ID,
        executable: false,
        rent_epoch: 0,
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

pub fn instrument_header(
    state: &MolluskState,
    asset_mint: &Pubkey,
    crncy_mint: &Pubkey,
) -> Result<InstrAccountHeader> {
    let address = instrument_address(state, asset_mint, crncy_mint)?;
    let account = state
        .account(&address)
        .with_context(|| format!("instrument {address} not in the snapshot"))?;

    Ok(*bytemuck::from_bytes::<InstrAccountHeader>(
        &account.data[..size_of::<InstrAccountHeader>()],
    ))
}

#[derive(Clone, Copy, Debug)]
pub struct Liquidity {
    pub buy: u64,
    pub sell: u64,
    pub market_px: i64,
    pub book_buy: u64,
    pub book_sell: u64,
    pub reserve_buy: u64,
    pub reserve_sell: u64,
    pub similar_assets: bool,
}

pub fn liquidity(state: &MolluskState, asset: &Pubkey, crncy: &Pubkey) -> Result<Liquidity> {
    let address = instrument_address(state, asset, crncy)?;
    let account = state
        .account(&address)
        .ok_or_else(|| anyhow::anyhow!("instrument {address} not in the snapshot"))?;
    let header = *bytemuck::from_bytes::<InstrAccountHeader>(
        &account.data[..size_of::<InstrAccountHeader>()],
    );

    let token_id = |mint: &Pubkey| -> Result<u32> {
        let account = state
            .account(&mint.new_token_acc())
            .ok_or_else(|| anyhow::anyhow!("token state for {mint} not in the snapshot"))?;

        Ok(bytemuck::from_bytes::<TokenState>(&account.data[..size_of::<TokenState>()]).id)
    };
    let (asset_id, crncy_id) = (token_id(asset)?, token_id(crncy)?);

    let spot = |tag: u32| -> Result<_> {
        let key = Pubkey::new_spot_acc(tag, asset_id, crncy_id);

        state
            .account(&key)
            .map(from_svm_account)
            .ok_or_else(|| anyhow::anyhow!("{key} not in the snapshot"))
    };

    let book = OrderBook::new(
        &header,
        spot(SPOT_LINES)?,
        spot(SPOT_BID_ORDERS)?,
        spot(SPOT_ASK_ORDERS)?,
    );

    let similar_assets = header.mask.get_flag(InstrFlag::SimilarAssets);
    let market_px = header.market_px();

    let mut book_buy = 0;
    for (_, line) in book.iter_asks() {
        let mut orders = book.ask_orders.iter_from(line.begin);
        while let Some((_, order)) = orders.next() {
            book_buy += order.sum.value as u64;
        }
    }

    let mut book_sell = 0;
    for (_, line) in book.iter_bids() {
        let mut orders = book.bid_orders.iter_from(line.begin);
        while let Some((_, order)) = orders.next() {
            book_sell += order.qty.value as u64;
        }
    }

    let reserve_buy = header.crncy_tokens.value as u64;
    let reserve_sell = header.asset_tokens.value as u64;

    Ok(Liquidity {
        buy: book_buy.saturating_add(reserve_buy),
        sell: book_sell.saturating_add(reserve_sell),
        market_px,
        book_buy,
        book_sell,
        reserve_buy,
        reserve_sell,
        similar_assets,
    })
}
