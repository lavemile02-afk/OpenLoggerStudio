//! Minimal host for the OLS platform trial: loads the example driver
//! component and runs identify, status, download and decode against a
//! simulated logger on the serial transport.
//!
//! Flow: wait-for-device -> identify -> status -> download -> archive the
//! raw blob through a volume -> decode into a collecting sink -> print the
//! extracted dataset. The host provides every service the contract lists:
//! time, transports, dataset sink. The simulated logger lives in host
//! memory and answers a simple line protocol over serial.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use wasmtime::component::{Component, HasSelf, Linker, Resource, bindgen};
use wasmtime::{Engine, Store};
use wasmtime_wasi::{ResourceTable, WasiCtx, WasiCtxView, WasiView};

use exports::openlogger::driver::driver::Guest;
use openlogger::driver::dataset::{Channel, Column, Event, Sink};
use openlogger::driver::transports::{Ble, Connection, File, Hid, Link, Serial, Volume};
use openlogger::driver::types::{Error, Identity};

bindgen!({
    path: "../../wit",
    world: "logger-driver",
});

const WAIT_TIMEOUT_MS: u32 = 2000;

// Contents of the simulated recording: one header line, then hourly samples.
const SAMPLE_COUNT: usize = 5;
const BASE_TIME_MICROS: i64 = 1_700_000_000_000_000;
const STEP_MICROS: i64 = 3_600_000_000;
const FIRST_VALUE: f64 = 1.20;
const VALUE_STEP: f64 = 0.01;

fn main() -> wasmtime::Result<()> {
    let wasm_path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/wasm32-wasip2/debug/driver_example.wasm")
        });
    run_trial(&wasm_path)?;
    Ok(())
}

/// Runs the whole trial and returns a small report so the end-to-end test
/// can assert on it.
fn run_trial(wasm_path: &Path) -> wasmtime::Result<TrialReport> {
    let engine = Engine::default();
    let component = Component::from_file(&engine, wasm_path)?;

    let mut linker = Linker::new(&engine);
    wasmtime_wasi::p2::add_to_linker_sync(&mut linker)?;
    LoggerDriver::add_to_linker::<_, HasSelf<HostState>>(&mut linker, |state| state)?;

    let mut store = Store::new(&engine, HostState::default());
    let bindings = LoggerDriver::instantiate(&mut store, &component, &linker)?;
    let driver = bindings.openlogger_driver_driver();

    run_flow(&mut store, driver)
}

/// The end-to-end flow: wait for a device, then identify, status, download,
/// archive and decode. Each exported call takes its link freshly, because
/// the contract lends the link to the driver for the duration of one call.
fn run_flow(store: &mut Store<HostState>, driver: &Guest) -> wasmtime::Result<TrialReport> {
    let connection =
        openlogger::driver::transports::Host::wait_for_device(store.data_mut(), WAIT_TIMEOUT_MS)?;
    let serial = match connection {
        Connection::SerialPort(port) => port,
        other => {
            return Err(wasmtime::Error::msg(format!(
                "expected a serial connection, got {other:?}"
            )));
        }
    };
    let link = || Link::SerialPort(Resource::new_own(serial.rep()));

    let identity = match driver.call_identify(&mut *store, link())? {
        Ok(identity) => identity,
        Err(error) => return Err(wasmtime::Error::msg(format!("identify failed: {error}"))),
    };
    println!(
        "identify: vendor={} model={} serial={} firmware={}",
        identity.vendor,
        option(&identity.model),
        option(&identity.serial),
        option(&identity.firmware),
    );

    let state = match driver.call_status(&mut *store, link())? {
        Ok(state) => state,
        Err(error) => return Err(wasmtime::Error::msg(format!("status failed: {error}"))),
    };
    println!(
        "status: state={} battery={} memory={}",
        state.state,
        option_f64(state.battery_percent),
        option_f64(state.memory_used_percent),
    );

    let recordings = match driver.call_download(&mut *store, link())? {
        Ok(recordings) => recordings,
        Err(error) => return Err(wasmtime::Error::msg(format!("download failed: {error}"))),
    };
    let recording = recordings
        .first()
        .ok_or_else(|| wasmtime::Error::msg("download returned no recording"))?;
    let blob = recording
        .parts
        .first()
        .ok_or_else(|| wasmtime::Error::msg("recording has no parts"))?;
    println!(
        "download: {} bytes ({}) recorded at {} host-micros",
        blob.bytes.len(),
        blob.name,
        recording.host_time_micros,
    );

    // Archive the raw blob through a volume, then open it back as a file.
    let directory = std::env::temp_dir().join(format!("ols-platform-trial-{}", std::process::id()));
    fs::create_dir_all(&directory).map_err(|error| {
        wasmtime::Error::msg(format!("cannot create {}: {error}", directory.display()))
    })?;
    let volume = store.data_mut().push_volume(directory.clone());
    openlogger::driver::transports::HostVolume::write_new(
        store.data_mut(),
        Resource::new_own(volume.rep()),
        blob.name.clone(),
        blob.bytes.clone(),
    )
    .map_err(|error| wasmtime::Error::msg(format!("archive failed: {error}")))?;
    let file = openlogger::driver::transports::HostVolume::open(
        store.data_mut(),
        Resource::new_own(volume.rep()),
        blob.name.clone(),
    )
    .map_err(|error| wasmtime::Error::msg(format!("cannot open archived blob: {error}")))?;

    let sink = store.data_mut().push_sink();
    let sink_rep = sink.rep();
    match driver.call_decode(&mut *store, &[file], &[], sink)? {
        Ok(()) => {}
        Err(error) => return Err(wasmtime::Error::msg(format!("decode failed: {error}"))),
    }

    let report = print_dataset(store, Resource::new_own(sink_rep));
    println!(
        "host: trial complete; {} samples (first {} last {}), serial {}; archive kept in {}",
        report.sample_count,
        option_f64(report.first_value),
        option_f64(report.last_value),
        report.serial.as_deref().unwrap_or("-"),
        directory.display(),
    );
    Ok(report)
}

/// Prints the dataset the driver sent to the sink and summarizes it.
fn print_dataset(store: &Store<HostState>, sink: Resource<Sink>) -> TrialReport {
    let empty = CollectedDataset::default();
    let dataset = store.data().sinks.get(&sink.rep()).unwrap_or(&empty);
    let serial = dataset
        .device
        .as_ref()
        .and_then(|identity| identity.serial.clone());

    println!("decoded dataset:");
    match &dataset.device {
        Some(identity) => println!(
            "  device: vendor={} serial={}",
            identity.vendor,
            serial.as_deref().unwrap_or("-"),
        ),
        None => println!("  device: unknown"),
    }
    if let Some((offset_seconds, zone_name)) = &dataset.time_basis {
        let offset = offset_seconds.map_or_else(|| "-".to_string(), |value| value.to_string());
        println!(
            "  time basis: offset={offset} zone={}",
            zone_name.as_deref().unwrap_or("-"),
        );
    }
    for channel in &dataset.channels {
        println!(
            "  channel {}: {} quantity={} unit={}",
            channel.id,
            channel.label,
            channel.quantity.as_deref().unwrap_or("-"),
            channel.unit.as_deref().unwrap_or("-"),
        );
    }

    let mut sample_count = 0;
    let mut first_value = None;
    let mut last_value = None;
    for batch in &dataset.samples {
        println!("  series {}:", batch.series);
        for column in &batch.columns {
            sample_count += column.values.len();
            if first_value.is_none() {
                first_value = column.values.first().copied();
            }
            last_value = column.values.last().copied();
            for (time, value) in batch.times.iter().zip(column.values.iter()) {
                println!("  sample t={time} value={value}");
            }
        }
    }
    if !dataset.events.is_empty() {
        println!("  events: {}", dataset.events.len());
    }
    for (name, media_type, bytes) in &dataset.attachments {
        println!("  attachment: {name} ({media_type}) {} bytes", bytes.len());
    }

    TrialReport {
        serial,
        sample_count,
        first_value,
        last_value,
    }
}

fn option(value: &Option<String>) -> &str {
    value.as_deref().unwrap_or("-")
}

fn option_f64(value: Option<f64>) -> String {
    value.map_or_else(|| "-".to_string(), |value| value.to_string())
}

/// What the trial produced, so the end-to-end test can assert on it.
#[derive(Debug)]
struct TrialReport {
    serial: Option<String>,
    sample_count: usize,
    first_value: Option<f64>,
    last_value: Option<f64>,
}

// ---------------------------------------------------------------------------
// Host state and simulated device
// ---------------------------------------------------------------------------

#[derive(Default)]
struct HostState {
    ctx: WasiCtx,
    table: ResourceTable,
    device: SimulatedDevice,
    // Resources keyed by their 32-bit representation; the generated bindings
    // pass the representation, the host keeps the data beside it.
    serials: HashMap<u32, SimulatedSerial>,
    files: HashMap<u32, ArchivedFile>,
    volumes: HashMap<u32, VolumeFolder>,
    sinks: HashMap<u32, CollectedDataset>,
    next_rep: u32,
}

impl WasiView for HostState {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.ctx,
            table: &mut self.table,
        }
    }
}

impl HostState {
    fn new_rep(&mut self) -> u32 {
        let rep = self.next_rep;
        self.next_rep = self.next_rep.saturating_add(1);
        rep
    }

    fn push_volume(&mut self, root: PathBuf) -> Resource<Volume> {
        let rep = self.new_rep();
        self.volumes.insert(rep, VolumeFolder { root });
        Resource::new_own(rep)
    }

    fn push_sink(&mut self) -> Resource<Sink> {
        let rep = self.new_rep();
        self.sinks.insert(rep, CollectedDataset::default());
        Resource::new_own(rep)
    }
}

/// The simulated logger held in host memory. Its answers are lines of the
/// protocol described in the example driver's README.
struct SimulatedDevice {
    identity_line: String,
    status_line: String,
    recording: Vec<u8>,
}

impl Default for SimulatedDevice {
    fn default() -> Self {
        Self::simulated()
    }
}

impl SimulatedDevice {
    fn simulated() -> Self {
        let mut recording = String::from("SIMREC SIM0001\n");
        for step in 0..SAMPLE_COUNT {
            let micros = BASE_TIME_MICROS + i64::try_from(step).unwrap_or_default() * STEP_MICROS;
            recording.push_str(&format!(
                "{micros},{}\n",
                FIRST_VALUE + VALUE_STEP * (step as f64)
            ));
        }
        Self {
            identity_line: "SIMULATED|SimLogger|SIM0001|1.0.0".to_string(),
            status_line: "SIMULATED|battery=86|memory=12|idle".to_string(),
            recording: recording.into_bytes(),
        }
    }
}

/// One simulated serial port: bytes written by the driver are answered
/// immediately, and the answers wait here for the driver to read them.
#[derive(Default)]
struct SimulatedSerial {
    pending: Vec<u8>,
    ready: VecDeque<u8>,
}

/// Answer one command line of the line protocol; None for an unknown command.
fn answer_command(command: &str, device: &SimulatedDevice) -> Option<Vec<u8>> {
    match command {
        "ID?" => Some(line_bytes(&device.identity_line)),
        "STAT?" => Some(line_bytes(&device.status_line)),
        "READ?" => {
            let mut answer = line_bytes(&format!("REC {}", device.recording.len()));
            answer.extend_from_slice(&device.recording);
            Some(answer)
        }
        _ => None,
    }
}

fn line_bytes(line: &str) -> Vec<u8> {
    let mut bytes = line.as_bytes().to_vec();
    bytes.push(b'\n');
    bytes
}

fn now_micros() -> i64 {
    let since_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_micros())
        .unwrap_or(0);
    i64::try_from(since_epoch).unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Host implementations: types, host, transports, dataset
// ---------------------------------------------------------------------------

impl openlogger::driver::types::Host for HostState {}

impl openlogger::driver::host::Host for HostState {
    fn now_micros(&mut self) -> i64 {
        now_micros()
    }

    fn utc_offset_seconds(&mut self) -> i32 {
        // Local zone offset of the host clock; 0 when the zone is unknown
        // (the contract gives this function no error path).
        time::UtcOffset::current_local_offset().map_or(0, |offset| offset.whole_seconds())
    }

    fn sleep_ms(&mut self, duration: u32) -> Result<(), Error> {
        std::thread::sleep(Duration::from_millis(u64::from(duration)));
        Ok(())
    }

    fn progress(&mut self, done: u64, total: Option<u64>) {
        match total {
            Some(total) => println!("[progress] {done}/{total}"),
            None => println!("[progress] {done}"),
        }
    }

    fn log(&mut self, message: String) {
        println!("[driver] {message}");
    }
}

impl openlogger::driver::transports::Host for HostState {
    fn wait_for_device(&mut self, _timeout_ms: u32) -> Result<Connection, Error> {
        // The simulated logger is always present.
        let rep = self.new_rep();
        self.serials.insert(rep, SimulatedSerial::default());
        Ok(Connection::SerialPort(Resource::new_own(rep)))
    }
}

impl openlogger::driver::transports::HostSerial for HostState {
    fn configure(
        &mut self,
        _self_: Resource<Serial>,
        _baud: u32,
        _data_bits: u8,
        _parity: u8,
        _stop_bits: u8,
    ) -> Result<(), Error> {
        Ok(())
    }

    fn set_lines(&mut self, _self_: Resource<Serial>, _dtr: bool, _rts: bool) -> Result<(), Error> {
        Ok(())
    }

    fn send_break(&mut self, _self_: Resource<Serial>, _duration_ms: u32) -> Result<(), Error> {
        Ok(())
    }

    fn write(&mut self, self_: Resource<Serial>, data: Vec<u8>) -> Result<(), Error> {
        let port = self
            .serials
            .get_mut(&self_.rep())
            .ok_or_else(|| Error::Other("unknown serial port".to_string()))?;
        port.pending.extend_from_slice(&data);
        while let Some(position) = port.pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = port.pending.drain(..=position).collect();
            let command = String::from_utf8_lossy(&line[..line.len() - 1])
                .trim_end()
                .to_string();
            match answer_command(&command, &self.device) {
                Some(answer) => port.ready.extend(answer),
                None => return Err(Error::Other(format!("unknown command: {command}"))),
            }
        }
        Ok(())
    }

    fn read(
        &mut self,
        self_: Resource<Serial>,
        max: u32,
        _timeout_ms: u32,
    ) -> Result<Vec<u8>, Error> {
        let port = self
            .serials
            .get_mut(&self_.rep())
            .ok_or_else(|| Error::Other("unknown serial port".to_string()))?;
        let count = usize::try_from(max)
            .unwrap_or(usize::MAX)
            .min(port.ready.len());
        Ok(port.ready.drain(..count).collect())
    }

    fn drop(&mut self, rep: Resource<Serial>) -> wasmtime::Result<()> {
        self.serials.remove(&rep.rep());
        Ok(())
    }
}

impl openlogger::driver::transports::HostHid for HostState {
    fn write_report(&mut self, _self_: Resource<Hid>, _data: Vec<u8>) -> Result<(), Error> {
        Err(Error::Unsupported)
    }

    fn read_report(&mut self, _self_: Resource<Hid>, _timeout_ms: u32) -> Result<Vec<u8>, Error> {
        Err(Error::Unsupported)
    }

    fn send_feature(&mut self, _self_: Resource<Hid>, _data: Vec<u8>) -> Result<(), Error> {
        Err(Error::Unsupported)
    }

    fn get_feature(
        &mut self,
        _self_: Resource<Hid>,
        _report_id: u8,
        _length: u32,
    ) -> Result<Vec<u8>, Error> {
        Err(Error::Unsupported)
    }

    fn drop(&mut self, _rep: Resource<Hid>) -> wasmtime::Result<()> {
        Ok(())
    }
}

impl openlogger::driver::transports::HostBle for HostState {
    fn read(
        &mut self,
        _self_: Resource<Ble>,
        _service: String,
        _characteristic: String,
    ) -> Result<Vec<u8>, Error> {
        Err(Error::Unsupported)
    }

    fn write(
        &mut self,
        _self_: Resource<Ble>,
        _service: String,
        _characteristic: String,
        _data: Vec<u8>,
        _with_response: bool,
    ) -> Result<(), Error> {
        Err(Error::Unsupported)
    }

    fn subscribe(
        &mut self,
        _self_: Resource<Ble>,
        _service: String,
        _characteristic: String,
    ) -> Result<(), Error> {
        Err(Error::Unsupported)
    }

    fn next_notification(
        &mut self,
        _self_: Resource<Ble>,
        _timeout_ms: u32,
    ) -> Result<(String, Vec<u8>), Error> {
        Err(Error::Unsupported)
    }

    fn drop(&mut self, _rep: Resource<Ble>) -> wasmtime::Result<()> {
        Ok(())
    }
}

/// An archived file handed to the driver through the file resource. The
/// whole content is held in memory; the trial recordings are small.
struct ArchivedFile {
    name: String,
    bytes: Vec<u8>,
}

impl ArchivedFile {
    fn read_range(&self, offset: u64, length: u32) -> Vec<u8> {
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        if start >= self.bytes.len() {
            return Vec::new();
        }
        let requested = usize::try_from(length).unwrap_or(0);
        let end = start.saturating_add(requested).min(self.bytes.len());
        self.bytes[start..end].to_vec()
    }
}

impl openlogger::driver::transports::HostFile for HostState {
    fn name(&mut self, self_: Resource<File>) -> String {
        self.files
            .get(&self_.rep())
            .map_or_else(String::new, |file| file.name.clone())
    }

    fn size(&mut self, self_: Resource<File>) -> u64 {
        self.files
            .get(&self_.rep())
            .map_or(0, |file| u64::try_from(file.bytes.len()).unwrap_or(0))
    }

    fn read_at(
        &mut self,
        self_: Resource<File>,
        offset: u64,
        length: u32,
    ) -> Result<Vec<u8>, Error> {
        let file = self
            .files
            .get(&self_.rep())
            .ok_or_else(|| Error::Other("unknown file".to_string()))?;
        Ok(file.read_range(offset, length))
    }

    fn drop(&mut self, rep: Resource<File>) -> wasmtime::Result<()> {
        self.files.remove(&rep.rep());
        Ok(())
    }
}

/// A folder chosen by the user, held as the root of a volume resource.
struct VolumeFolder {
    root: PathBuf,
}

impl openlogger::driver::transports::HostVolume for HostState {
    fn entries(&mut self, self_: Resource<Volume>, _path: String) -> Result<Vec<String>, Error> {
        let volume = self
            .volumes
            .get(&self_.rep())
            .ok_or_else(|| Error::Other("unknown volume".to_string()))?;
        let mut names = Vec::new();
        for entry in fs::read_dir(&volume.root).map_err(|error| Error::Other(error.to_string()))? {
            let entry = entry.map_err(|error| Error::Other(error.to_string()))?;
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
        Ok(names)
    }

    fn open(&mut self, self_: Resource<Volume>, path: String) -> Result<Resource<File>, Error> {
        let volume = self
            .volumes
            .get(&self_.rep())
            .ok_or_else(|| Error::Other("unknown volume".to_string()))?;
        let bytes =
            fs::read(volume.root.join(&path)).map_err(|error| Error::Other(error.to_string()))?;
        let rep = self.new_rep();
        self.files.insert(rep, ArchivedFile { name: path, bytes });
        Ok(Resource::new_own(rep))
    }

    fn write_new(
        &mut self,
        self_: Resource<Volume>,
        path: String,
        data: Vec<u8>,
    ) -> Result<(), Error> {
        self.write_to_volume(self_, path, data)
    }

    fn replace(
        &mut self,
        self_: Resource<Volume>,
        path: String,
        data: Vec<u8>,
    ) -> Result<(), Error> {
        self.write_to_volume(self_, path, data)
    }

    fn drop(&mut self, rep: Resource<Volume>) -> wasmtime::Result<()> {
        self.volumes.remove(&rep.rep());
        Ok(())
    }
}

impl HostState {
    fn write_to_volume(
        &mut self,
        volume: Resource<Volume>,
        path: String,
        data: Vec<u8>,
    ) -> Result<(), Error> {
        let root = self
            .volumes
            .get(&volume.rep())
            .map(|volume| volume.root.clone())
            .ok_or_else(|| Error::Other("unknown volume".to_string()))?;
        fs::write(root.join(path), data).map_err(|error| Error::Other(error.to_string()))
    }
}

#[derive(Default)]
struct CollectedSamples {
    series: u32,
    times: Vec<i64>,
    columns: Vec<Column>,
}

#[derive(Default)]
struct CollectedDataset {
    device: Option<Identity>,
    time_basis: Option<(Option<i32>, Option<String>)>,
    channels: Vec<Channel>,
    samples: Vec<CollectedSamples>,
    events: Vec<Event>,
    attachments: Vec<(String, String, Vec<u8>)>,
}

impl openlogger::driver::dataset::Host for HostState {}

impl openlogger::driver::dataset::HostSink for HostState {
    fn device(&mut self, self_: Resource<Sink>, value: Identity) {
        if let Some(dataset) = self.sinks.get_mut(&self_.rep()) {
            dataset.device = Some(value);
        }
    }

    fn time_basis(
        &mut self,
        self_: Resource<Sink>,
        offset_seconds: Option<i32>,
        zone_name: Option<String>,
    ) {
        if let Some(dataset) = self.sinks.get_mut(&self_.rep()) {
            dataset.time_basis = Some((offset_seconds, zone_name));
        }
    }

    fn channels(&mut self, self_: Resource<Sink>, values: Vec<Channel>) {
        if let Some(dataset) = self.sinks.get_mut(&self_.rep()) {
            dataset.channels = values;
        }
    }

    fn samples(
        &mut self,
        self_: Resource<Sink>,
        series: u32,
        times_micros: Vec<i64>,
        columns: Vec<Column>,
    ) -> Result<(), Error> {
        if let Some(dataset) = self.sinks.get_mut(&self_.rep()) {
            dataset.samples.push(CollectedSamples {
                series,
                times: times_micros,
                columns,
            });
        }
        Ok(())
    }

    fn events(&mut self, self_: Resource<Sink>, values: Vec<Event>) -> Result<(), Error> {
        if let Some(dataset) = self.sinks.get_mut(&self_.rep()) {
            dataset.events = values;
        }
        Ok(())
    }

    fn attachment(
        &mut self,
        self_: Resource<Sink>,
        name: String,
        media_type: String,
        bytes: Vec<u8>,
    ) -> Result<(), Error> {
        if let Some(dataset) = self.sinks.get_mut(&self_.rep()) {
            dataset.attachments.push((name, media_type, bytes));
        }
        Ok(())
    }

    fn drop(&mut self, rep: Resource<Sink>) -> wasmtime::Result<()> {
        self.sinks.remove(&rep.rep());
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_answer_is_the_device_line() {
        let device = SimulatedDevice::simulated();
        let answer = answer_command("ID?", &device).expect("an answer");
        assert_eq!(
            String::from_utf8(answer).expect("utf-8"),
            format!("{}\n", device.identity_line)
        );
    }

    #[test]
    fn status_answer_is_the_device_line() {
        let device = SimulatedDevice::simulated();
        let answer = answer_command("STAT?", &device).expect("an answer");
        assert_eq!(
            String::from_utf8(answer).expect("utf-8"),
            format!("{}\n", device.status_line)
        );
    }

    #[test]
    fn read_answer_carries_the_recording() {
        let device = SimulatedDevice::simulated();
        let answer = answer_command("READ?", &device).expect("an answer");
        let header = format!("REC {}\n", device.recording.len());
        assert_eq!(&answer[..header.len()], header.as_bytes());
        assert_eq!(&answer[header.len()..], device.recording.as_slice());
    }

    #[test]
    fn unknown_command_has_no_answer() {
        let device = SimulatedDevice::simulated();
        assert!(answer_command("HELP?", &device).is_none());
    }

    #[test]
    fn serial_answers_a_command_line() {
        let mut state = HostState::default();
        let connection =
            openlogger::driver::transports::Host::wait_for_device(&mut state, WAIT_TIMEOUT_MS)
                .expect("a device");
        let port = match connection {
            Connection::SerialPort(port) => port,
            _ => unreachable!("wait_for_device returns the simulated serial port"),
        };
        openlogger::driver::transports::HostSerial::write(
            &mut state,
            Resource::new_own(port.rep()),
            b"ID?\n".to_vec(),
        )
        .expect("written");
        let chunk = openlogger::driver::transports::HostSerial::read(
            &mut state,
            Resource::new_own(port.rep()),
            256,
            WAIT_TIMEOUT_MS,
        )
        .expect("read");
        assert_eq!(
            String::from_utf8(chunk).expect("utf-8"),
            format!("{}\n", state.device.identity_line)
        );
    }

    #[test]
    fn recording_round_trips_through_a_volume() {
        let mut state = HostState::default();
        let directory =
            std::env::temp_dir().join(format!("ols-platform-unit-{}", std::process::id()));
        fs::create_dir_all(&directory).expect("temp directory");
        let volume = state.push_volume(directory);
        let device = SimulatedDevice::simulated();
        openlogger::driver::transports::HostVolume::write_new(
            &mut state,
            Resource::new_own(volume.rep()),
            "recording.sim".to_string(),
            device.recording.clone(),
        )
        .expect("written");
        let file = openlogger::driver::transports::HostVolume::open(
            &mut state,
            Resource::new_own(volume.rep()),
            "recording.sim".to_string(),
        )
        .expect("opened");
        assert_eq!(
            openlogger::driver::transports::HostFile::size(
                &mut state,
                Resource::new_own(file.rep())
            ),
            device.recording.len() as u64
        );
        let length = u32::try_from(device.recording.len()).expect("fits in u32");
        let part = openlogger::driver::transports::HostFile::read_at(
            &mut state,
            Resource::new_own(file.rep()),
            0,
            length,
        )
        .expect("read");
        assert_eq!(part, device.recording);
        // Reading past the end returns nothing.
        let past = openlogger::driver::transports::HostFile::read_at(
            &mut state,
            Resource::new_own(file.rep()),
            device.recording.len() as u64 + 1,
            16,
        )
        .expect("read");
        assert!(past.is_empty());
    }

    #[test]
    fn end_to_end_trial() -> wasmtime::Result<()> {
        let wasm_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/wasm32-wasip2/debug/driver_example.wasm");
        if !wasm_path.exists() {
            eprintln!(
                "component not built; run `cargo build -p driver-example --target wasm32-wasip2` first"
            );
            return Ok(());
        }
        let report = run_trial(&wasm_path)?;
        assert_eq!(report.serial.as_deref(), Some("SIM0001"));
        assert_eq!(report.sample_count, SAMPLE_COUNT);
        let first = report.first_value.unwrap_or_default();
        assert!((first - FIRST_VALUE).abs() < 1e-9);
        Ok(())
    }
}
