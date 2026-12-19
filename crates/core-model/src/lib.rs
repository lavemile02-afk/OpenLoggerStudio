//! Common data model: time series, channels, quantities, events and metadata.
//!
//! A [`Dataset`] is never edited in place: processing steps produce a new one.

#![deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

pub mod time;

pub use time::{Civil, Instant};

/// How the source expressed time. Kept so that exports can reproduce it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TimeBasis {
    /// Offset from UTC. `None`: the source gave UTC only.
    pub offset_seconds: Option<i32>,
    pub zone_name: Option<String>,
    /// Verbatim value whose meaning is not established.
    pub source_field: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceIdentity {
    /// Registered by the driver, never matched by the core.
    pub vendor: String,
    pub model: Option<String>,
    pub serial: Option<String>,
    pub firmware: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChannelId(pub u32);

/// Where the values of a channel come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    Measured,
    Converted { from: ChannelId },
    Derived { step: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Channel {
    pub id: ChannelId,
    pub label: String,
    /// The physical quantity as text. `None`: raw signal with no meaning yet.
    pub quantity: Option<String>,
    /// The unit as text: a stable identifier the core may resolve through
    /// `core_units::by_id`, or the verbatim text of a unit it does not know.
    /// `None`: the source gave none.
    pub unit: Option<String>,
    /// Height relative to a reference, negative below.
    pub position_m: Option<f64>,
    pub origin: Origin,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Quality {
    #[default]
    Ok,
    /// The number stored with this flag is not meaningful.
    Missing,
    OutOfRange,
    Suspect,
    Excluded,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub channel: ChannelId,
    pub values: Vec<f64>,
    pub flags: Vec<Quality>,
}

/// Channels that share one time axis. Times are explicit: never rebuilt from an interval.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Series {
    pub times: Vec<Instant>,
    pub nominal_interval_s: Option<f64>,
    /// Each column is as long as `times`.
    pub columns: Vec<Column>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    Start,
    Stop,
    Connected,
    Detached,
    Attached,
    End,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub at: Instant,
    pub kind: EventKind,
    pub vendor_code: Option<u32>,
    pub detail: Option<String>,
}

/// Information entered by the user about where and how the logger was installed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Deployment {
    pub site: Option<String>,
    pub depth_m: Option<f64>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Provenance {
    /// SHA-256 of the sources, filled by the code that reads the files.
    pub source_sha256: Vec<String>,
    pub driver_id: String,
    pub driver_version: String,
    pub imported_at: Option<Instant>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dataset {
    pub device: DeviceIdentity,
    pub time_basis: TimeBasis,
    pub title: Option<String>,
    /// What the user should know about the data, such as a file cut short.
    pub warnings: Vec<String>,
    pub channels: Vec<Channel>,
    /// Several when channels have different time axes.
    pub series: Vec<Series>,
    pub events: Vec<Event>,
    pub deployment: Deployment,
    pub provenance: Provenance,
}

/// Why a [`Dataset`] is not consistent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    DuplicateChannel(ChannelId),
    UnknownChannel(ChannelId),
    /// A column does not have one value and one flag per time.
    LengthMismatch(ChannelId),
    /// The unit of a channel does not belong to its quantity.
    UnitMismatch(ChannelId),
}

impl std::fmt::Display for ModelError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::DuplicateChannel(id) => write!(formatter, "channel {} is declared twice", id.0),
            Self::UnknownChannel(id) => write!(formatter, "channel {} is not declared", id.0),
            Self::LengthMismatch(id) => {
                write!(formatter, "column of channel {} has the wrong length", id.0)
            }
            Self::UnitMismatch(id) => {
                write!(formatter, "unit of channel {} does not match", id.0)
            }
        }
    }
}

impl std::error::Error for ModelError {}

impl Dataset {
    pub fn channel(&self, id: ChannelId) -> Option<&Channel> {
        self.channels.iter().find(|channel| channel.id == id)
    }

    /// Checks the invariants that every consumer relies on.
    pub fn validate(&self) -> Result<(), ModelError> {
        let mut seen = std::collections::BTreeSet::new();
        for channel in &self.channels {
            if !seen.insert(channel.id) {
                return Err(ModelError::DuplicateChannel(channel.id));
            }
            // A unit the core knows is checked against the quantity it belongs
            // to; an unknown one is left as it is (decision 2026-12-17).
            let unit_dimension = channel
                .unit
                .as_deref()
                .and_then(core_units::by_id)
                .map(|known| known.dimension);
            let quantity_dimension = channel
                .quantity
                .as_deref()
                .and_then(core_units::Dimension::by_name);
            if let (Some(dimension), Some(wanted)) = (unit_dimension, quantity_dimension)
                && dimension != wanted
            {
                return Err(ModelError::UnitMismatch(channel.id));
            }
        }
        for series in &self.series {
            for column in &series.columns {
                if !seen.contains(&column.channel) {
                    return Err(ModelError::UnknownChannel(column.channel));
                }
                if column.values.len() != series.times.len()
                    || column.flags.len() != series.times.len()
                {
                    return Err(ModelError::LengthMismatch(column.channel));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Dataset {
        Dataset {
            channels: vec![Channel {
                id: ChannelId(1),
                label: "Temperature".to_owned(),
                quantity: Some("temperature".to_owned()),
                unit: Some(core_units::CELSIUS.id.to_owned()),
                position_m: Some(-0.06),
                origin: Origin::Measured,
            }],
            series: vec![Series {
                times: vec![
                    Instant::from_unix_micros(0),
                    Instant::from_unix_micros(60_000_000),
                ],
                nominal_interval_s: Some(60.0),
                columns: vec![Column {
                    channel: ChannelId(1),
                    values: vec![1.0, 2.0],
                    flags: vec![Quality::Ok; 2],
                }],
            }],
            ..Dataset::default()
        }
    }

    #[test]
    fn a_consistent_dataset_is_accepted() {
        assert_eq!(sample().validate(), Ok(()));
        assert_eq!(Dataset::default().validate(), Ok(()));
    }

    #[test]
    fn inconsistencies_are_named() {
        let mut short = sample();
        short.series.iter_mut().for_each(|series| {
            series.times.pop();
        });
        assert_eq!(
            short.validate(),
            Err(ModelError::LengthMismatch(ChannelId(1)))
        );

        let mut unknown = sample();
        unknown.channels.clear();
        assert_eq!(
            unknown.validate(),
            Err(ModelError::UnknownChannel(ChannelId(1)))
        );

        let mut twice = sample();
        twice.channels.extend(twice.channels.clone());
        assert_eq!(
            twice.validate(),
            Err(ModelError::DuplicateChannel(ChannelId(1)))
        );

        let mut unit = sample();
        unit.channels.iter_mut().for_each(|channel| {
            channel.unit = Some(core_units::PASCAL.id.to_owned());
        });
        assert_eq!(unit.validate(), Err(ModelError::UnitMismatch(ChannelId(1))));
    }

    #[test]
    fn an_unknown_unit_is_not_checked_against_the_quantity() {
        let mut dataset = sample();
        dataset.channels.iter_mut().for_each(|channel| {
            channel.unit = Some("widgets".to_owned());
        });
        assert_eq!(dataset.validate(), Ok(()));
    }
}
