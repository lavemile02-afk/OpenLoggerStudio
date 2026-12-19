//! Quantity system: dimensions, units and conversions.
//!
//! A unit is a linear map to the base unit of its dimension:
//! `base = value * scale + offset`. The factors here come from the definitions of the units.
//! An export that uses its own factors keeps them in its extension.

#![deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

/// Physical dimension of a measured quantity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dimension {
    Temperature,
    Pressure,
    Length,
    Speed,
    Voltage,
    ElectricCurrent,
    Illuminance,
    /// Dimensionless ratio such as a relative humidity.
    Ratio,
}

impl Dimension {
    /// The name the driver contract uses for this dimension.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Temperature => "temperature",
            Self::Pressure => "pressure",
            Self::Length => "length",
            Self::Speed => "speed",
            Self::Voltage => "voltage",
            Self::ElectricCurrent => "electric-current",
            Self::Illuminance => "illuminance",
            Self::Ratio => "ratio",
        }
    }

    /// The dimension with this name, when the core knows it.
    pub fn by_name(name: &str) -> Option<Dimension> {
        [
            Dimension::Temperature,
            Dimension::Pressure,
            Dimension::Length,
            Dimension::Speed,
            Dimension::Voltage,
            Dimension::ElectricCurrent,
            Dimension::Illuminance,
            Dimension::Ratio,
        ]
        .into_iter()
        .find(|dimension| dimension.name() == name)
    }
}

/// One unit of a dimension.
#[derive(Debug, PartialEq)]
pub struct Unit {
    /// Stable identifier, used in stored files.
    pub id: &'static str,
    pub symbol: &'static str,
    pub dimension: Dimension,
    scale: f64,
    offset: f64,
}

macro_rules! units {
    ($($name:ident = $id:literal, $symbol:literal, $dimension:ident, $scale:expr, $offset:expr;)*) => {
        $(
            pub const $name: Unit = Unit {
                id: $id,
                symbol: $symbol,
                dimension: Dimension::$dimension,
                scale: $scale,
                offset: $offset,
            };
        )*
        /// Every unit known to the core.
        pub const ALL: &[&Unit] = &[$(&$name),*];
    };
}

units! {
    CELSIUS = "celsius", "°C", Temperature, 1.0, 273.15;
    FAHRENHEIT = "fahrenheit", "°F", Temperature, 5.0 / 9.0, 273.15 - 32.0 * 5.0 / 9.0;
    KELVIN = "kelvin", "K", Temperature, 1.0, 0.0;
    PASCAL = "pascal", "Pa", Pressure, 1.0, 0.0;
    HECTOPASCAL = "hectopascal", "hPa", Pressure, 100.0, 0.0;
    KILOPASCAL = "kilopascal", "kPa", Pressure, 1000.0, 0.0;
    MILLIBAR = "millibar", "mbar", Pressure, 100.0, 0.0;
    PSI = "psi", "psi", Pressure, 4.448_221_615_260_5 / 0.000_645_16, 0.0;
    MILLIMETRE_OF_MERCURY = "mmhg", "mm Hg", Pressure, 133.322_387_415, 0.0;
    INCH_OF_MERCURY = "inhg", "in Hg", Pressure, 133.322_387_415 * 25.4, 0.0;
    METRE = "metre", "m", Length, 1.0, 0.0;
    CENTIMETRE = "centimetre", "cm", Length, 0.01, 0.0;
    MILLIMETRE = "millimetre", "mm", Length, 0.001, 0.0;
    FOOT = "foot", "ft", Length, 0.3048, 0.0;
    INCH = "inch", "in", Length, 0.0254, 0.0;
    METRE_PER_SECOND = "metre_per_second", "m/s", Speed, 1.0, 0.0;
    KILOMETRE_PER_HOUR = "kilometre_per_hour", "km/h", Speed, 1.0 / 3.6, 0.0;
    MILE_PER_HOUR = "mile_per_hour", "mph", Speed, 0.447_04, 0.0;
    KNOT = "knot", "kn", Speed, 1852.0 / 3600.0, 0.0;
    VOLT = "volt", "V", Voltage, 1.0, 0.0;
    MILLIVOLT = "millivolt", "mV", Voltage, 0.001, 0.0;
    AMPERE = "ampere", "A", ElectricCurrent, 1.0, 0.0;
    MILLIAMPERE = "milliampere", "mA", ElectricCurrent, 0.001, 0.0;
    LUX = "lux", "lx", Illuminance, 1.0, 0.0;
    FRACTION = "fraction", "1", Ratio, 1.0, 0.0;
    PERCENT = "percent", "%", Ratio, 0.01, 0.0;
}

/// The two units do not measure the same thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IncompatibleUnits {
    pub from: Dimension,
    pub to: Dimension,
}

impl std::fmt::Display for IncompatibleUnits {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "cannot convert {:?} to {:?}", self.from, self.to)
    }
}

impl std::error::Error for IncompatibleUnits {}

/// Finds a unit by its stable identifier.
pub fn by_id(id: &str) -> Option<&'static Unit> {
    ALL.iter().copied().find(|unit| unit.id == id)
}

/// The text to show for a unit: the symbol of a unit the core knows, or the
/// text itself when it does not (decision 2026-12-17).
pub fn display(unit: &str) -> &str {
    match by_id(unit) {
        Some(found) => found.symbol,
        None => unit,
    }
}

/// Converts `value` from one unit to another of the same dimension.
pub fn convert(value: f64, from: &Unit, to: &Unit) -> Result<f64, IncompatibleUnits> {
    if from.dimension != to.dimension {
        return Err(IncompatibleUnits {
            from: from.dimension,
            to: to.dimension,
        });
    }
    if from.id == to.id {
        return Ok(value);
    }
    Ok((value * from.scale + from.offset - to.offset) / to.scale)
}

#[cfg(test)]
#[allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
    }

    #[test]
    fn known_values() {
        assert!(close(convert(100.0, &CELSIUS, &FAHRENHEIT).unwrap(), 212.0));
        assert!(close(convert(-40.0, &FAHRENHEIT, &CELSIUS).unwrap(), -40.0));
        assert!(close(convert(0.0, &CELSIUS, &KELVIN).unwrap(), 273.15));
        assert!(close(
            convert(1.0, &PSI, &KILOPASCAL).unwrap(),
            6.894_757_293_168_361
        ));
        assert!(close(convert(1.0, &FOOT, &INCH).unwrap(), 12.0));
    }

    #[test]
    fn every_pair_of_a_dimension_goes_and_comes_back() {
        for from in ALL {
            for to in ALL.iter().filter(|to| to.dimension == from.dimension) {
                for value in [-1234.5, -1.0, 0.0, 0.001, 99.828, 1e7] {
                    let there = convert(value, from, to).unwrap();
                    let back = convert(there, to, from).unwrap();
                    assert!(
                        (back - value).abs() <= 1e-6,
                        "{} -> {} -> {back}",
                        from.id,
                        to.id
                    );
                }
            }
        }
    }

    #[test]
    fn refuses_another_dimension() {
        assert!(convert(1.0, &CELSIUS, &PASCAL).is_err());
    }

    #[test]
    fn identifiers_are_unique() {
        for (index, unit) in ALL.iter().enumerate() {
            assert!(ALL[index + 1..].iter().all(|other| other.id != unit.id));
            assert_eq!(by_id(unit.id), Some(*unit));
        }
    }

    #[test]
    fn a_known_unit_shows_its_symbol_and_an_unknown_shows_its_text() {
        assert_eq!(display("celsius"), "°C");
        assert_eq!(display("hectopascal"), "hPa");
        assert_eq!(display("widgets"), "widgets");
        assert_eq!(display(""), "");
    }

    #[test]
    fn dimensions_go_by_name_both_ways() {
        for dimension in ALL.iter().map(|unit| unit.dimension) {
            assert_eq!(Dimension::by_name(dimension.name()), Some(dimension));
        }
        assert_eq!(
            Dimension::by_name("temperature"),
            Some(Dimension::Temperature)
        );
        assert_eq!(Dimension::by_name("nothing"), None);
    }
}
