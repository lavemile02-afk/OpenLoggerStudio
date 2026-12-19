//! What goes between the interface and the commands. The TypeScript declarations of the
//! interface are generated from these types; a test keeps them up to date.

use engine::{Document, ExportSettings, Format, Setting, Value};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum DateOrderChoice {
    Mdy,
    Dmy,
    Ymd,
}

/// What the user can say about a text file.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ImportRequest {
    pub utc_offset_minutes: Option<i32>,
    pub date_order: DateOrderChoice,
    /// One character, or `None` to find it in the file.
    pub delimiter: Option<String>,
}

impl ImportRequest {
    /// The text file options of the contract.
    pub fn options(&self) -> Vec<Setting> {
        let order = match self.date_order {
            DateOrderChoice::Mdy => "mdy",
            DateOrderChoice::Dmy => "dmy",
            DateOrderChoice::Ymd => "ymd",
        };
        let offset = self
            .utc_offset_minutes
            .map(|minutes| Value::Integer(i64::from(minutes.saturating_mul(60))));
        let delimiter = self
            .delimiter
            .clone()
            .filter(|it| !it.is_empty())
            .map(Value::Text);
        [
            ("date-order", Some(Value::Text(order.to_owned()))),
            ("utc-offset", offset),
            ("delimiter", delimiter),
        ]
        .into_iter()
        .filter_map(|(id, value)| {
            Some(Setting {
                id: id.to_owned(),
                value: value?,
            })
        })
        .collect()
    }
}

/// Starts the id of a format of an extension: `x|<extension>|<format>`.
const OWN: &str = "x|";

/// One choice of the export button.
#[derive(Debug, Clone, Serialize, TS)]
pub struct FormatInfo {
    pub id: String,
    pub label: String,
}

/// The formats a document can be written in: those of the extension that read
/// it, then the neutral ones.
pub fn formats(document: &Document) -> Vec<FormatInfo> {
    let driver = document.origin.as_ref().map_or("", |it| it.driver_id());
    let own = document.formats().iter().map(|format| FormatInfo {
        id: format!("{OWN}{driver}|{}", format.id),
        label: format.label.clone(),
    });
    let neutral = Format::ALL.into_iter().map(|format| FormatInfo {
        id: format.id().to_owned(),
        label: format.label().to_owned(),
    });
    own.chain(neutral).collect()
}

#[derive(Debug, Clone, Deserialize, TS)]
pub struct ExportRequest {
    /// The id of a [`FormatInfo`].
    pub format: String,
}

impl ExportRequest {
    pub fn settings(&self) -> ExportSettings {
        if let Some((driver, format)) = self
            .format
            .strip_prefix(OWN)
            .and_then(|rest| rest.split_once('|'))
        {
            return ExportSettings::Driver {
                driver: driver.to_owned(),
                format: format.to_owned(),
            };
        }
        let format = Format::ALL
            .into_iter()
            .find(|format| format.id() == self.format)
            .unwrap_or_default();
        ExportSettings::Neutral(format)
    }
}
#[derive(Debug, Clone, Serialize, TS)]
pub struct ChannelInfo {
    pub label: String,
    /// Empty when unknown.
    pub unit: String,
    /// Over the whole series; `None` while the data arrives.
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub mean: Option<f64>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DocumentInfo {
    pub name: String,
    pub title: Option<String>,
    pub model: Option<String>,
    pub serial: Option<String>,
    pub samples: u32,
    pub events: u32,
    /// ISO 8601 with the time zone of the file.
    pub first: Option<String>,
    pub last: Option<String>,
    /// Limits of the time axis: Unix seconds shifted to the time zone of the file.
    pub start: f64,
    pub end: f64,
    pub channels: Vec<ChannelInfo>,
    pub warning: Option<String>,
    /// What the export button offers for this document.
    pub formats: Vec<FormatInfo>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub message: String,
    /// The file may be readable with other import options.
    pub needs_import_options: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct Startup {
    /// The file given on the command line.
    pub document: Option<DocumentInfo>,
    pub failure: Option<Failure>,
    /// The interface measures itself and reports.
    pub bench: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct BatchProgress {
    pub done: u32,
    pub total: u32,
    /// File name of the input just processed.
    pub name: String,
    pub error: Option<String>,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct BatchSummary {
    pub total: u32,
    pub exported: u32,
    pub failed: u32,
}

/// What an extension declares. OLS cannot check it against its code.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionInfo {
    /// The normalised source link; empty when the installed copy is unreadable.
    pub id: String,
    pub name: String,
    pub version: String,
    pub license: String,
    pub capabilities: Vec<String>,
    pub devices: Vec<String>,
    /// The file extensions it reads.
    pub files: Vec<String>,
    pub writes_to_device: bool,
    /// Why it cannot be used.
    pub problem: Option<String>,
}

/// A screen an installed extension offers.
#[derive(Debug, Clone, Serialize, TS)]
pub struct ScreenInfo {
    pub extension: String,
    pub id: String,
    pub title: String,
}

/// A value a screen chose for an export.
#[derive(Debug, Clone, Deserialize, TS)]
#[serde(untagged)]
pub enum ScreenValue {
    Boolean(bool),
    Number(f64),
    Text(String),
}

impl ScreenValue {
    pub fn value(self) -> Value {
        match self {
            Self::Boolean(value) => Value::Boolean(value),
            Self::Number(value) => Value::Number(value),
            Self::Text(value) => Value::Text(value),
        }
    }
}

/// A device an extension may read.
#[derive(Debug, Clone, Serialize, TS)]
pub struct DeviceInfo {
    /// Given back to start the download.
    pub id: String,
    pub label: String,
}

/// What a download sends while it runs.
#[derive(Debug, Clone, Serialize, TS)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum DownloadEvent {
    Progress {
        done: u32,
        /// `None` when the logger does not say.
        total: Option<u32>,
    },
    /// The channels of the samples that follow, when the extension previews them.
    Channels { channels: Vec<ChannelInfo> },
    /// Unix seconds, and one list per channel.
    Samples {
        times: Vec<f64>,
        values: Vec<Vec<Option<f64>>>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum LoggerState {
    Connected,
    Absent,
    /// The extension cannot tell.
    Unknown,
}

#[derive(Debug, Clone, Serialize, TS)]
pub struct DeviceStatus {
    /// The adapter, or the port, is there.
    pub adapter: bool,
    pub logger: LoggerState,
    /// Model and serial number of the logger.
    pub label: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `OLS_WRITE_BINDINGS=1 cargo test -p openloggerstudio` rewrites the file.
    #[test]
    fn the_interface_declarations_are_up_to_date() {
        let config = ts_rs::Config::new();
        let declarations = [
            DateOrderChoice::decl(&config),
            ImportRequest::decl(&config),
            FormatInfo::decl(&config),
            ExportRequest::decl(&config),
            ChannelInfo::decl(&config),
            DocumentInfo::decl(&config),
            Failure::decl(&config),
            Startup::decl(&config),
            BatchProgress::decl(&config),
            BatchSummary::decl(&config),
            ExtensionInfo::decl(&config),
            DeviceInfo::decl(&config),
            DownloadEvent::decl(&config),
            LoggerState::decl(&config),
            DeviceStatus::decl(&config),
            ScreenInfo::decl(&config),
            ScreenValue::decl(&config),
        ];
        let mut expected =
            "// Generated from crates/app/src/api.rs; do not edit by hand.\n".to_owned();
        for declaration in declarations {
            expected.push_str(&format!("\nexport {declaration}\n"));
        }
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../ui/svelte/bindings.ts");
        if std::env::var_os("OLS_WRITE_BINDINGS").is_some() {
            std::fs::write(path, &expected).unwrap();
        }
        let found = std::fs::read_to_string(path).unwrap_or_default();
        assert_eq!(found.replace("\r\n", "\n"), expected);
    }
}
