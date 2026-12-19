//! Rust mirror of the driver contract (WIT, `platform/wit/driver.wit`).
//!
//! The [`Driver`] trait is the adapter between `engine` and a driver
//! component (`CONTRAT-PILOTES.md` section 8): a component backend calls the
//! WebAssembly component through it.
//!
//! Units and quantities are text, as the contract passes them; OLS resolves
//! the units it knows through `core_units::by_id` and shows the others as
//! they are (decision 2026-12-17).

use std::sync::Arc;

use core_model::DeviceIdentity;
use serde::Deserialize;

use crate::Source;
use crate::transport::DeviceLink;

/// The error variant of the contract (WIT `types.error`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriverError {
    /// The capability or the operation is not supported.
    Unsupported,
    /// The operation was cancelled; later calls answer the same.
    Cancelled,
    /// A device answer did not arrive in time.
    Timeout,
    /// The device disappeared.
    Disconnected,
    /// Data that cannot be read.
    InvalidData(String),
    /// Anything else, with its explanation.
    Other(String),
}

impl std::fmt::Display for DriverError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported => write!(formatter, "not supported"),
            Self::Cancelled => write!(formatter, "cancelled"),
            Self::Timeout => write!(formatter, "timed out"),
            Self::Disconnected => write!(formatter, "device disconnected"),
            Self::InvalidData(problem) => write!(formatter, "invalid data: {problem}"),
            Self::Other(problem) => write!(formatter, "{problem}"),
        }
    }
}

impl std::error::Error for DriverError {}

/// One declared capability of an extension (WIT `driver` interface).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    Identify,
    Status,
    Download,
    LaunchForm,
    CheckLaunch,
    Launch,
    Stop,
    Actions,
    RunAction,
    Decode,
    ExportFormats,
    Render,
    Command,
    /// Reading files at offsets; declared per the minimum-scope decision.
    ReadAt,
}

impl Capability {
    /// The name the manifest uses.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Identify => "identify",
            Self::Status => "status",
            Self::Download => "download",
            Self::LaunchForm => "launch-form",
            Self::CheckLaunch => "check-launch",
            Self::Launch => "launch",
            Self::Stop => "stop",
            Self::Actions => "actions",
            Self::RunAction => "run-action",
            Self::Decode => "decode",
            Self::ExportFormats => "export-formats",
            Self::Render => "render",
            Self::Command => "command",
            Self::ReadAt => "read-at",
        }
    }

    /// A read capability: towards the logger or its exported files. `status`
    /// counts as a read (decision 2026-12-15).
    pub fn is_read(&self) -> bool {
        matches!(
            self,
            Self::Download | Self::Decode | Self::ReadAt | Self::Status
        )
    }
}

/// One live value shown by a `status` answer (WIT `types.reading`).
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub label: String,
    pub value: f64,
    /// Text unit; `None` when the device gives none.
    pub unit: Option<String>,
}

/// The state of a device (WIT `types.device-state`).
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceState {
    pub state: String,
    pub battery_percent: Option<f64>,
    pub memory_used_percent: Option<f64>,
    pub live: Vec<Reading>,
}

/// A piece of raw data (WIT `types.blob`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blob {
    pub name: String,
    pub media_type: String,
    pub bytes: Vec<u8>,
}

/// One raw download of a device (WIT `types.recording`).
#[derive(Debug, Clone, PartialEq)]
pub struct Recording {
    pub device: DeviceIdentity,
    pub parts: Vec<Blob>,
    /// Host time when the download happened, microseconds since the epoch.
    pub host_time_micros: i64,
    /// Device time when it is known, microseconds since the epoch.
    pub device_time_micros: Option<i64>,
}

/// A setting value (WIT `types.value`).
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Boolean(bool),
    Integer(i64),
    Number(f64),
    Text(String),
    /// Microseconds since the epoch.
    Instant(i64),
}

/// The kind of one setting field (WIT `types.field-kind`).
#[derive(Debug, Clone, PartialEq)]
pub enum FieldKind {
    Boolean,
    Integer,
    Number,
    Text,
    Instant,
    Choice(Vec<String>),
}

/// One field of a launch form or an action (WIT `types.field`).
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub id: String,
    pub label: String,
    pub kind: FieldKind,
    pub default_value: Option<Value>,
    pub minimum: Option<f64>,
    pub maximum: Option<f64>,
    pub unit: Option<String>,
    pub help: Option<String>,
}

/// One chosen setting (WIT `types.setting`).
#[derive(Debug, Clone, PartialEq)]
pub struct Setting {
    pub id: String,
    pub value: Value,
}

/// One format a driver writes (WIT `types.export-format`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportFormat {
    pub id: String,
    pub label: String,
    /// Of the file written, without the dot.
    pub file_extension: String,
}

/// One declared action (WIT `types.action`).
#[derive(Debug, Clone, PartialEq)]
pub struct Action {
    pub id: String,
    pub label: String,
    pub writes: bool,
    pub destructive: bool,
    pub fields: Vec<Field>,
}

/// One channel declared by a driver (WIT `dataset.channel`).
#[derive(Debug, Clone, PartialEq)]
pub struct ChannelInfo {
    pub id: u32,
    pub label: String,
    pub quantity: Option<String>,
    pub unit: Option<String>,
    pub position_m: Option<f64>,
}

/// The quality of one value (WIT `dataset.quality`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QualityFlag {
    Ok,
    Missing,
    OutOfRange,
    Suspect,
    Excluded,
}

/// One column of samples (WIT `dataset.column`).
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnData {
    pub channel: u32,
    pub values: Vec<f64>,
    pub quality_flags: Vec<QualityFlag>,
}

/// One event (WIT `dataset.event`).
#[derive(Debug, Clone, PartialEq)]
pub struct EventInfo {
    pub at_micros: i64,
    pub kind: String,
    pub vendor_code: Option<u32>,
    pub detail: Option<String>,
}

/// The kind of an open connection (WIT `transports.connection`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionKind {
    UsbHid,
    SerialPort,
    Bluetooth,
    Folder,
}

/// An open connection to a granted device, provided by the host. Opaque: the
/// backend fills the handle; the driver reaches the device through host
/// services.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Connection {
    pub kind: ConnectionKind,
    pub handle: u32,
}

/// The host services every driver may use (WIT `host` interface) and the way to
/// the devices the user granted (WIT `transports`). Shared with a component
/// backend for the duration of a call, hence `Send + Sync`
pub trait HostServices: Send + Sync {
    /// Microseconds since the Unix epoch, on the computer.
    fn now_micros(&self) -> i64;
    /// Offset of the local time from UTC, in seconds.
    fn utc_offset_seconds(&self) -> i32;
    /// Waits, and answers [`DriverError::Cancelled`] when cancelled.
    fn sleep_ms(&self, duration_ms: u32) -> Result<(), DriverError>;
    /// Reports progress; `total` is `None` when it is unknown.
    fn progress(&self, done: u64, total: Option<u64>);
    /// Writes one line of the command journal.
    fn log(&self, message: &str);
    /// The channels of the samples previewed during a download.
    fn preview_channels(&self, values: &[ChannelInfo]) {
        let _ = values;
    }
    /// Samples shown while they arrive; they are not the data kept.
    fn preview_samples(&self, series: u32, times_micros: &[i64], columns: &[ColumnData]) {
        let _ = (series, times_micros, columns);
    }
    /// Waits for a granted device that comes back, possibly under another identity.
    fn wait_for_device(&self, timeout_ms: u32) -> Result<Connection, DriverError> {
        let _ = timeout_ms;
        Err(DriverError::Unsupported)
    }
    /// The open device behind a connection.
    fn link(&self, connection: &Connection) -> Result<DeviceLink, DriverError> {
        let _ = connection;
        Err(DriverError::Unsupported)
    }
}

/// Collects the data a driver decodes (WIT `dataset.sink`).
pub trait DatasetSink {
    fn device(&mut self, value: &DeviceIdentity);
    fn time_basis(&mut self, offset_seconds: Option<i32>, zone_name: Option<String>);
    fn channels(&mut self, values: &[ChannelInfo]);
    fn samples(
        &mut self,
        series: u32,
        times_micros: &[i64],
        columns: &[ColumnData],
    ) -> Result<(), DriverError>;
    fn events(&mut self, values: &[EventInfo]) -> Result<(), DriverError>;
    fn attachment(&mut self, name: &str, media_type: &str, bytes: &[u8])
    -> Result<(), DriverError>;
    fn title(&mut self, text: &str);
    fn warning(&mut self, message: &str);
}

/// One implemented driver, in practice a loaded component.
///
/// Every capability method defaults to [`DriverError::Unsupported`]; an
/// implementation overrides what its manifest declares, and OLS only calls
/// the capabilities the manifest lists.
pub trait Driver: Send + Sync {
    /// The normalised source link, the identifier of the extension.
    fn id(&self) -> &str;
    fn version(&self) -> &str;
    fn capabilities(&self) -> &[Capability];

    fn identify(
        &self,
        connection: &Connection,
        host: &Arc<dyn HostServices>,
    ) -> Result<DeviceIdentity, DriverError> {
        let _ = (connection, host);
        Err(DriverError::Unsupported)
    }

    fn status(
        &self,
        connection: &Connection,
        host: &Arc<dyn HostServices>,
    ) -> Result<DeviceState, DriverError> {
        let _ = (connection, host);
        Err(DriverError::Unsupported)
    }

    fn download(
        &self,
        connection: &Connection,
        host: &Arc<dyn HostServices>,
    ) -> Result<Vec<Recording>, DriverError> {
        let _ = (connection, host);
        Err(DriverError::Unsupported)
    }

    fn launch_form(
        &self,
        connection: &Connection,
        host: &Arc<dyn HostServices>,
    ) -> Result<Vec<Field>, DriverError> {
        let _ = (connection, host);
        Err(DriverError::Unsupported)
    }

    fn check_launch(
        &self,
        connection: &Connection,
        settings: &[Setting],
        host: &Arc<dyn HostServices>,
    ) -> Result<String, DriverError> {
        let _ = (connection, settings, host);
        Err(DriverError::Unsupported)
    }

    fn launch(
        &self,
        connection: &Connection,
        settings: &[Setting],
        host: &Arc<dyn HostServices>,
    ) -> Result<(), DriverError> {
        let _ = (connection, settings, host);
        Err(DriverError::Unsupported)
    }

    fn stop(
        &self,
        connection: &Connection,
        host: &Arc<dyn HostServices>,
    ) -> Result<(), DriverError> {
        let _ = (connection, host);
        Err(DriverError::Unsupported)
    }

    fn actions(
        &self,
        connection: &Connection,
        host: &Arc<dyn HostServices>,
    ) -> Result<Vec<Action>, DriverError> {
        let _ = (connection, host);
        Err(DriverError::Unsupported)
    }

    fn run_action(
        &self,
        connection: &Connection,
        id: &str,
        settings: &[Setting],
        host: &Arc<dyn HostServices>,
    ) -> Result<(), DriverError> {
        let _ = (connection, id, settings, host);
        Err(DriverError::Unsupported)
    }

    /// Turns files into data, the same function a device download feeds.
    fn decode(
        &self,
        sources: &[Source],
        options: &[Setting],
        output: &mut dyn DatasetSink,
        host: &Arc<dyn HostServices>,
    ) -> Result<(), DriverError> {
        let _ = (sources, options, output, host);
        Err(DriverError::Unsupported)
    }

    /// The formats [`render`](Driver::render) can write from these files.
    fn export_formats(
        &self,
        sources: &[Source],
        host: &Arc<dyn HostServices>,
    ) -> Result<Vec<ExportFormat>, DriverError> {
        let _ = (sources, host);
        Err(DriverError::Unsupported)
    }

    fn render(
        &self,
        format: &str,
        sources: &[Source],
        options: &[Setting],
        host: &Arc<dyn HostServices>,
    ) -> Result<Vec<u8>, DriverError> {
        let _ = (format, sources, options, host);
        Err(DriverError::Unsupported)
    }

    /// The free channel between the screens of an extension and its code.
    fn command(
        &self,
        name: &str,
        connection: Option<&Connection>,
        payload: &str,
        host: &Arc<dyn HostServices>,
    ) -> Result<String, DriverError> {
        let _ = (name, connection, payload, host);
        Err(DriverError::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct ExampleDriver;

    impl Driver for ExampleDriver {
        fn id(&self) -> &str {
            "https://github.com/example/driver"
        }

        fn version(&self) -> &str {
            "1.0.0"
        }

        fn capabilities(&self) -> &[Capability] {
            &[Capability::Identify]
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

        fn sleep_ms(&self, _duration_ms: u32) -> Result<(), DriverError> {
            Err(DriverError::Unsupported)
        }

        fn progress(&self, _done: u64, _total: Option<u64>) {}

        fn log(&self, _message: &str) {}
    }

    #[test]
    fn undeclared_capabilities_answer_unsupported() {
        let driver = ExampleDriver;
        let host: Arc<dyn HostServices> = Arc::new(NoHost);
        let connection = Connection {
            kind: ConnectionKind::UsbHid,
            handle: 1,
        };
        assert_eq!(
            driver.identify(&connection, &host),
            Err(DriverError::Unsupported)
        );
        assert_eq!(
            driver.status(&connection, &host),
            Err(DriverError::Unsupported)
        );
        assert_eq!(
            driver.download(&connection, &host),
            Err(DriverError::Unsupported)
        );
    }

    #[test]
    fn errors_have_a_message() {
        assert_eq!(DriverError::Timeout.to_string(), "timed out");
        assert_eq!(
            DriverError::InvalidData(String::from("x")).to_string(),
            "invalid data: x"
        );
    }

    #[test]
    fn status_counts_as_a_read() {
        assert!(Capability::Status.is_read());
        assert!(Capability::Download.is_read());
        assert!(Capability::Decode.is_read());
        assert!(Capability::ReadAt.is_read());
        assert!(!Capability::Identify.is_read());
        assert!(!Capability::Launch.is_read());
    }
}
