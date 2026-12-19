//! A device that answers from a journal, to run a driver without hardware.
//! The driver must make the same calls in the same order.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};

use core_driver::contract::DriverError;
use core_driver::transport::{Call, Exchange, HidLink, SerialLink};

/// The journal being played. Cloning shares the position.
#[derive(Debug, Clone)]
pub struct Replay(Arc<Mutex<VecDeque<Exchange>>>);

impl Replay {
    pub fn new(exchanges: Vec<Exchange>) -> Self {
        Self(Arc::new(Mutex::new(exchanges.into())))
    }

    /// Exchanges not played yet.
    pub fn remaining(&self) -> usize {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).len()
    }

    pub fn serial(&self) -> Arc<dyn SerialLink> {
        Arc::new(Device {
            replay: self.clone(),
            ids: (0, 0),
        })
    }

    pub fn hid(&self, vendor_id: u16, product_id: u16) -> Arc<dyn HidLink> {
        Arc::new(Device {
            replay: self.clone(),
            ids: (vendor_id, product_id),
        })
    }

    /// Plays the next exchange if it is this call; a different call leaves
    /// the journal where it was.
    fn data(&self, call: &Call) -> Result<Vec<u8>, DriverError> {
        let mut rest = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match rest.pop_front() {
            Some(exchange) if exchange.call == *call => exchange.answer,
            Some(exchange) => {
                let problem = format!("the journal expects {:?}, not {call:?}", exchange.call);
                rest.push_front(exchange);
                Err(DriverError::Other(problem))
            }
            None => Err(DriverError::Disconnected),
        }
    }

    fn done(&self, call: &Call) -> Result<(), DriverError> {
        self.data(call).map(drop)
    }
}

struct Device {
    replay: Replay,
    ids: (u16, u16),
}

impl SerialLink for Device {
    fn configure(
        &self,
        baud: u32,
        data_bits: u8,
        parity: u8,
        stop_bits: u8,
    ) -> Result<(), DriverError> {
        self.replay.done(&Call::Configure {
            baud,
            data_bits,
            parity,
            stop_bits,
        })
    }

    fn set_lines(&self, dtr: bool, rts: bool) -> Result<(), DriverError> {
        self.replay.done(&Call::SetLines { dtr, rts })
    }

    fn send_break(&self, _duration_ms: u32) -> Result<(), DriverError> {
        self.replay.done(&Call::SendBreak)
    }

    fn write(&self, data: &[u8]) -> Result<(), DriverError> {
        self.replay.done(&Call::Write(data.to_vec()))
    }

    fn read(&self, max: u32, _timeout_ms: u32) -> Result<Vec<u8>, DriverError> {
        self.replay.data(&Call::Read { max })
    }
}

impl HidLink for Device {
    fn ids(&self) -> (u16, u16) {
        self.ids
    }

    fn write_report(&self, data: &[u8]) -> Result<(), DriverError> {
        self.replay.done(&Call::WriteReport(data.to_vec()))
    }

    fn read_report(&self, _timeout_ms: u32) -> Result<Vec<u8>, DriverError> {
        self.replay.data(&Call::ReadReport)
    }

    fn send_feature(&self, data: &[u8]) -> Result<(), DriverError> {
        self.replay.done(&Call::SendFeature(data.to_vec()))
    }

    fn get_feature(&self, report_id: u8, length: u32) -> Result<Vec<u8>, DriverError> {
        self.replay.data(&Call::GetFeature { report_id, length })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_in_order_and_refuses_another_call() {
        let replay = Replay::new(vec![
            Exchange {
                call: Call::SendFeature(vec![0, 1]),
                answer: Ok(Vec::new()),
            },
            Exchange {
                call: Call::ReadReport,
                answer: Err(DriverError::Timeout),
            },
        ]);
        let device = replay.hid(1, 2);
        assert!(matches!(
            device.send_feature(&[0, 2]),
            Err(DriverError::Other(_))
        ));
        assert_eq!(replay.remaining(), 2);
        assert_eq!(device.send_feature(&[0, 1]), Ok(()));
        assert_eq!(device.read_report(10), Err(DriverError::Timeout));
        assert_eq!(device.read_report(10), Err(DriverError::Disconnected));
    }
}
