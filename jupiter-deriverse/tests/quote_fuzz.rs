use anyhow::Result;

mod harness;

use harness::{
    helpers::liquidity,
    job::Job,
    runner,
    snapshot::{LocalProgram, Snapshot},
    types::Market,
};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let log = args.iter().any(|arg| arg == "--log");

    let override_tests: Option<usize> = args
        .iter()
        .position(|arg| arg == "--tests")
        .and_then(|at| args.get(at + 1))
        .map(|value| value.parse())
        .transpose()?;

    let state = Snapshot::committed()?.into_mollusk_with(&[LocalProgram::contract()])?;
    let mut jobs = Vec::new();

    for market in Market::ALL {
        let liquidity = liquidity(&state, &market.asset_mint, &market.crncy_mint)?;
        let tests = override_tests.unwrap_or(market.tests);

        println!(
            "{name:<12} px {px:<16} absorbs {buy} crncy ({bb} book + {rb} reserve) \
             / {sell} asset ({bs} book + {rs} reserve){similar}",
            name = market.name,
            px = liquidity.market_px,
            buy = liquidity.buy,
            bb = liquidity.book_buy,
            rb = liquidity.reserve_buy,
            sell = liquidity.sell,
            bs = liquidity.book_sell,
            rs = liquidity.reserve_sell,
            similar = if liquidity.similar_assets {
                "  (similar assets)"
            } else {
                ""
            },
        );

        jobs.extend(Job::both_sides(market, &liquidity, tests)?);
    }

    drop(state);

    runner::run(&jobs, log)
}
