//! A simulated logger, to see an extension work without hardware. It speaks
//! the line protocol of the example drivers, on a simulated serial port, and
//! answers slowly enough for the progress to show.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use core_driver::contract::DriverError;
use core_driver::transport::SerialLink;

const SAMPLES: u32 = 6_000;
/// 2026-09-01 00:00 UTC, then one sample every hour.
const FIRST_MICROS: i64 = 1_788_220_800_000_000;
const STEP_MICROS: i64 = 3_600_000_000;
/// Wait of each read, like a slow line.
const READ_DELAY: Duration = Duration::from_millis(15);

/// A new simulated logger, with its recording full.
pub fn example_logger() -> Arc<dyn SerialLink> {
    Arc::new(Logger {
        waiting: Mutex::new(VecDeque::new()),
        delay: READ_DELAY,
    })
}

struct Logger {
    /// Answered, not read yet.
    waiting: Mutex<VecDeque<u8>>,
    delay: Duration,
}

/// An adapter with no logger on it: it takes what is sent and never answers.
pub fn empty_adapter() -> Arc<dyn SerialLink> {
    Arc::new(Adapter)
}

struct Adapter;

impl SerialLink for Adapter {
    fn configure(&self, _: u32, _: u8, _: u8, _: u8) -> Result<(), DriverError> {
        Ok(())
    }

    fn set_lines(&self, _: bool, _: bool) -> Result<(), DriverError> {
        Ok(())
    }

    fn send_break(&self, _: u32) -> Result<(), DriverError> {
        Ok(())
    }

    fn write(&self, _: &[u8]) -> Result<(), DriverError> {
        Ok(())
    }

    fn read(&self, _: u32, _: u32) -> Result<Vec<u8>, DriverError> {
        Ok(Vec::new())
    }
}

/// A water level and a temperature, with a daily wave and a slow one.
fn recording() -> String {
    let mut text = String::from("SIMREC SIM0001\n");
    for sample in 0..SAMPLES {
        let hours = f64::from(sample);
        let level = 1.5
            + 0.35 * (hours / 700.0 * std::f64::consts::TAU).sin()
            + 0.04 * (hours / 24.0 * std::f64::consts::TAU).sin();
        let temperature = 9.0
            + 7.0 * (hours / 6000.0 * std::f64::consts::TAU).cos()
            + 0.8 * (hours / 24.0 * std::f64::consts::TAU).sin();
        let micros = FIRST_MICROS.saturating_add(i64::from(sample).saturating_mul(STEP_MICROS));
        // Writing to a string cannot fail.
        let _ = writeln!(text, "{micros},{level:.4},{temperature:.2}");
    }
    text
}

fn answer(command: &[u8]) -> Result<String, DriverError> {
    match command {
        b"ID?\n" => Ok("SIMULATED|SimLogger|SIM0001|1.0.0\n".to_owned()),
        b"STAT?\n" => Ok("SIMULATED|battery=86|memory=12|idle\n".to_owned()),
        b"READ?\n" => {
            let recording = recording();
            Ok(format!("REC {}\n{recording}", recording.len()))
        }
        _ => Err(DriverError::Other("unknown command".to_owned())),
    }
}

impl SerialLink for Logger {
    fn configure(&self, _: u32, _: u8, _: u8, _: u8) -> Result<(), DriverError> {
        Ok(())
    }

    fn set_lines(&self, _: bool, _: bool) -> Result<(), DriverError> {
        Ok(())
    }

    fn send_break(&self, _: u32) -> Result<(), DriverError> {
        Ok(())
    }

    fn write(&self, data: &[u8]) -> Result<(), DriverError> {
        let answer = answer(data)?;
        self.waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(answer.bytes());
        Ok(())
    }

    fn read(&self, max: u32, _: u32) -> Result<Vec<u8>, DriverError> {
        thread::sleep(self.delay);
        let mut waiting = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        let count = usize::try_from(max)
            .unwrap_or(usize::MAX)
            .min(waiting.len());
        Ok(waiting.drain(..count).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_recording_is_announced_with_its_length() {
        let logger = Logger {
            waiting: Mutex::new(VecDeque::new()),
            delay: Duration::ZERO,
        };
        assert_eq!(logger.write(b"READ?\n"), Ok(()));
        let text = String::from_utf8(logger.read(u32::MAX, 0).unwrap_or_default());
        let text = text.unwrap_or_default();
        let (header, body) = text.split_once('\n').unwrap_or_default();
        assert_eq!(header, format!("REC {}", body.len()));
        assert_eq!(body.lines().count(), 6_001);
        assert!(logger.write(b"ERASE\n").is_err());
    }
}
