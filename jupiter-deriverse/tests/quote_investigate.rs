//! Diagnostics for the amounts the fuzz found disagreeing.
//!
//! `#[ignore]`d: these print rather than assert, and exist to narrow down a
//! finding, not to guard against one.
//!
//! ```bash
//! cargo test --release --test quote_investigate -- --ignored --nocapture
//! ```

use anyhow::Result;
use drv_models::state::instrument::InstrAccountHeader;
use jupiter_deriverse::instrument::OffChainInstrAccountHeader;
use solana_pubkey::Pubkey;

mod harness;

use harness::{
    MolluskState,
    constants::{CB_BTC, USDC, USDT},
    fixture::{Fixture, Outcome, Prepared, instrument_address},
};

/// The three disagreements from the 13.1M-case run, all buy side.
const FINDINGS: [(&str, Pubkey, Pubkey, u64); 3] = [
    ("cbBTC/USDC", CB_BTC, USDC, 1_326_460_000),
    ("cbBTC/USDC", CB_BTC, USDC, 1_592_200_000),
    ("USDT/USDC", USDT, USDC, 32_859_700_000),
];

fn header(state: &MolluskState, asset: &Pubkey, crncy: &Pubkey) -> Result<InstrAccountHeader> {
    let address = instrument_address(state, asset, crncy)?;
    let account = state.account(&address).expect("instrument");

    Ok(*bytemuck::from_bytes::<InstrAccountHeader>(
        &account.data[..size_of::<InstrAccountHeader>()],
    ))
}

#[test]
#[ignore]
fn instrument_state() -> Result<()> {
    for (name, asset, crncy) in [("cbBTC/USDC", CB_BTC, USDC), ("USDT/USDC", USDT, USDC)] {
        let fixture = Fixture::load_market(asset, crncy)?;
        let header = header(&fixture.state, &asset, &crncy)?;

        println!("\n=== {name} ===");
        println!("market_px         {}", header.market_px());
        println!("last_px           {}", header.last_px);
        println!("best_bid/ask      {}/{}", header.best_bid, header.best_ask);
        println!("asset_tokens      {}", header.asset_tokens.value);
        println!("crncy_tokens      {}", header.crncy_tokens.value);
        println!("dec_factor        {}", header.dec_factor);
        println!("asset decs        {}", header.asset_token_decs_count);
        println!("crncy decs        {}", header.crncy_token_decs_count);
        println!("spot_fee_rate     {}", header.spot_fee_rate);
        println!("day_volatility    {}", header.day_volatility);
        println!("fixed_fee_rate    {}", header.fixed_fee_rate);
        println!("mask              {:#x}", header.mask.0);
        println!("ask_lines_count   {}", header.ask_lines_count);
        println!("bid_lines_count   {}", header.bid_lines_count);
        println!("ps                {}", header.ps);
    }

    Ok(())
}

#[test]
fn neighbourhood() -> Result<()> {
    const SPAN: i64 = 3;

    for (name, asset, crncy, amount) in FINDINGS {
        let fixture = Fixture::load_market(asset, crncy)?;
        let mut prepared = Prepared::from_fixture(&fixture, crncy, asset)?;

        println!("\n=== {name} buy, around {amount} ===");
        println!(
            "{a:>16}  {b:>16}  {c:>16}  {d:>6}  {e:>16}  {f:>12}",
            a = "amount",
            b = "quoted out",
            c = "engine out",
            d = "delta",
            e = "engine in",
            f = "fee",
        );

        for offset in -SPAN..=SPAN {
            let probe = (amount as i64 + offset) as u64;

            let quote = prepared.quote(probe);
            let outcome = prepared.execute(probe)?;

            match (quote, outcome) {
                (Ok(quote), Outcome::Filled(executed)) => {
                    let delta = quote.out_amount as i64 - executed.received as i64;
                    let flag = if delta == 0 { "" } else { "   <-- disagrees" };

                    println!(
                        "{probe:>16}  {quoted:>16}  {engine:>16}  {delta:>6}  \
                         {spent:>16}  {fee:>12}{flag}",
                        quoted = quote.out_amount,
                        engine = executed.received,
                        spent = executed.spent,
                        fee = quote.fee_amount,
                    );
                }
                (Ok(quote), Outcome::Rejected(rejection)) => {
                    println!(
                        "{probe:>16}  {quoted:>16}  {status:>16}  {detail}",
                        quoted = quote.out_amount,
                        status = "rejected",
                        detail = rejection.detail,
                    );
                }
                (Err(err), _) => println!("{probe:>16}  quote error: {err}"),
            }
        }
    }

    Ok(())
}

/// How wide is the disagreeing region? Walks outwards on the sampling grid the
/// fuzz used, to tell a one-off from a band.
#[test]
#[ignore]
fn width_on_the_grid() -> Result<()> {
    for (name, asset, crncy, amount) in FINDINGS {
        let fixture = Fixture::load_market(asset, crncy)?;
        let mut prepared = Prepared::from_fixture(&fixture, crncy, asset)?;

        // The step of the decade rule this amount came from.
        let step = 10u64.pow((amount as f64).log10().floor() as u32 - 5);
        let mut disagreeing = 0;
        let mut checked = 0;

        for index in -20i64..=20 {
            let probe = (amount as i64 + index * step as i64) as u64;

            if let (Ok(quote), Outcome::Filled(executed)) =
                (prepared.quote(probe), prepared.execute(probe)?)
            {
                checked += 1;
                if quote.out_amount != executed.received {
                    disagreeing += 1;
                }
            }
        }

        println!("{name} buy, {amount} (step {step}): {disagreeing}/{checked} disagree");
    }

    Ok(())
}

/// What the liquidity-derived sample space would be working from.
#[test]
#[ignore]
fn liquidity_bounds() -> Result<()> {
    use drv_models::{
        constants::trading_limitations::MIN_QTY,
        state::{
            masks::instr_mask::{InstrFlag, SimpleInstrMask},
            token::TokenState,
            types::{
                OrderSide,
                account_type::{SPOT_ASK_ORDERS, SPOT_BID_ORDERS, SPOT_LINES},
            },
        },
    };
    use jupiter_deriverse::{amm::DeriverseAmm, helper::Helper, order_book::OrderBook};

    for (name, asset, crncy) in [
        ("SOL/USDC", harness::constants::SOL, USDC),
        ("cbBTC/USDC", CB_BTC, USDC),
        ("USDT/USDC", USDT, USDC),
    ] {
        let fixture = Fixture::load_market(asset, crncy)?;
        let h = header(&fixture.state, &asset, &crncy)?;

        let token_id = |mint: &Pubkey| -> u32 {
            let account = fixture.state.account(&mint.new_token_acc()).unwrap();
            bytemuck::from_bytes::<TokenState>(&account.data[..size_of::<TokenState>()]).id
        };
        let (a, c) = (token_id(&asset), token_id(&crncy));
        let get = |tag: u32| {
            harness::from_svm_account(
                fixture
                    .state
                    .account(&Pubkey::new_spot_acc(tag, a, c))
                    .unwrap(),
            )
        };

        let book = OrderBook::new(
            &h,
            get(SPOT_LINES),
            get(SPOT_BID_ORDERS),
            get(SPOT_ASK_ORDERS),
        );
        let amm = DeriverseAmm::new(&h);

        let similar = h.mask.get_flag(InstrFlag::SimilarAssets);
        let px = h.market_px();
        let max_diff = if similar { px >> 4 } else { px >> 3 };
        let min_qty = if similar {
            h.similar_assets_min_qty.value
        } else {
            MIN_QTY
        };

        // The currency it takes to buy `min_qty` of the asset.
        let min_qty_in_crncy = (min_qty as f64 * px as f64 / h.dec_factor as f64) as i64;

        // Book depth within the price cap, both sides.
        let mut ask_sum = 0i64;
        let mut bid_sum = 0i64;
        for (_, line) in book.iter_asks() {
            if line.price <= px + max_diff {
                ask_sum += book.line_sum(&line, OrderSide::Ask, i64::MAX / 4)?.value;
            }
        }
        for (_, line) in book.iter_bids() {
            if line.price >= px - max_diff {
                bid_sum += book.line_sum(&line, OrderSide::Bid, i64::MAX / 4)?.value;
            }
        }

        // What the AMM absorbs before its price hits the cap.
        let amm_buy = amm.get_reversed_amm_sum(px + max_diff).map(|v| v.value);
        let amm_sell_qty = amm
            .get_amm_qty(px - max_diff, OrderSide::Bid)
            .map(|v| v.value);

        println!("\n=== {name} ===");
        println!("  similar_assets    {similar}");
        println!("  market_px         {px}");
        println!("  price cap +/-     {max_diff}");
        println!("  min_qty (asset)   {min_qty}");
        println!("  min_qty in crncy  {min_qty_in_crncy}");
        println!(
            "  reserves          {} asset / {} crncy",
            h.asset_tokens.value, h.crncy_tokens.value
        );
        println!("  book within cap   asks {ask_sum} crncy / bids {bid_sum} crncy");
        println!("  amm buy capacity  {amm_buy:?} crncy");
        println!("  amm sell capacity {amm_sell_qty:?} asset");
    }

    Ok(())
}
