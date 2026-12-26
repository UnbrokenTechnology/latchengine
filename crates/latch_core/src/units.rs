//! Convert authored values once, before they enter the integer simulation.
use crate::{time::TICK_DURATION, Position, Velocity};

pub const UNITS_PER_METER: i32 = 100_000;
pub(crate) const UNITS_PER_MPS: i32 =
    (UNITS_PER_METER as u128 * TICK_DURATION.as_nanos() / 1_000_000_000) as i32;

#[derive(Debug, thiserror::Error)]
#[error("{axis} = {value} {unit} must be finite and within {min}..={max} {unit}")]
pub struct UnitError {
    axis: &'static str,
    value: f64,
    unit: &'static str,
    min: f64,
    max: f64,
}

/// Meters written in the code of a game, for macros such as `define_range!`.
/// What is not above 0 or too large does not compile.
#[doc(hidden)]
pub const fn fixed_meters(meters: f64) -> i32 {
    let units = meters * UNITS_PER_METER as f64;
    assert!(units >= 0.5, "a distance must be above 0 METERS");
    assert!(
        units < i32::MAX as f64,
        "a distance must be below 21474.8 METERS"
    );
    // To the nearest unit: 1.15 * 100,000 is a little below 115,000.
    (units + 0.5) as i32
}

fn convert(
    axis: &'static str,
    value: f64,
    scale: i32,
    unit: &'static str,
) -> Result<i32, UnitError> {
    let scale = f64::from(scale);
    let min = f64::from(i32::MIN) / scale;
    let max = f64::from(i32::MAX) / scale;
    if !(min..=max).contains(&value) {
        return Err(UnitError {
            axis,
            value,
            unit,
            min,
            max,
        });
    }
    // IEEE binary64 multiply and round to nearest, with halfway cases away from zero.
    Ok((value * scale).round() as i32)
}

impl Position {
    /// World coordinates in meters. Positive y points up in a 2D room.
    pub fn meters(x: f64, y: f64, z: f64) -> Result<Self, UnitError> {
        Ok(Self {
            x: convert("x", x, UNITS_PER_METER, "m")?,
            y: convert("y", y, UNITS_PER_METER, "m")?,
            z: convert("z", z, UNITS_PER_METER, "m")?,
        })
    }
}

impl Velocity {
    /// Meters per second, rounded once to integer displacement per tick.
    pub fn meters_per_second(x: f64, y: f64, z: f64) -> Result<Self, UnitError> {
        Ok(Self {
            x: convert("x", x, UNITS_PER_MPS, "m/s")?,
            y: convert("y", y, UNITS_PER_MPS, "m/s")?,
            z: convert("z", z, UNITS_PER_MPS, "m/s")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metric_input_rounds_both_signs_including_ties() {
        assert_eq!(
            Position::meters(0.000005, -0.000005, 0.000016).unwrap(),
            Position { x: 1, y: -1, z: 2 }
        );
        assert_eq!(
            Velocity::meters_per_second(2.5, -0.0003125, 0.0003125).unwrap(),
            Velocity::new(4000, -1, 1)
        );
        assert_eq!(
            Velocity::meters_per_second(-2.5, 0.0003, -0.0004).unwrap(),
            Velocity::new(-4000, 0, -1)
        );
    }

    #[test]
    fn checked_before_integer_conversion() {
        let p = Position::meters(-21474.83648, 21474.83647, 0.0).unwrap();
        assert_eq!((p.x, p.y), (i32::MIN, i32::MAX));
        for bad in [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            21474.83648,
            -21474.83649,
        ] {
            assert!(Position::meters(0., bad, 0.)
                .unwrap_err()
                .to_string()
                .contains("y ="));
        }
        assert!(Velocity::meters_per_second(0., 0., 1.4e6)
            .unwrap_err()
            .to_string()
            .contains("m/s"));
    }
}
