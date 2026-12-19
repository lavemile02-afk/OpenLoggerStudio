//! The neutral export formats. Formats of a given logger belong to its extension.
//!
//! The neutral profile loses nothing: values are written with the shortest text that reads
//! back to the same number, and times carry their offset.

#![deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use core_model::{Dataset, Instant, Quality, Series};
use serde_json::json;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportError {
    /// A date that cannot be written (outside the years 1 to 9999).
    TimeOutOfRange,
    UnknownSeries(usize),
    /// The profile cannot express something present in the data.
    Unsupported(String),
}

impl std::fmt::Display for ExportError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TimeOutOfRange => write!(formatter, "date out of range"),
            Self::UnknownSeries(index) => write!(formatter, "there is no series {index}"),
            Self::Unsupported(what) => write!(formatter, "cannot export: {what}"),
        }
    }
}

impl std::error::Error for ExportError {}

/// The neutral file formats.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    CsvComma,
    /// Semicolons and decimal commas, as spreadsheets set to French expect.
    CsvSemicolon,
    Tsv,
    Json,
}

impl Format {
    pub const ALL: [Self; 4] = [Self::CsvComma, Self::CsvSemicolon, Self::Tsv, Self::Json];

    pub fn id(self) -> &'static str {
        match self {
            Self::CsvComma => "csv",
            Self::CsvSemicolon => "csv-semicolon",
            Self::Tsv => "tsv",
            Self::Json => "json",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::CsvComma => "CSV (comma)",
            Self::CsvSemicolon => "CSV (semicolon, decimal comma)",
            Self::Tsv => "Tab-separated text",
            Self::Json => "JSON",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::CsvComma | Self::CsvSemicolon => "csv",
            Self::Tsv => "tsv",
            Self::Json => "json",
        }
    }

    fn separator(self) -> char {
        match self {
            Self::CsvSemicolon => ';',
            Self::Tsv => '\t',
            Self::CsvComma | Self::Json => ',',
        }
    }

    /// A text field, quoted when its content requires it.
    fn text(self, text: &str) -> String {
        if text.contains([self.separator(), '"', '\r', '\n']) {
            format!("\"{}\"", text.replace('"', "\"\""))
        } else {
            text.to_owned()
        }
    }

    fn number(self, value: f64) -> String {
        let text = value.to_string();
        match self {
            Self::CsvSemicolon => text.replace('.', ","),
            _ => text,
        }
    }

    fn line(self, output: &mut String, fields: impl IntoIterator<Item = String>) {
        for (index, text) in fields.into_iter().enumerate() {
            if index > 0 {
                output.push(self.separator());
            }
            output.push_str(&text);
        }
        output.push_str("\r\n");
    }
}

/// The whole dataset as one JSON document. A missing value is `null`.
pub fn json(dataset: &Dataset) -> Result<String, ExportError> {
    let offset = dataset.time_basis.offset_seconds;
    let time = |instant| iso_time(instant, offset);
    let channels: Vec<_> = dataset
        .channels
        .iter()
        .map(|channel| {
            json!({
                "id": channel.id.0,
                "label": channel.label,
                "unit": channel.unit.as_deref().map(core_units::display),
            })
        })
        .collect();
    let mut series = Vec::new();
    for one in &dataset.series {
        let times = one
            .times
            .iter()
            .map(|&instant| time(instant))
            .collect::<Result<Vec<_>, _>>()?;
        let columns: Vec<_> = one
            .columns
            .iter()
            .map(|column| {
                let values: Vec<_> = column
                    .values
                    .iter()
                    .zip(&column.flags)
                    .map(|(value, flag)| (*flag != Quality::Missing).then_some(*value))
                    .collect();
                json!({ "channel": column.channel.0, "values": values })
            })
            .collect();
        series.push(json!({ "times": times, "columns": columns }));
    }
    let mut events = Vec::new();
    for event in &dataset.events {
        events.push(json!({
            "time": time(event.at)?,
            "event": format!("{:?}", event.kind),
            "vendor_code": event.vendor_code,
            "detail": event.detail,
        }));
    }
    Ok(json!({
        "device": { "model": dataset.device.model, "serial": dataset.device.serial },
        "channels": channels,
        "series": series,
        "events": events,
    })
    .to_string())
}

/// ISO 8601 with the offset of the source, or `Z` when the source gave none.
pub fn iso_time(instant: Instant, offset_seconds: Option<i32>) -> Result<String, ExportError> {
    let offset = offset_seconds.unwrap_or(0);
    let civil = instant
        .to_civil(offset)
        .ok_or(ExportError::TimeOutOfRange)?;
    let mut text = format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        civil.year, civil.month, civil.day, civil.hour, civil.minute, civil.second
    );
    let micros = instant.subsecond_micros();
    if micros != 0 {
        text.push_str(&format!(".{micros:06}"));
    }
    match offset_seconds {
        None => text.push('Z'),
        Some(offset) => {
            let sign = if offset < 0 { '-' } else { '+' };
            let seconds = offset.unsigned_abs();
            let hours = seconds / 3600;
            let minutes = seconds / 60 % 60;
            text.push_str(&format!("{sign}{hours:02}:{minutes:02}"));
        }
    }
    Ok(text)
}

/// One series as a table: the time, then one column per channel.
pub fn series_table(
    dataset: &Dataset,
    index: usize,
    format: Format,
) -> Result<String, ExportError> {
    let series: &Series = dataset
        .series
        .get(index)
        .ok_or(ExportError::UnknownSeries(index))?;
    let offset = dataset.time_basis.offset_seconds;
    let mut output = String::new();
    let headings = series.columns.iter().map(|column| {
        let name = match dataset.channel(column.channel) {
            Some(channel) => match channel.unit.as_deref() {
                Some(unit) => format!("{} [{}]", channel.label, core_units::display(unit)),
                None => channel.label.clone(),
            },
            None => format!("channel {}", column.channel.0),
        };
        format.text(&name)
    });
    format.line(
        &mut output,
        std::iter::once("time".to_owned()).chain(headings),
    );
    for (row, time) in series.times.iter().enumerate() {
        let values = series.columns.iter().map(|column| {
            match (column.values.get(row), column.flags.get(row)) {
                (Some(value), Some(flag)) if *flag != Quality::Missing => format.number(*value),
                _ => String::new(),
            }
        });
        let time = iso_time(*time, offset)?;
        format.line(&mut output, std::iter::once(time).chain(values));
    }
    Ok(output)
}

/// The events as a table.
pub fn events_table(dataset: &Dataset, format: Format) -> Result<String, ExportError> {
    let offset = dataset.time_basis.offset_seconds;
    let mut output = String::new();
    format.line(
        &mut output,
        ["time", "event", "vendor_code", "detail"].map(str::to_owned),
    );
    for event in &dataset.events {
        format.line(
            &mut output,
            [
                iso_time(event.at, offset)?,
                format!("{:?}", event.kind),
                event
                    .vendor_code
                    .map(|code| code.to_string())
                    .unwrap_or_default(),
                format.text(event.detail.as_deref().unwrap_or_default()),
            ],
        );
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use core_model::{Channel, ChannelId, Column, Event, EventKind, Origin, Series, TimeBasis};

    use super::*;

    #[test]
    fn each_format_quotes_and_writes_numbers_its_way() {
        assert_eq!(Format::CsvComma.text("a"), "a");
        assert_eq!(Format::CsvComma.text("a,b"), "\"a,b\"");
        assert_eq!(Format::CsvSemicolon.text("a,b"), "a,b");
        assert_eq!(Format::CsvComma.text("say \"x\""), "\"say \"\"x\"\"\"");
        assert_eq!(Format::CsvSemicolon.number(-1.5), "-1,5");
        assert_eq!(Format::Tsv.number(-1.5), "-1.5");
    }
    #[test]
    fn times_keep_offset_and_fraction() {
        let instant = Instant::from_unix_micros(1_500_000);
        assert_eq!(
            iso_time(instant, None).unwrap(),
            "1970-01-01T00:00:01.500000Z"
        );
        assert_eq!(
            iso_time(instant, Some(-14_400)).unwrap(),
            "1969-12-31T20:00:01.500000-04:00"
        );
        assert_eq!(
            iso_time(Instant::from_unix_micros(i64::MAX), None),
            Err(ExportError::TimeOutOfRange)
        );
    }

    #[test]
    fn a_series_and_its_events() {
        let dataset = Dataset {
            time_basis: TimeBasis {
                offset_seconds: Some(0),
                ..TimeBasis::default()
            },
            channels: vec![Channel {
                id: ChannelId(1),
                label: "Temp, air".to_owned(),
                quantity: Some("temperature".to_owned()),
                unit: Some(core_units::CELSIUS.id.to_owned()),
                position_m: None,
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
                    values: vec![0.1 + 0.2, 0.0],
                    flags: vec![Quality::Ok, Quality::Missing],
                }],
            }],
            events: vec![Event {
                at: Instant::from_unix_micros(0),
                kind: EventKind::Start,
                vendor_code: Some(2),
                detail: None,
            }],
            ..Dataset::default()
        };
        assert_eq!(
            series_table(&dataset, 0, Format::CsvComma).unwrap(),
            "time,\"Temp, air [°C]\"\r\n\
             1970-01-01T00:00:00+00:00,0.30000000000000004\r\n\
             1970-01-01T00:01:00+00:00,\r\n"
        );
        assert_eq!(
            events_table(&dataset, Format::CsvComma).unwrap(),
            "time,event,vendor_code,detail\r\n1970-01-01T00:00:00+00:00,Start,2,\r\n"
        );
        assert_eq!(
            series_table(&dataset, 1, Format::Tsv),
            Err(ExportError::UnknownSeries(1))
        );
        let text = json(&dataset).unwrap();
        assert!(text.contains("[0.30000000000000004,null]"), "{text}");
    }
}
