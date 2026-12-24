use rust_decimal::Decimal;

/// Trait for modeling the trading volume of the pool.
pub trait VolumeModel {
    /// Returns the volume traded during a step, in token B.
    fn volume(&self, step: usize) -> Decimal;
}

/// Same volume in every step.
#[derive(Debug, Clone)]
pub struct ConstantVolume(pub Decimal);

impl VolumeModel for ConstantVolume {
    fn volume(&self, _step: usize) -> Decimal {
        self.0
    }
}

/// Real volume of each step. Steps without data have no volume.
#[derive(Debug, Clone)]
pub struct HistoricalVolume(pub Vec<Decimal>);

impl VolumeModel for HistoricalVolume {
    fn volume(&self, step: usize) -> Decimal {
        self.0.get(step).copied().unwrap_or(Decimal::ZERO)
    }
}
