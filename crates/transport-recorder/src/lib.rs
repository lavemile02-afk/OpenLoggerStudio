//! Keeps the journal of a device: every call a driver makes and its answer.
//! `transport-replay` plays a journal back.

use std::sync::{Arc, Mutex, PoisonError};

use core_driver::contract::DriverError;
use core_driver::transport::{Call, DeviceLink, Exchange, HidLink, SerialLink};

/// The exchanges with one device, in order.
#[derive(Debug, Clone, Default)]
pub struct Journal(Arc<Mutex<Vec<Exchange>>>);

impl Journal {
    pub fn exchanges(&self) -> Vec<Exchange> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn data(
        &self,
        call: Call,
        answer: Result<Vec<u8>, DriverError>,
    ) -> Result<Vec<u8>, DriverError> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Exchange {
                call,
                answer: answer.clone(),
            });
        answer
    }

    fn done(&self, call: Call, answer: Result<(), DriverError>) -> Result<(), DriverError> {
        self.data(call, answer.map(|()| Vec::new())).map(drop)
    }
}

/// The same device, writing everything to `journal`.
pub fn record(link: DeviceLink, journal: &Journal) -> DeviceLink {
    let journal = journal.clone();
    match link {
        DeviceLink::Serial(inner) => DeviceLink::Serial(Arc::new(Recorded { inner, journal })),
        DeviceLink::Hid(inner) => DeviceLink::Hid(Arc::new(Recorded { inner, journal })),
    }
}

struct Recorded<T: ?Sized> {
    inner: Arc<T>,
    journal: Journal,
}

impl SerialLink for Recorded<dyn SerialLink> {
    fn configure(
        &self,
        baud: u32,
        data_bits: u8,
        parity: u8,
        stop_bits: u8,
    ) -> Result<(), DriverError> {
        let call = Call::Configure {
            baud,
            data_bits,
            parity,
            stop_bits,
        };
        let answer = self.inner.configure(baud, data_bits, parity, stop_bits);
        self.journal.done(call, answer)
    }

    fn set_lines(&self, dtr: bool, rts: bool) -> Result<(), DriverError> {
        let answer = self.inner.set_lines(dtr, rts);
        self.journal.done(Call::SetLines { dtr, rts }, answer)
    }

    fn send_break(&self, duration_ms: u32) -> Result<(), DriverError> {
        let answer = self.inner.send_break(duration_ms);
        self.journal.done(Call::SendBreak, answer)
    }

    fn write(&self, data: &[u8]) -> Result<(), DriverError> {
        let answer = self.inner.write(data);
        self.journal.done(Call::Write(data.to_vec()), answer)
    }

    fn read(&self, max: u32, timeout_ms: u32) -> Result<Vec<u8>, DriverError> {
        let answer = self.inner.read(max, timeout_ms);
        self.journal.data(Call::Read { max }, answer)
    }
}

impl HidLink for Recorded<dyn HidLink> {
    fn ids(&self) -> (u16, u16) {
        self.inner.ids()
    }

    fn write_report(&self, data: &[u8]) -> Result<(), DriverError> {
        let answer = self.inner.write_report(data);
        self.journal.done(Call::WriteReport(data.to_vec()), answer)
    }

    fn read_report(&self, timeout_ms: u32) -> Result<Vec<u8>, DriverError> {
        let answer = self.inner.read_report(timeout_ms);
        self.journal.data(Call::ReadReport, answer)
    }

    fn send_feature(&self, data: &[u8]) -> Result<(), DriverError> {
        let answer = self.inner.send_feature(data);
        self.journal.done(Call::SendFeature(data.to_vec()), answer)
    }

    fn get_feature(&self, report_id: u8, length: u32) -> Result<Vec<u8>, DriverError> {
        let answer = self.inner.get_feature(report_id, length);
        self.journal
            .data(Call::GetFeature { report_id, length }, answer)
    }
}
