//! The open devices a host lends to a driver (WIT `transports` interface).
//!
//! The host does the input-output, the driver does the protocol. A transport
//! adapter implements these traits; a component backend forwards the driver's
//! calls to them. After a cancellation every call answers
//! [`DriverError::Cancelled`].
//!
//! HID bytes follow the usual convention of the HID libraries: what is sent
//! starts with the report identifier (0 for a device without numbered
//! reports); a feature report read back starts with it too; an input report
//! starts with it only when the device numbers its reports.
//!
//! Bluetooth and folder links come with their transports.

use std::sync::Arc;

use crate::contract::DriverError;

/// Longest wait of one read; a driver that asks for more waits this long.
pub const MAX_TIMEOUT_MS: u32 = 60_000;

/// An open serial port.
pub trait SerialLink: Send + Sync {
    /// `parity`: 0 none, 1 odd, 2 even. `stop_bits`: 1 or 2.
    fn configure(
        &self,
        baud: u32,
        data_bits: u8,
        parity: u8,
        stop_bits: u8,
    ) -> Result<(), DriverError>;
    fn set_lines(&self, dtr: bool, rts: bool) -> Result<(), DriverError>;
    fn send_break(&self, duration_ms: u32) -> Result<(), DriverError>;
    fn write(&self, data: &[u8]) -> Result<(), DriverError>;
    /// At most `max` bytes; empty when nothing arrived before the timeout.
    fn read(&self, max: u32, timeout_ms: u32) -> Result<Vec<u8>, DriverError>;
}

/// An open USB HID device.
pub trait HidLink: Send + Sync {
    /// Vendor and product identifiers, checked against the manifest.
    fn ids(&self) -> (u16, u16);
    fn write_report(&self, data: &[u8]) -> Result<(), DriverError>;
    /// [`DriverError::Timeout`] when no report arrived in time.
    fn read_report(&self, timeout_ms: u32) -> Result<Vec<u8>, DriverError>;
    fn send_feature(&self, data: &[u8]) -> Result<(), DriverError>;
    /// `length` counts the report identifier.
    fn get_feature(&self, report_id: u8, length: u32) -> Result<Vec<u8>, DriverError>;
}

/// The device behind a [`Connection`](crate::contract::Connection).
#[derive(Clone)]
pub enum DeviceLink {
    Serial(Arc<dyn SerialLink>),
    Hid(Arc<dyn HidLink>),
}

/// What a driver asked of a device. Waiting times are not part of it: a
/// replay does not wait.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    Configure {
        baud: u32,
        data_bits: u8,
        parity: u8,
        stop_bits: u8,
    },
    SetLines {
        dtr: bool,
        rts: bool,
    },
    SendBreak,
    Write(Vec<u8>),
    Read {
        max: u32,
    },
    WriteReport(Vec<u8>),
    ReadReport,
    SendFeature(Vec<u8>),
    GetFeature {
        report_id: u8,
        length: u32,
    },
}

/// One line of the journal of a device (`CONTRAT-PILOTES.md` section 2). The
/// answer of a call that only sends is empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exchange {
    pub call: Call,
    pub answer: Result<Vec<u8>, DriverError>,
}
