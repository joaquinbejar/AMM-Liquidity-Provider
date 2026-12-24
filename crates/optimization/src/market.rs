use clmm_lp_domain::value_objects::price::Price;
use clmm_lp_domain::value_objects::price_range::PriceRange;
use clmm_lp_simulation::prelude::*;
use rust_decimal::Decimal;

/// Market conditions shared by all the candidates of an optimization.
#[derive(Clone, Copy)]
pub struct Market<'a> {
    /// Current price of token A in token B.
    pub price: Decimal,
    /// Price paths that start at the current price.
    pub paths: &'a MonteCarlo,
    /// Volume of the pool.
    pub volume: &'a dyn VolumeModel,
    /// Liquidity of the pool.
    pub liquidity: &'a dyn LiquidityModel,
}

impl Market<'_> {
    /// Returns the range around the current price. A width of 0.10 is ±5%.
    #[must_use]
    pub fn range(&self, width: Decimal) -> PriceRange {
        let half = self.price * width / Decimal::TWO;
        PriceRange::new(Price::new(self.price - half), Price::new(self.price + half))
    }

    /// Simulates a range width with a strategy.
    pub(crate) fn simulate(
        &self,
        config: &SimulationConfig,
        width: Decimal,
        strategy: &dyn RebalanceStrategy,
    ) -> Result<AggregateResult, SimulationError> {
        let config = SimulationConfig {
            initial_range: self.range(width),
            ..config.clone()
        };
        self.paths
            .run(&config, self.volume, self.liquidity, strategy)
    }
}
