use crate::value_objects::Tick;
use rust_decimal::Decimal;
use rust_decimal::prelude::*;

/// Returns the price corresponding to a given tick.
/// P = 1.0001 ^ tick
///
/// # Errors
/// Returns an error if the tick is out of bounds or the price does not fit.
pub fn tick_to_price(tick: i32) -> Result<Decimal, &'static str> {
    let tick = Tick::new(tick).ok_or("Tick out of bounds")?;
    let price_f64 = 1.0001f64.powi(tick.index());
    Decimal::from_f64(price_f64).ok_or("Overflow converting price")
}

/// Returns the tick that contains a price: the highest one at or below it.
/// tick = floor(log_1.0001(P))
///
/// # Errors
/// Returns an error if the price is not positive or is out of bounds.
pub fn price_to_tick(price: Decimal) -> Result<i32, &'static str> {
    if price <= Decimal::ZERO {
        return Err("Price must be positive");
    }
    let price_f64 = price.to_f64().ok_or("Overflow converting price")?;
    // The margin absorbs the f64 error of prices that are exactly at a tick
    let tick = (price_f64.ln() / 1.0001f64.ln() + 1e-6).floor();
    Tick::new(tick as i32)
        .map(Tick::index)
        .ok_or("Tick out of bounds")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tick_to_price() {
        // Tick 0 -> Price 1
        let p = tick_to_price(0).unwrap();
        assert_eq!(p, Decimal::from(1));

        // Tick 100 -> 1.0001^100 ~= 1.010049
        let p100 = tick_to_price(100).unwrap();
        // Allow small error due to f64
        let expected = 1.01004966;
        let diff = (p100.to_f64().unwrap() - expected).abs();
        assert!(diff < 0.000001);
    }

    #[test]
    fn test_price_to_tick() {
        let t = price_to_tick(Decimal::from(1)).unwrap();
        assert_eq!(t, 0);

        // 1.0001^100 is 1.01004966209...
        let t2 = price_to_tick(Decimal::from_f64(1.01004967).unwrap()).unwrap();
        assert_eq!(t2, 100);
    }

    #[test]
    fn ticks_round_down_and_have_bounds() {
        for tick in [-200_000, -101, -1, 0, 1, 100, 200_000] {
            assert_eq!(price_to_tick(tick_to_price(tick).unwrap()), Ok(tick));
        }
        assert_eq!(price_to_tick(Decimal::new(99999, 5)), Ok(-1));
        assert!(tick_to_price(i32::MAX).is_err());
        assert!(price_to_tick(Decimal::ZERO).is_err());
    }
}
