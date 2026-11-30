//! How much a market can actually absorb, per side.
//!
//! The AMM is `x * y = k`, so there is no input it refuses - the output just
//! asymptotes. What bounds it is the price cap `quote` applies: `px +/- px>>3`,
//! or `px>>4` when the instrument is flagged `SimilarAssets`. Past that the
//! quote stops filling, so anything beyond is a trade that cannot happen.
//!
//! The ceiling is therefore the book depth inside that cap plus whatever the
//! AMM absorbs on the way to it. Reserves alone will not do: USDT/USDC holds
//! none at all and yet has the deepest book of the three.

use anyhow::Result;
use drv_models::state::{
    instrument::InstrAccountHeader,
    masks::instr_mask::{InstrFlag, SimpleInstrMask},
    token::TokenState,
    types::{
        OrderSide,
        account_type::{SPOT_ASK_ORDERS, SPOT_BID_ORDERS, SPOT_LINES},
    },
};
use jupiter_deriverse::{
    amm::DeriverseAmm, helper::Helper, instrument::OffChainInstrAccountHeader,
    order_book::OrderBook, orders_linked_list::OrdersSugar,
};
use solana_pubkey::Pubkey;

use super::{MolluskState, fixture::instrument_address, from_svm_account};

#[derive(Clone, Copy, Debug)]
pub struct Liquidity {
    /// Currency the market absorbs before the price cap - the buy side's input.
    pub buy: u64,
    /// Asset the market absorbs before the price cap - the sell side's input.
    pub sell: u64,
    /// For reporting: where the cap sits.
    pub market_px: i64,
    pub price_cap: i64,
    pub similar_assets: bool,
}

/// Depth of one side of the book within the cap, counted in the units that
/// side's taker pays with: currency for a buy, asset quantity for a sell.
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
    let amm = DeriverseAmm::new(&header);

    let similar_assets = header.mask.get_flag(InstrFlag::SimilarAssets);
    let market_px = header.market_px();
    let price_cap = if similar_assets {
        market_px >> 4
    } else {
        market_px >> 3
    };

    // Buying walks the asks and pays currency, so the asks are counted by
    // their `sum`.
    let mut buy = 0i128;
    for (_, line) in book.iter_asks() {
        if line.price > market_px + price_cap {
            break;
        }

        let mut orders = book.ask_orders.iter_from(line.begin);
        while let Some((_, order)) = orders.next() {
            buy += order.sum.value as i128;
        }
    }
    buy += amm
        .get_reversed_amm_sum(market_px + price_cap)
        .map(|sum| sum.value as i128)
        .unwrap_or(0);

    // Selling walks the bids and pays the asset, so the bids are counted by
    // their `qty`.
    let mut sell = 0i128;
    for (_, line) in book.iter_bids() {
        if line.price < market_px - price_cap {
            break;
        }

        let mut orders = book.bid_orders.iter_from(line.begin);
        while let Some((_, order)) = orders.next() {
            sell += order.qty.value as i128;
        }
    }
    sell += amm
        .get_amm_qty(market_px - price_cap, OrderSide::Bid)
        .map(|qty| qty.value as i128)
        .unwrap_or(0);

    Ok(Liquidity {
        buy: buy.max(0) as u64,
        sell: sell.max(0) as u64,
        market_px,
        price_cap,
        similar_assets,
    })
}
