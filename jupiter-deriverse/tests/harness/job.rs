use anyhow::Result;

use super::{
    DENSE_BAND, HEADROOM, helpers::Liquidity, sample_space::SampleSpace, types::Market, types::Side,
};

pub struct Job {
    pub market: Market,
    pub side: Side,
    pub space: SampleSpace,
}

impl Job {
    pub fn new(market: Market, side: Side, space: SampleSpace) -> Self {
        Self {
            market,
            side,
            space,
        }
    }

    pub fn both_sides(market: Market, liquidity: &Liquidity, tests: usize) -> Result<Vec<Self>> {
        Side::BOTH
            .into_iter()
            .map(|side| {
                Ok(Self::new(
                    market,
                    side,
                    space(side.max_input(liquidity), tests)?,
                ))
            })
            .collect()
    }

    pub fn label(&self) -> String {
        format!("{} {}", self.market.name, self.side.label())
    }
}

fn space(max_input: u64, tests: usize) -> Result<SampleSpace> {
    let dense = DENSE_BAND as usize;

    anyhow::ensure!(
        tests > dense,
        "{tests} cases cannot cover a {dense}-wide dense band; raise `tests`",
    );

    let upper = (max_input as f64 * HEADROOM) as u64;

    anyhow::ensure!(
        upper > DENSE_BAND,
        "a side absorbing only {max_input} is narrower than the \
         {DENSE_BAND}-wide dense band",
    );

    let coarse = ((upper - DENSE_BAND) / (tests - dense) as u64).max(1);

    let mut space = SampleSpace::new(0, upper);
    space.add_rule(1, dense).add_rule(coarse, tests - dense);

    Ok(space)
}
