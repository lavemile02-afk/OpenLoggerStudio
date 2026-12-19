//! HID devices reached over plain USB, for systems that do not present them as HID.
//!
//! The requests are those of the USB HID class: SET_REPORT and GET_REPORT on the control
//! endpoint, input reports on the interrupt endpoint. Behind [`HidLink`], an extension
//! sees no difference with the system's own HID access.
//!
//! Offered on macOS only, for devices the HID layer of the system does not list. One input
//! report is one packet: longer input reports are not supported.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use core_driver::contract::DriverError;
use core_driver::manifest::Access;
use core_driver::transport::{HidLink, MAX_TIMEOUT_MS};
use nusb::descriptors::TransferType;
use nusb::transfer::{ControlIn, ControlOut, ControlType, Direction, In, Interrupt, Recipient};
use nusb::{DeviceInfo, Endpoint, Interface, MaybeFuture};

/// Interface class of HID devices.
const HID_CLASS: u8 = 3;
const GET_REPORT: u8 = 0x01;
const SET_REPORT: u8 = 0x09;
/// Report types, the high byte of the value of a report request.
const OUTPUT: u16 = 2;
const FEATURE: u16 = 3;
/// Longest report sent or asked for, identifier included.
const MAX_REPORT: usize = 4096;
/// Time given to a control request.
const CONTROL_TIMEOUT: Duration = Duration::from_millis(2000);

/// Systems on which these devices are listed.
const OFFERED: bool = cfg!(target_os = "macos");

/// A connected device that a manifest declares.
#[derive(Debug, Clone)]
pub struct Found {
    pub vendor_id: u16,
    pub product_id: u16,
    pub product: Option<String>,
    info: DeviceInfo,
    interface: u8,
}

impl Found {
    /// Tells connected devices apart.
    pub fn id(&self) -> String {
        format!("{:?}:{}", self.info.id(), self.interface)
    }
}

/// The connected HID devices `access` declares. Nothing on other systems than macOS.
pub fn devices(access: &Access) -> Result<Vec<Found>, DriverError> {
    if !OFFERED || access.usb_hid.is_empty() {
        return Ok(Vec::new());
    }
    let list = nusb::list_devices().wait().map_err(failure)?;
    Ok(list
        .filter(|info| access.allows_hid(info.vendor_id(), info.product_id()))
        .filter_map(|info| {
            let interface = info
                .interfaces()
                .find(|interface| interface.class() == HID_CLASS)?
                .interface_number();
            Some(Found {
                vendor_id: info.vendor_id(),
                product_id: info.product_id(),
                product: info.product_string().map(str::to_owned),
                info,
                interface,
            })
        })
        .collect())
}

pub fn open(found: &Found) -> Result<Arc<dyn HidLink>, DriverError> {
    let device = found.info.open().wait().map_err(failure)?;
    let interface = device
        .claim_interface(found.interface)
        .wait()
        .map_err(failure)?;
    let address = interface
        .descriptor()
        .and_then(|descriptor| {
            descriptor.endpoints().find(|endpoint| {
                endpoint.direction() == Direction::In
                    && endpoint.transfer_type() == TransferType::Interrupt
            })
        })
        .map(|endpoint| endpoint.address())
        .ok_or_else(|| DriverError::Other("the device sends no reports".to_owned()))?;
    let input = interface
        .endpoint::<Interrupt, In>(address)
        .map_err(failure)?;
    Ok(Arc::new(Open {
        ids: (found.vendor_id, found.product_id),
        interface,
        input: Mutex::new(input),
    }))
}

struct Open {
    ids: (u16, u16),
    interface: Interface,
    input: Mutex<Endpoint<Interrupt, In>>,
}

/// The value of a report request and the bytes it carries. A report without number (0) is
/// sent without its identifier.
fn report(kind: u16, data: &[u8]) -> Result<(u16, &[u8]), DriverError> {
    let too_long = || DriverError::Other("the report is empty or too long".to_owned());
    if data.len() > MAX_REPORT {
        return Err(too_long());
    }
    let (&id, rest) = data.split_first().ok_or_else(too_long)?;
    let value = (kind << 8) | u16::from(id);
    Ok((value, if id == 0 { rest } else { data }))
}

impl Open {
    fn input(&self) -> Result<MutexGuard<'_, Endpoint<Interrupt, In>>, DriverError> {
        self.input
            .lock()
            .map_err(|_| DriverError::Other("the device is no longer usable".to_owned()))
    }

    fn set_report(&self, kind: u16, data: &[u8]) -> Result<(), DriverError> {
        let (value, data) = report(kind, data)?;
        self.interface
            .control_out(
                ControlOut {
                    control_type: ControlType::Class,
                    recipient: Recipient::Interface,
                    request: SET_REPORT,
                    value,
                    index: u16::from(self.interface.interface_number()),
                    data,
                },
                CONTROL_TIMEOUT,
            )
            .wait()
            .map_err(failure)
    }
}

impl HidLink for Open {
    fn ids(&self) -> (u16, u16) {
        self.ids
    }

    fn write_report(&self, data: &[u8]) -> Result<(), DriverError> {
        self.set_report(OUTPUT, data)
    }

    fn read_report(&self, timeout_ms: u32) -> Result<Vec<u8>, DriverError> {
        let timeout = Duration::from_millis(u64::from(timeout_ms.min(MAX_TIMEOUT_MS)));
        let mut input = self.input()?;
        // A request left by an earlier timeout is still waiting: its report comes first.
        if input.pending() == 0 {
            let buffer = input.allocate(input.max_packet_size());
            input.submit(buffer);
        }
        let done = input
            .wait_next_complete(timeout)
            .ok_or(DriverError::Timeout)?;
        let length = done.actual_len;
        let buffer = done.into_result().map_err(failure)?;
        Ok(buffer.get(..length).unwrap_or(&buffer).to_vec())
    }

    fn send_feature(&self, data: &[u8]) -> Result<(), DriverError> {
        self.set_report(FEATURE, data)
    }

    fn get_feature(&self, report_id: u8, length: u32) -> Result<Vec<u8>, DriverError> {
        let length = usize::try_from(length).unwrap_or(usize::MAX);
        // The identifier counts in `length`, but is not sent back for report 0.
        let wanted = if report_id == 0 {
            length.checked_sub(1)
        } else {
            Some(length)
        };
        let wanted = wanted
            .filter(|_| length <= MAX_REPORT)
            .and_then(|wanted| u16::try_from(wanted).ok())
            .ok_or_else(|| DriverError::Other("the report is empty or too long".to_owned()))?;
        let answer = self
            .interface
            .control_in(
                ControlIn {
                    control_type: ControlType::Class,
                    recipient: Recipient::Interface,
                    request: GET_REPORT,
                    value: (FEATURE << 8) | u16::from(report_id),
                    index: u16::from(self.interface.interface_number()),
                    length: wanted,
                },
                CONTROL_TIMEOUT,
            )
            .wait()
            .map_err(failure)?;
        Ok(if report_id == 0 {
            std::iter::once(0).chain(answer).collect()
        } else {
            answer
        })
    }
}

fn failure(error: impl std::fmt::Display) -> DriverError {
    DriverError::Other(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_without_number_is_sent_without_its_identifier() {
        assert_eq!(report(FEATURE, &[0, 9, 2]), Ok((0x0300, &[9_u8, 2][..])));
        assert_eq!(report(OUTPUT, &[5, 1]), Ok((0x0205, &[5_u8, 1][..])));
        assert!(report(FEATURE, &[]).is_err());
        assert!(report(FEATURE, &[0; MAX_REPORT + 1]).is_err());
    }

    #[test]
    fn a_manifest_without_hid_lists_nothing() {
        assert!(devices(&Access::default()).is_ok_and(|list| list.is_empty()));
    }
}
