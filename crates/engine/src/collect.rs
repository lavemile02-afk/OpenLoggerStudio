//! Rebuilds a dataset from what a driver sends to its sink.

use std::collections::BTreeMap;

use core_driver::Source;
use core_driver::contract::{
    ChannelInfo, ColumnData, DatasetSink, Driver, DriverError, EventInfo, HostServices,
    QualityFlag, Setting,
};
use core_model::{
    Channel, ChannelId, Column, Dataset, DeviceIdentity, Event, EventKind, Instant, Origin,
    Quality, Series,
};
use std::sync::Arc;

use sha2::{Digest, Sha256};

#[derive(Default)]
struct Collected {
    dataset: Dataset,
    /// By the series number of the driver.
    series: BTreeMap<u32, Series>,
}

impl DatasetSink for Collected {
    fn device(&mut self, value: &DeviceIdentity) {
        self.dataset.device = value.clone();
    }

    fn time_basis(&mut self, offset_seconds: Option<i32>, zone_name: Option<String>) {
        self.dataset.time_basis.offset_seconds = offset_seconds;
        self.dataset.time_basis.zone_name = zone_name;
    }

    fn channels(&mut self, values: &[ChannelInfo]) {
        self.dataset.channels = values
            .iter()
            .map(|channel| Channel {
                id: ChannelId(channel.id),
                label: channel.label.clone(),
                quantity: channel.quantity.clone(),
                unit: channel.unit.clone(),
                position_m: channel.position_m,
                origin: Origin::Measured,
            })
            .collect();
    }

    /// A series may arrive in several pieces, each with the same channels.
    fn samples(
        &mut self,
        series: u32,
        times_micros: &[i64],
        columns: &[ColumnData],
    ) -> Result<(), DriverError> {
        let series = self.series.entry(series).or_default();
        series.times.extend(
            times_micros
                .iter()
                .map(|&time| Instant::from_unix_micros(time)),
        );
        for column in columns {
            let id = ChannelId(column.channel);
            let flags = column.quality_flags.iter().map(|&flag| quality(flag));
            match series.columns.iter_mut().find(|known| known.channel == id) {
                Some(known) => {
                    known.values.extend_from_slice(&column.values);
                    known.flags.extend(flags);
                }
                None => series.columns.push(Column {
                    channel: id,
                    values: column.values.clone(),
                    flags: flags.collect(),
                }),
            }
        }
        Ok(())
    }

    fn title(&mut self, text: &str) {
        self.dataset.title = Some(text.to_owned());
    }

    fn warning(&mut self, message: &str) {
        self.dataset.warnings.push(message.to_owned());
    }

    fn events(&mut self, values: &[EventInfo]) -> Result<(), DriverError> {
        self.dataset.events.extend(values.iter().map(|event| Event {
            at: Instant::from_unix_micros(event.at_micros),
            kind: event_kind(&event.kind),
            vendor_code: event.vendor_code,
            detail: event.detail.clone(),
        }));
        Ok(())
    }

    /// Attachments have no place in the dataset; the raw image keeps them.
    fn attachment(&mut self, _: &str, _: &str, _: &[u8]) -> Result<(), DriverError> {
        Ok(())
    }
}

fn quality(flag: QualityFlag) -> Quality {
    match flag {
        QualityFlag::Ok => Quality::Ok,
        QualityFlag::Missing => Quality::Missing,
        QualityFlag::OutOfRange => Quality::OutOfRange,
        QualityFlag::Suspect => Quality::Suspect,
        QualityFlag::Excluded => Quality::Excluded,
    }
}

fn event_kind(name: &str) -> EventKind {
    match name {
        "start" => EventKind::Start,
        "stop" => EventKind::Stop,
        "connected" => EventKind::Connected,
        "detached" => EventKind::Detached,
        "attached" => EventKind::Attached,
        "end" => EventKind::End,
        _ => EventKind::Other,
    }
}

/// Decodes raw data with a driver. What the driver sends is checked before it
/// becomes a dataset.
pub fn decode(
    driver: &dyn Driver,
    sources: &[Source],
    options: &[Setting],
    host: &Arc<dyn HostServices>,
) -> Result<Dataset, DriverError> {
    let mut collected = Collected::default();
    driver.decode(sources, options, &mut collected, host)?;
    let mut dataset = collected.dataset;
    dataset.series = collected.series.into_values().collect();
    if let Some(channel) = dataset.channels.iter().find(|channel| {
        channel
            .unit
            .as_deref()
            .is_none_or(|unit| unit.trim().is_empty())
    }) {
        return Err(DriverError::InvalidData(format!(
            "the extension gives no unit for the channel {}",
            channel.label
        )));
    }
    dataset
        .validate()
        .map_err(|error| DriverError::InvalidData(error.to_string()))?;
    dataset.provenance.driver_id = driver.id().to_owned();
    dataset.provenance.driver_version = driver.version().to_owned();
    dataset.provenance.source_sha256 = sources
        .iter()
        .map(|source| {
            Sha256::digest(source.bytes)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect()
        })
        .collect();
    Ok(dataset)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(values: &[f64]) -> ColumnData {
        ColumnData {
            channel: 0,
            values: values.to_vec(),
            quality_flags: vec![QualityFlag::Ok; values.len()],
        }
    }

    struct Pieces(&'static [f64]);

    impl Driver for Pieces {
        fn id(&self) -> &str {
            "pieces"
        }

        fn version(&self) -> &str {
            "1"
        }

        fn capabilities(&self) -> &[core_driver::contract::Capability] {
            &[]
        }

        fn decode(
            &self,
            _: &[Source],
            _: &[core_driver::contract::Setting],
            output: &mut dyn DatasetSink,
            _: &Arc<dyn HostServices>,
        ) -> Result<(), DriverError> {
            output.channels(&[ChannelInfo {
                id: 0,
                label: "level".to_owned(),
                quantity: None,
                // A driver that sends no second piece forgets the unit too.
                unit: (!self.0.is_empty()).then(|| "m".to_owned()),
                position_m: None,
            }]);
            output.samples(0, &[1], &[column(&[1.0])])?;
            output.samples(0, &[2], &[column(self.0)])
        }
    }

    struct NoHost;

    impl HostServices for NoHost {
        fn now_micros(&self) -> i64 {
            0
        }

        fn utc_offset_seconds(&self) -> i32 {
            0
        }

        fn sleep_ms(&self, _: u32) -> Result<(), DriverError> {
            Ok(())
        }

        fn progress(&self, _: u64, _: Option<u64>) {}

        fn log(&self, _: &str) {}
    }

    #[test]
    fn pieces_of_a_series_are_joined_and_checked() {
        let host: Arc<dyn HostServices> = Arc::new(NoHost);
        let dataset = decode(&Pieces(&[2.0]), &[], &[], &host);
        let values = dataset.ok().and_then(|dataset| {
            let series = dataset.series.into_iter().next()?;
            series
                .columns
                .into_iter()
                .next()
                .map(|column| column.values)
        });
        assert_eq!(values, Some(vec![1.0, 2.0]));
        assert!(matches!(
            decode(&Pieces(&[2.0, 3.0]), &[], &[], &host),
            Err(DriverError::InvalidData(_))
        ));
        assert!(matches!(
            decode(&Pieces(&[]), &[], &[], &host),
            Err(DriverError::InvalidData(problem)) if problem.contains("no unit")
        ));
    }
}
