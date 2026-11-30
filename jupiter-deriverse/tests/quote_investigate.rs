use anyhow::Result;
use jupiter_deriverse::instrument::OffChainInstrAccountHeader;
use solana_pubkey::Pubkey;

mod harness;

use harness::{
    fixture::Fixture,
    helpers::{instrument_header, liquidity},
    mints::{CB_BTC, USDC, USDT},
    prepared::Prepared,
    types::{Market, Outcome},
};

pub struct Finding {
    pub market: &'static str,
    pub asset_mint: Pubkey,
    pub crncy_mint: Pubkey,
    pub amount: u64,
}

pub const FINDINGS: [Finding; 3] = [
    Finding {
        market: "cbBTC/USDC",
        asset_mint: CB_BTC,
        crncy_mint: USDC,
        amount: 1_326_460_000,
    },
    Finding {
        market: "cbBTC/USDC",
        asset_mint: CB_BTC,
        crncy_mint: USDC,
        amount: 1_592_200_000,
    },
    Finding {
        market: "USDT/USDC",
        asset_mint: USDT,
        crncy_mint: USDC,
        amount: 32_859_700_000,
    },
];

#[test]
#[ignore]
fn instrument_state() -> Result<()> {
    for market in Market::ALL {
        let fixture = Fixture::load_market(market.asset_mint, market.crncy_mint)?;
        let header = instrument_header(&fixture.state, &market.asset_mint, &market.crncy_mint)?;

        println!("\n=== {} ===", market.name);
        println!("market_px         {}", header.market_px());
        println!("last_px           {}", header.last_px);
        println!("best_bid/ask      {}/{}", header.best_bid, header.best_ask);
        println!("asset_tokens      {}", header.asset_tokens.value);
        println!("crncy_tokens      {}", header.crncy_tokens.value);
        println!("dec_factor        {}", header.dec_factor);
        println!("spot_fee_rate     {}", header.spot_fee_rate);
        println!("day_volatility    {}", header.day_volatility);
        println!("mask              {:#x}", header.mask.0);
        println!(
            "ask/bid lines     {}/{}",
            header.ask_lines_count, header.bid_lines_count
        );
    }

    Ok(())
}

#[test]
#[ignore]
fn liquidity_bounds() -> Result<()> {
    for market in Market::ALL {
        let fixture = Fixture::load_market(market.asset_mint, market.crncy_mint)?;
        let liquidity = liquidity(&fixture.state, &market.asset_mint, &market.crncy_mint)?;

        println!("\n=== {} ===", market.name);
        println!("  market_px   {}", liquidity.market_px);
        println!(
            "  buy         {} ({} book + {} reserve)",
            liquidity.buy, liquidity.book_buy, liquidity.reserve_buy
        );
        println!(
            "  sell        {} ({} book + {} reserve)",
            liquidity.sell, liquidity.book_sell, liquidity.reserve_sell
        );
        println!("  similar     {}", liquidity.similar_assets);
    }

    Ok(())
}

#[test]
#[ignore]
fn neighbourhood() -> Result<()> {
    const SPAN: i64 = 3;

    for finding in FINDINGS {
        let fixture = Fixture::load_market(finding.asset_mint, finding.crncy_mint)?;
        let mut prepared =
            Prepared::from_fixture(&fixture, finding.crncy_mint, finding.asset_mint)?;

        println!(
            "\n=== {} buy, around {} ===",
            finding.market, finding.amount
        );
        println!(
            "{a:>16}  {b:>16}  {c:>16}  {d:>6}",
            a = "amount",
            b = "quoted out",
            c = "engine out",
            d = "delta",
        );

        for offset in -SPAN..=SPAN {
            let probe = (finding.amount as i64 + offset) as u64;

            match (prepared.quote(probe), prepared.execute(probe)?) {
                (Ok(quote), Outcome::Filled(executed)) => {
                    let delta = quote.out_amount as i64 - executed.received as i64;
                    let flag = if delta == 0 { "" } else { "   <-- disagrees" };

                    println!(
                        "{probe:>16}  {quoted:>16}  {engine:>16}  {delta:>6}{flag}",
                        quoted = quote.out_amount,
                        engine = executed.received,
                    );
                }
                (Ok(quote), Outcome::Rejected(rejection)) => println!(
                    "{probe:>16}  {quoted:>16}  {status:>16}  {detail}",
                    quoted = quote.out_amount,
                    status = "rejected",
                    detail = rejection.detail,
                ),
                (Err(err), _) => println!("{probe:>16}  quote error: {err}"),
            }
        }
    }

    Ok(())
}
