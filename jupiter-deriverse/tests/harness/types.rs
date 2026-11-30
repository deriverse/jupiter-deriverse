use solana_pubkey::Pubkey;

use super::{
    helpers::Liquidity,
    mints::{CB_BTC, SOL, USDC, USDT},
};

#[derive(Clone, Copy)]
pub struct Market {
    pub name: &'static str,
    pub asset_mint: Pubkey,
    pub crncy_mint: Pubkey,
    pub tests: usize,
}

impl Market {
    pub const SOL_USDC: Self = Self {
        name: "SOL/USDC",
        asset_mint: SOL,
        crncy_mint: USDC,
        tests: 1_250_000,
    };

    pub const CB_BTC_USDC: Self = Self {
        name: "cbBTC/USDC",
        asset_mint: CB_BTC,
        crncy_mint: USDC,
        tests: 1_250_000,
    };

    pub const USDT_USDC: Self = Self {
        name: "USDT/USDC",
        asset_mint: USDT,
        crncy_mint: USDC,
        tests: 1_250_000,
    };

    pub const ALL: [Self; 3] = [Self::SOL_USDC, Self::CB_BTC_USDC, Self::USDT_USDC];
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Buy,
    Sell,
}

impl Side {
    pub const BOTH: [Self; 2] = [Self::Buy, Self::Sell];

    pub fn mints(self, market: &Market) -> (Pubkey, Pubkey) {
        match self {
            Self::Buy => (market.crncy_mint, market.asset_mint),
            Self::Sell => (market.asset_mint, market.crncy_mint),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Buy => "crncy -> asset",
            Self::Sell => "asset -> crncy",
        }
    }

    pub fn max_input(self, liquidity: &Liquidity) -> u64 {
        match self {
            Self::Buy => liquidity.buy,
            Self::Sell => liquidity.sell,
        }
    }
}

pub struct Task<'a> {
    pub job: usize,
    pub amounts: &'a [u64],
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
    pub code: Option<u32>,
    pub detail: String,
}
