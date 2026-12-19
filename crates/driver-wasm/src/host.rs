//! What the component imports: host services, transports and the dataset sink.
//!
//! Resources are keyed by their 32-bit representation in host maps (decision
//! 2026-12-15). The component only ever holds handles wasmtime gave it.

use std::collections::HashMap;
use std::sync::Arc;

use core_driver::Source;
use core_driver::contract::{
    ChannelInfo, ColumnData, Connection as Granted, ConnectionKind, DatasetSink, DriverError,
    EventInfo, HostServices,
};
use core_driver::manifest::Access;
use core_driver::transport::{DeviceLink, HidLink, SerialLink};
use core_model::DeviceIdentity;
use wasmtime::component::Resource;
use wasmtime::{StoreLimits, StoreLimitsBuilder};

use crate::bindings::openlogger::driver::dataset::{self, Channel, Column, Event, Sink};
use crate::bindings::openlogger::driver::host;
use crate::bindings::openlogger::driver::preview;
use crate::bindings::openlogger::driver::transports::{
    self, Ble, Connection, File, Hid, Link, Serial, Volume,
};
use crate::bindings::openlogger::driver::types::{self, Error, Identity};
use crate::convert;

/// One thing the component sent to a sink, kept until the call succeeds.
enum Sent {
    Device(DeviceIdentity),
    TimeBasis(Option<i32>, Option<String>),
    Channels(Vec<ChannelInfo>),
    Samples(u32, Vec<i64>, Vec<ColumnData>),
    Events(Vec<EventInfo>),
    Attachment(String, String, Vec<u8>),
    Title(String),
    Warning(String),
}

struct OpenFile {
    name: String,
    bytes: Vec<u8>,
}

/// The state of one call.
pub struct State {
    pub limits: StoreLimits,
    services: Arc<dyn HostServices>,
    access: Arc<Access>,
    links: HashMap<u32, DeviceLink>,
    files: HashMap<u32, OpenFile>,
    sinks: HashMap<u32, Vec<Sent>>,
    next: u32,
    /// What the sinks may still take: the data leaves the component's memory,
    /// so its memory limit does not bound it.
    room: usize,
    overflowed: bool,
}

impl State {
    pub fn new(services: Arc<dyn HostServices>, access: Arc<Access>, memory_bytes: usize) -> Self {
        Self {
            limits: StoreLimitsBuilder::new().memory_size(memory_bytes).build(),
            services,
            access,
            links: HashMap::new(),
            files: HashMap::new(),
            sinks: HashMap::new(),
            next: 0,
            room: memory_bytes,
            overflowed: false,
        }
    }

    fn key(&mut self) -> u32 {
        let key = self.next;
        self.next = self.next.wrapping_add(1);
        key
    }

    fn add_link(&mut self, granted: &Granted) -> Result<u32, DriverError> {
        let link = self.services.link(granted)?;
        let declared = match &link {
            DeviceLink::Serial(_) => self.access.allows_serial(),
            DeviceLink::Hid(device) => {
                let (vendor, product) = device.ids();
                self.access.allows_hid(vendor, product)
            }
        };
        if !declared {
            return Err(DriverError::Other(
                "the manifest does not declare this device".to_owned(),
            ));
        }
        let key = self.key();
        self.links.insert(key, link);
        Ok(key)
    }

    /// Lends the device behind `granted` for the call.
    pub fn open(&mut self, granted: &Granted) -> Result<Link, Error> {
        let key = self.add_link(granted).map_err(convert::error_into)?;
        match self.links.get(&key) {
            Some(DeviceLink::Serial(_)) => Ok(Link::SerialPort(Resource::new_borrow(key))),
            Some(DeviceLink::Hid(_)) => Ok(Link::UsbHid(Resource::new_borrow(key))),
            None => Err(Error::Unsupported),
        }
    }

    pub fn add_files(&mut self, sources: &[Source]) -> Vec<Resource<File>> {
        sources
            .iter()
            .map(|source| {
                let key = self.key();
                self.files.insert(
                    key,
                    OpenFile {
                        name: source.name.to_owned(),
                        bytes: source.bytes.to_vec(),
                    },
                );
                Resource::new_own(key)
            })
            .collect()
    }

    pub fn add_sink(&mut self) -> u32 {
        let key = self.key();
        self.sinks.insert(key, Vec::new());
        key
    }

    /// Hands everything the component sent to the caller's sink.
    pub fn replay(&mut self, sink: u32, output: &mut dyn DatasetSink) -> Result<(), DriverError> {
        if self.overflowed {
            return Err(too_much_data());
        }
        for sent in self.sinks.remove(&sink).unwrap_or_default() {
            match sent {
                Sent::Device(value) => output.device(&value),
                Sent::TimeBasis(offset, zone) => output.time_basis(offset, zone),
                Sent::Channels(values) => output.channels(&values),
                Sent::Samples(series, times, columns) => {
                    output.samples(series, &times, &columns)?;
                }
                Sent::Events(values) => output.events(&values)?,
                Sent::Title(text) => output.title(&text),
                Sent::Warning(message) => output.warning(&message),
                Sent::Attachment(name, media_type, bytes) => {
                    output.attachment(&name, &media_type, &bytes)?;
                }
            }
        }
        Ok(())
    }

    fn keep(&mut self, sink: &Resource<Sink>, size: usize, sent: Sent) -> Result<(), DriverError> {
        // The fixed cost also bounds a flood of empty messages.
        let size = size.saturating_add(size_of::<Sent>());
        let Some(room) = self.room.checked_sub(size) else {
            self.overflowed = true;
            return Err(too_much_data());
        };
        self.room = room;
        self.sinks
            .get_mut(&sink.rep())
            .ok_or_else(|| DriverError::Other("unknown sink".to_owned()))?
            .push(sent);
        Ok(())
    }

    fn serial(&self, port: &Resource<Serial>) -> Result<&Arc<dyn SerialLink>, Error> {
        match self.links.get(&port.rep()) {
            Some(DeviceLink::Serial(link)) => Ok(link),
            _ => Err(Error::Other("unknown serial port".to_owned())),
        }
    }

    fn hid(&self, device: &Resource<Hid>) -> Result<&Arc<dyn HidLink>, Error> {
        match self.links.get(&device.rep()) {
            Some(DeviceLink::Hid(link)) => Ok(link),
            _ => Err(Error::Other("unknown HID device".to_owned())),
        }
    }

    fn file(&self, file: &Resource<File>) -> Option<&OpenFile> {
        self.files.get(&file.rep())
    }
}

fn too_much_data() -> DriverError {
    DriverError::Other("the extension handed back more data than its memory limit".to_owned())
}

impl types::Host for State {}

impl host::Host for State {
    fn now_micros(&mut self) -> i64 {
        self.services.now_micros()
    }

    fn utc_offset_seconds(&mut self) -> i32 {
        self.services.utc_offset_seconds()
    }

    fn sleep_ms(&mut self, duration: u32) -> Result<(), Error> {
        self.services
            .sleep_ms(duration)
            .map_err(convert::error_into)
    }

    fn progress(&mut self, done: u64, total: Option<u64>) {
        self.services.progress(done, total);
    }

    fn log(&mut self, message: String) {
        self.services.log(&message);
    }
}

impl transports::Host for State {
    fn wait_for_device(&mut self, timeout_ms: u32) -> Result<Connection, Error> {
        let granted = self
            .services
            .wait_for_device(timeout_ms)
            .map_err(convert::error_into)?;
        if !matches!(
            granted.kind,
            ConnectionKind::SerialPort | ConnectionKind::UsbHid
        ) {
            return Err(Error::Unsupported);
        }
        let key = self.add_link(&granted).map_err(convert::error_into)?;
        match self.links.get(&key) {
            Some(DeviceLink::Serial(_)) => Ok(Connection::SerialPort(Resource::new_own(key))),
            Some(DeviceLink::Hid(_)) => Ok(Connection::UsbHid(Resource::new_own(key))),
            None => Err(Error::Unsupported),
        }
    }
}

impl transports::HostSerial for State {
    fn configure(
        &mut self,
        port: Resource<Serial>,
        baud: u32,
        data_bits: u8,
        parity: u8,
        stop_bits: u8,
    ) -> Result<(), Error> {
        self.serial(&port)?
            .configure(baud, data_bits, parity, stop_bits)
            .map_err(convert::error_into)
    }

    fn set_lines(&mut self, port: Resource<Serial>, dtr: bool, rts: bool) -> Result<(), Error> {
        self.serial(&port)?
            .set_lines(dtr, rts)
            .map_err(convert::error_into)
    }

    fn send_break(&mut self, port: Resource<Serial>, duration_ms: u32) -> Result<(), Error> {
        self.serial(&port)?
            .send_break(duration_ms)
            .map_err(convert::error_into)
    }

    fn write(&mut self, port: Resource<Serial>, data: Vec<u8>) -> Result<(), Error> {
        self.serial(&port)?
            .write(&data)
            .map_err(convert::error_into)
    }

    fn read(
        &mut self,
        port: Resource<Serial>,
        max: u32,
        timeout_ms: u32,
    ) -> Result<Vec<u8>, Error> {
        self.serial(&port)?
            .read(max, timeout_ms)
            .map_err(convert::error_into)
    }

    fn drop(&mut self, port: Resource<Serial>) -> wasmtime::Result<()> {
        self.links.remove(&port.rep());
        Ok(())
    }
}

impl transports::HostHid for State {
    fn write_report(&mut self, device: Resource<Hid>, data: Vec<u8>) -> Result<(), Error> {
        self.hid(&device)?
            .write_report(&data)
            .map_err(convert::error_into)
    }

    fn read_report(&mut self, device: Resource<Hid>, timeout_ms: u32) -> Result<Vec<u8>, Error> {
        self.hid(&device)?
            .read_report(timeout_ms)
            .map_err(convert::error_into)
    }

    fn send_feature(&mut self, device: Resource<Hid>, data: Vec<u8>) -> Result<(), Error> {
        self.hid(&device)?
            .send_feature(&data)
            .map_err(convert::error_into)
    }

    fn get_feature(
        &mut self,
        device: Resource<Hid>,
        report_id: u8,
        length: u32,
    ) -> Result<Vec<u8>, Error> {
        self.hid(&device)?
            .get_feature(report_id, length)
            .map_err(convert::error_into)
    }

    fn drop(&mut self, device: Resource<Hid>) -> wasmtime::Result<()> {
        self.links.remove(&device.rep());
        Ok(())
    }
}

// Bluetooth and folders: no transport yet, so no component can hold one.
impl transports::HostBle for State {
    fn read(&mut self, _: Resource<Ble>, _: String, _: String) -> Result<Vec<u8>, Error> {
        Err(Error::Unsupported)
    }

    fn write(
        &mut self,
        _: Resource<Ble>,
        _: String,
        _: String,
        _: Vec<u8>,
        _: bool,
    ) -> Result<(), Error> {
        Err(Error::Unsupported)
    }

    fn subscribe(&mut self, _: Resource<Ble>, _: String, _: String) -> Result<(), Error> {
        Err(Error::Unsupported)
    }

    fn next_notification(&mut self, _: Resource<Ble>, _: u32) -> Result<(String, Vec<u8>), Error> {
        Err(Error::Unsupported)
    }

    fn drop(&mut self, _: Resource<Ble>) -> wasmtime::Result<()> {
        Ok(())
    }
}

impl transports::HostVolume for State {
    fn entries(&mut self, _: Resource<Volume>, _: String) -> Result<Vec<String>, Error> {
        Err(Error::Unsupported)
    }

    fn open(&mut self, _: Resource<Volume>, _: String) -> Result<Resource<File>, Error> {
        Err(Error::Unsupported)
    }

    fn write_new(&mut self, _: Resource<Volume>, _: String, _: Vec<u8>) -> Result<(), Error> {
        Err(Error::Unsupported)
    }

    fn replace(&mut self, _: Resource<Volume>, _: String, _: Vec<u8>) -> Result<(), Error> {
        Err(Error::Unsupported)
    }

    fn drop(&mut self, _: Resource<Volume>) -> wasmtime::Result<()> {
        Ok(())
    }
}

impl transports::HostFile for State {
    fn name(&mut self, file: Resource<File>) -> String {
        self.file(&file)
            .map_or_else(String::new, |open| open.name.clone())
    }

    fn size(&mut self, file: Resource<File>) -> u64 {
        self.file(&file).map_or(0, |open| {
            u64::try_from(open.bytes.len()).unwrap_or(u64::MAX)
        })
    }

    /// Nothing past the end of the file.
    fn read_at(
        &mut self,
        file: Resource<File>,
        offset: u64,
        length: u32,
    ) -> Result<Vec<u8>, Error> {
        let open = self
            .file(&file)
            .ok_or_else(|| Error::Other("unknown file".to_owned()))?;
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        let length = usize::try_from(length).unwrap_or(usize::MAX);
        let rest = open.bytes.get(start..).unwrap_or_default();
        Ok(rest.get(..length).unwrap_or(rest).to_vec())
    }

    fn drop(&mut self, file: Resource<File>) -> wasmtime::Result<()> {
        self.files.remove(&file.rep());
        Ok(())
    }
}

/// Passed on as it comes: nothing of it is kept.
impl preview::Host for State {
    fn channels(&mut self, values: Vec<Channel>) {
        let values: Vec<_> = values.into_iter().map(convert::channel_from).collect();
        self.services.preview_channels(&values);
    }

    fn samples(&mut self, series: u32, times_micros: Vec<i64>, columns: Vec<Column>) {
        let count = times_micros.len();
        if columns.iter().all(|column| column.values.len() == count) {
            let columns: Vec<_> = columns.into_iter().map(convert::column_from).collect();
            self.services
                .preview_samples(series, &times_micros, &columns);
        }
    }
}

impl dataset::Host for State {}

// `device`, `time-basis` and `channels` have no error path in the contract: a
// refusal there is remembered and reported by `replay`.
impl dataset::HostSink for State {
    fn device(&mut self, sink: Resource<Sink>, value: Identity) {
        let size = value.vendor.len();
        let _ = self.keep(&sink, size, Sent::Device(convert::identity_from(value)));
    }

    fn time_basis(&mut self, sink: Resource<Sink>, offset: Option<i32>, zone: Option<String>) {
        let size = zone.as_ref().map_or(0, String::len);
        let _ = self.keep(&sink, size, Sent::TimeBasis(offset, zone));
    }

    fn channels(&mut self, sink: Resource<Sink>, values: Vec<Channel>) {
        let size = values.len().saturating_mul(size_of::<Channel>());
        let values = values.into_iter().map(convert::channel_from).collect();
        let _ = self.keep(&sink, size, Sent::Channels(values));
    }

    fn samples(
        &mut self,
        sink: Resource<Sink>,
        series: u32,
        times_micros: Vec<i64>,
        columns: Vec<Column>,
    ) -> Result<(), Error> {
        let count = times_micros.len();
        if columns
            .iter()
            .any(|column| column.values.len() != count || column.quality_flags.len() != count)
        {
            return Err(Error::InvalidData(
                "a column does not have one value and one flag per time".to_owned(),
            ));
        }
        // A time, then a value and a flag per column.
        let size = count.saturating_mul(columns.len().saturating_mul(9).saturating_add(8));
        let columns = columns.into_iter().map(convert::column_from).collect();
        self.keep(&sink, size, Sent::Samples(series, times_micros, columns))
            .map_err(convert::error_into)
    }

    fn events(&mut self, sink: Resource<Sink>, values: Vec<Event>) -> Result<(), Error> {
        let size = values.len().saturating_mul(size_of::<Event>());
        let values = values.into_iter().map(convert::event_from).collect();
        self.keep(&sink, size, Sent::Events(values))
            .map_err(convert::error_into)
    }

    fn attachment(
        &mut self,
        sink: Resource<Sink>,
        name: String,
        media_type: String,
        bytes: Vec<u8>,
    ) -> Result<(), Error> {
        let size = bytes.len();
        self.keep(&sink, size, Sent::Attachment(name, media_type, bytes))
            .map_err(convert::error_into)
    }

    fn title(&mut self, sink: Resource<Sink>, text: String) {
        let size = text.len();
        let _ = self.keep(&sink, size, Sent::Title(text));
    }

    fn warning(&mut self, sink: Resource<Sink>, message: String) {
        let size = message.len();
        let _ = self.keep(&sink, size, Sent::Warning(message));
    }

    /// The sink is lent, never owned: its content stays for `replay`.
    fn drop(&mut self, _: Resource<Sink>) -> wasmtime::Result<()> {
        Ok(())
    }
}
