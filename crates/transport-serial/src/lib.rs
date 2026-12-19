//! Serial transport. The user chooses the port.

use std::io::{ErrorKind, Read, Write};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use core_driver::contract::DriverError;
use core_driver::transport::{MAX_TIMEOUT_MS, SerialLink};
use serialport::{DataBits, Parity, SerialPort, StopBits};

/// Most bytes one read returns.
const MAX_READ: usize = 64 * 1024;
const MAX_BREAK_MS: u32 = 5_000;

/// The names of the serial ports of the computer.
pub fn ports() -> Result<Vec<String>, DriverError> {
    Ok(serialport::available_ports()
        .map_err(failure)?
        .into_iter()
        .map(|port| port.port_name)
        .collect())
}

/// Opens a port; the manifest gives a usual speed, the driver may set another.
pub fn open(name: &str, baud: u32) -> Result<Arc<dyn SerialLink>, DriverError> {
    let port = serialport::new(name, baud).open().map_err(failure)?;
    Ok(Arc::new(Open(Mutex::new(port))))
}

struct Open(Mutex<Box<dyn SerialPort>>);

impl Open {
    fn port(&self) -> Result<MutexGuard<'_, Box<dyn SerialPort>>, DriverError> {
        self.0
            .lock()
            .map_err(|_| DriverError::Other("the port is no longer usable".to_owned()))
    }
}

impl SerialLink for Open {
    fn configure(
        &self,
        baud: u32,
        data_bits: u8,
        parity: u8,
        stop_bits: u8,
    ) -> Result<(), DriverError> {
        let (data_bits, parity, stop_bits) = settings(data_bits, parity, stop_bits)?;
        let mut port = self.port()?;
        port.set_baud_rate(baud).map_err(failure)?;
        port.set_data_bits(data_bits).map_err(failure)?;
        port.set_parity(parity).map_err(failure)?;
        port.set_stop_bits(stop_bits).map_err(failure)
    }

    fn set_lines(&self, dtr: bool, rts: bool) -> Result<(), DriverError> {
        let mut port = self.port()?;
        port.write_data_terminal_ready(dtr).map_err(failure)?;
        port.write_request_to_send(rts).map_err(failure)
    }

    fn send_break(&self, duration_ms: u32) -> Result<(), DriverError> {
        let port = self.port()?;
        port.set_break().map_err(failure)?;
        thread::sleep(Duration::from_millis(u64::from(
            duration_ms.min(MAX_BREAK_MS),
        )));
        port.clear_break().map_err(failure)
    }

    fn write(&self, data: &[u8]) -> Result<(), DriverError> {
        let mut port = self.port()?;
        port.write_all(data).map_err(stream_failure)?;
        port.flush().map_err(stream_failure)
    }

    fn read(&self, max: u32, timeout_ms: u32) -> Result<Vec<u8>, DriverError> {
        let timeout = Duration::from_millis(u64::from(timeout_ms.min(MAX_TIMEOUT_MS)));
        let mut data = vec![0; usize::try_from(max).unwrap_or(MAX_READ).min(MAX_READ)];
        let mut port = self.port()?;
        port.set_timeout(timeout).map_err(failure)?;
        match port.read(&mut data) {
            Ok(length) => {
                data.truncate(length);
                Ok(data)
            }
            Err(error) if error.kind() == ErrorKind::TimedOut => Ok(Vec::new()),
            Err(error) => Err(stream_failure(error)),
        }
    }
}

fn settings(
    data_bits: u8,
    parity: u8,
    stop_bits: u8,
) -> Result<(DataBits, Parity, StopBits), DriverError> {
    let wrong = |what: &str| DriverError::Other(format!("wrong {what}"));
    Ok((
        match data_bits {
            5 => DataBits::Five,
            6 => DataBits::Six,
            7 => DataBits::Seven,
            8 => DataBits::Eight,
            _ => return Err(wrong("number of data bits")),
        },
        match parity {
            0 => Parity::None,
            1 => Parity::Odd,
            2 => Parity::Even,
            _ => return Err(wrong("parity")),
        },
        match stop_bits {
            1 => StopBits::One,
            2 => StopBits::Two,
            _ => return Err(wrong("number of stop bits")),
        },
    ))
}

fn failure(error: serialport::Error) -> DriverError {
    match error.kind() {
        serialport::ErrorKind::NoDevice => DriverError::Disconnected,
        _ => DriverError::Other(error.to_string()),
    }
}

fn stream_failure(error: std::io::Error) -> DriverError {
    match error.kind() {
        ErrorKind::TimedOut => DriverError::Timeout,
        ErrorKind::BrokenPipe | ErrorKind::NotConnected => DriverError::Disconnected,
        _ => DriverError::Other(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lists the ports of the computer, without opening any.
    #[test]
    fn the_ports_can_be_listed() {
        assert!(ports().is_ok());
    }

    #[test]
    fn the_contract_numbers_name_the_settings() {
        assert_eq!(
            settings(8, 2, 1),
            Ok((DataBits::Eight, Parity::Even, StopBits::One))
        );
        assert!(settings(9, 0, 1).is_err());
        assert!(settings(8, 3, 1).is_err());
        assert!(settings(8, 0, 0).is_err());
    }
}
