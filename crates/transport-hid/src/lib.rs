//! USB HID transport.
//!
//! Only the devices a manifest declares are listed, and nothing is opened
//! until [`open`] is called for one of them.

use std::ffi::CString;
use std::sync::{Arc, Mutex, MutexGuard};

use core_driver::contract::DriverError;
use core_driver::manifest::Access;
use core_driver::transport::{HidLink, MAX_TIMEOUT_MS};
use hidapi::{HidApi, HidDevice, HidError};

/// Longest report a read returns or asks for, identifier included.
const MAX_REPORT: usize = 4096;

/// A connected device that a manifest declares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub vendor_id: u16,
    pub product_id: u16,
    pub product: Option<String>,
    path: CString,
}

/// The connected devices `access` declares.
pub fn devices(access: &Access) -> Result<Vec<Found>, DriverError> {
    if access.usb_hid.is_empty() {
        return Ok(Vec::new());
    }
    let api = HidApi::new().map_err(failure)?;
    let mut found: Vec<Found> = api
        .device_list()
        .filter(|device| access.allows_hid(device.vendor_id(), device.product_id()))
        .map(|device| Found {
            vendor_id: device.vendor_id(),
            product_id: device.product_id(),
            product: device.product_string().map(str::to_owned),
            path: device.path().to_owned(),
        })
        .collect();
    // One device can be listed once per usage.
    found.dedup_by(|a, b| a.path == b.path);
    Ok(found)
}

pub fn open(found: &Found) -> Result<Arc<dyn HidLink>, DriverError> {
    let api = HidApi::new().map_err(failure)?;
    let device = api.open_path(&found.path).map_err(failure)?;
    Ok(Arc::new(Open {
        ids: (found.vendor_id, found.product_id),
        device: Mutex::new(device),
    }))
}

struct Open {
    ids: (u16, u16),
    device: Mutex<HidDevice>,
}

impl Open {
    fn device(&self) -> Result<MutexGuard<'_, HidDevice>, DriverError> {
        self.device
            .lock()
            .map_err(|_| DriverError::Other("the device is no longer usable".to_owned()))
    }
}

impl HidLink for Open {
    fn ids(&self) -> (u16, u16) {
        self.ids
    }

    fn write_report(&self, data: &[u8]) -> Result<(), DriverError> {
        self.device()?.write(data).map_err(failure)?;
        Ok(())
    }

    fn read_report(&self, timeout_ms: u32) -> Result<Vec<u8>, DriverError> {
        let timeout = i32::try_from(timeout_ms.min(MAX_TIMEOUT_MS)).unwrap_or(i32::MAX);
        let mut report = vec![0; MAX_REPORT];
        let length = self
            .device()?
            .read_timeout(&mut report, timeout)
            .map_err(failure)?;
        if length == 0 {
            return Err(DriverError::Timeout);
        }
        report.truncate(length);
        Ok(report)
    }

    fn send_feature(&self, data: &[u8]) -> Result<(), DriverError> {
        self.device()?.send_feature_report(data).map_err(failure)
    }

    fn get_feature(&self, report_id: u8, length: u32) -> Result<Vec<u8>, DriverError> {
        let mut report = feature_buffer(report_id, length)?;
        let length = self
            .device()?
            .get_feature_report(&mut report)
            .map_err(failure)?;
        report.truncate(length);
        Ok(report)
    }
}

fn feature_buffer(report_id: u8, length: u32) -> Result<Vec<u8>, DriverError> {
    let length = usize::try_from(length).unwrap_or(usize::MAX);
    if length > MAX_REPORT {
        return Err(DriverError::Other("the report is too long".to_owned()));
    }
    let mut report = vec![0; length];
    let Some(first) = report.first_mut() else {
        return Err(DriverError::Other("the report has no room".to_owned()));
    };
    *first = report_id;
    Ok(report)
}

/// The library does not tell a removed device from another failure.
fn failure(error: HidError) -> DriverError {
    DriverError::Other(error.to_string())
}

#[cfg(test)]
mod tests {
    use core_driver::manifest::HidAccess;

    use super::*;

    #[test]
    fn a_manifest_without_hid_lists_nothing() {
        assert_eq!(devices(&Access::default()), Ok(Vec::new()));
    }

    /// Lists the devices of the computer, without opening any.
    #[test]
    fn an_absent_device_is_not_found() {
        let access = Access {
            usb_hid: vec![HidAccess {
                vendor_id: 0,
                product_ids: vec![0],
            }],
            ..Access::default()
        };
        assert_eq!(devices(&access), Ok(Vec::new()));
    }

    #[test]
    fn a_feature_buffer_starts_with_the_report_identifier() {
        assert_eq!(feature_buffer(2, 3), Ok(vec![2, 0, 0]));
        assert!(feature_buffer(0, 0).is_err());
        assert!(feature_buffer(0, 5000).is_err());
    }
}
