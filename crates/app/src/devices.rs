//! Reading a logger with an installed extension: the device is chosen here, the
//! raw data is archived before it is decoded, and every exchange of a download
//! is kept. Only reading is offered.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use core_archive::{Entry, Metadata};
use core_driver::Source;
use core_driver::contract::{
    Capability, ChannelInfo, ColumnData, Connection, ConnectionKind, Driver, DriverError,
    HostServices, QualityFlag, Recording,
};
use core_driver::manifest::{Access, normalize_id};
use core_driver::transport::{DeviceLink, HidLink, SerialLink};
use engine::{Document, Reader};
use rfd::{AsyncMessageDialog, MessageButtons, MessageDialogResult, MessageLevel};
use tauri::ipc::Channel;
use tauri::{State, WebviewWindow};
use transport_recorder::{Journal, record};

use crate::api::{
    self, DeviceInfo, DeviceStatus, DocumentInfo, DownloadEvent, Failure, LoggerState,
};
use crate::extensions::Extensions;
use crate::{App, count, failure};

/// The simulated logger is only offered to the drivers that speak its protocol.
const EXAMPLES: &str = "example.org/openloggerstudio/driver-example";
const SIMULATED: &str = "simulated";
const EMPTY: &str = "simulated-empty";
const DEFAULT_BAUD: u32 = 9600;

pub struct Devices {
    /// Where archives and journals go.
    data: PathBuf,
    cancel: Arc<AtomicBool>,
    /// One exchange with a device at a time.
    reading: Mutex<()>,
}

impl Devices {
    pub fn new(data: PathBuf) -> Self {
        Self {
            data,
            cancel: Arc::new(AtomicBool::new(false)),
            reading: Mutex::new(()),
        }
    }
}

/// A device that can be chosen, and how to open it.
enum Choice {
    Simulated,
    /// To see what an adapter without its logger looks like.
    SimulatedEmpty,
    Serial(String),
    Hid(transport_hid::Found),
    /// A HID device the system does not present as one (macOS).
    RawHid(Box<transport_usb::Found>),
}

impl Choice {
    fn info(&self) -> DeviceInfo {
        let (id, label) = match self {
            Self::Simulated => (
                SIMULATED.to_owned(),
                "Simulated logger (no hardware)".into(),
            ),
            Self::SimulatedEmpty => (EMPTY.to_owned(), "Simulated adapter, no logger".into()),
            Self::Serial(port) => (format!("serial:{port}"), format!("Serial port {port}")),
            Self::Hid(found) => (
                format!("hid:{found:?}"),
                format!(
                    "USB {:04x}:{:04x} {}",
                    found.vendor_id,
                    found.product_id,
                    found.product.as_deref().unwrap_or_default()
                ),
            ),
            Self::RawHid(found) => (
                format!("usb:{}", found.id()),
                format!(
                    "USB {:04x}:{:04x} {}",
                    found.vendor_id,
                    found.product_id,
                    found.product.as_deref().unwrap_or_default()
                ),
            ),
        };
        DeviceInfo { id, label }
    }

    fn open(&self, access: &Access) -> Result<DeviceLink, DriverError> {
        Ok(match self {
            Self::Simulated => DeviceLink::Serial(transport_simulator::example_logger()),
            Self::SimulatedEmpty => DeviceLink::Serial(transport_simulator::empty_adapter()),
            Self::Serial(port) => {
                let baud = access
                    .serial
                    .iter()
                    .find_map(|entry| entry.baud_rates.first().copied())
                    .unwrap_or(DEFAULT_BAUD);
                DeviceLink::Serial(transport_serial::open(port, baud)?)
            }
            Self::Hid(found) => DeviceLink::Hid(transport_hid::open(found)?),
            Self::RawHid(found) => DeviceLink::Hid(transport_usb::open(found)?),
        })
    }
}

fn choices(id: &str, access: &Access) -> Result<Vec<Choice>, DriverError> {
    let mut choices = Vec::new();
    if normalize_id(id).starts_with(EXAMPLES) {
        choices.push(Choice::Simulated);
        choices.push(Choice::SimulatedEmpty);
    }
    if access.allows_serial() {
        choices.extend(transport_serial::ports()?.into_iter().map(Choice::Serial));
    }
    let hid = transport_hid::devices(access)?;
    // Only what the system does not already offer as HID.
    let raw: Vec<_> = transport_usb::devices(access)?
        .into_iter()
        .filter(|raw| {
            !hid.iter()
                .any(|it| (it.vendor_id, it.product_id) == (raw.vendor_id, raw.product_id))
        })
        .collect();
    choices.extend(hid.into_iter().map(Choice::Hid));
    choices.extend(raw.into_iter().map(Box::new).map(Choice::RawHid));
    Ok(choices)
}

/// Answers `cancelled` to every call once the user cancelled.
struct Cancellable<T: ?Sized> {
    inner: Arc<T>,
    cancel: Arc<AtomicBool>,
}

impl<T: ?Sized> Cancellable<T> {
    fn get(&self) -> Result<&T, DriverError> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(DriverError::Cancelled);
        }
        Ok(&self.inner)
    }
}

impl SerialLink for Cancellable<dyn SerialLink> {
    fn configure(&self, baud: u32, data: u8, parity: u8, stop: u8) -> Result<(), DriverError> {
        self.get()?.configure(baud, data, parity, stop)
    }

    fn set_lines(&self, dtr: bool, rts: bool) -> Result<(), DriverError> {
        self.get()?.set_lines(dtr, rts)
    }

    fn send_break(&self, duration_ms: u32) -> Result<(), DriverError> {
        self.get()?.send_break(duration_ms)
    }

    fn write(&self, data: &[u8]) -> Result<(), DriverError> {
        self.get()?.write(data)
    }

    fn read(&self, max: u32, timeout_ms: u32) -> Result<Vec<u8>, DriverError> {
        self.get()?.read(max, timeout_ms)
    }
}

impl HidLink for Cancellable<dyn HidLink> {
    fn ids(&self) -> (u16, u16) {
        self.inner.ids()
    }

    fn write_report(&self, data: &[u8]) -> Result<(), DriverError> {
        self.get()?.write_report(data)
    }

    fn read_report(&self, timeout_ms: u32) -> Result<Vec<u8>, DriverError> {
        self.get()?.read_report(timeout_ms)
    }

    fn send_feature(&self, data: &[u8]) -> Result<(), DriverError> {
        self.get()?.send_feature(data)
    }

    fn get_feature(&self, report_id: u8, length: u32) -> Result<Vec<u8>, DriverError> {
        self.get()?.get_feature(report_id, length)
    }
}

fn cancellable(link: DeviceLink, cancel: &Arc<AtomicBool>) -> DeviceLink {
    let cancel = Arc::clone(cancel);
    match link {
        DeviceLink::Serial(inner) => DeviceLink::Serial(Arc::new(Cancellable { inner, cancel })),
        DeviceLink::Hid(inner) => DeviceLink::Hid(Arc::new(Cancellable { inner, cancel })),
    }
}

/// What the host lends to the driver.
struct Services {
    link: DeviceLink,
    cancel: Arc<AtomicBool>,
    /// `None` for a status check.
    events: Option<Channel<DownloadEvent>>,
    log: Mutex<Vec<String>>,
    /// Channels of the preview, in the order of its value lists.
    previewed: Mutex<Vec<u32>>,
}

impl Services {
    fn new(link: DeviceLink, cancel: Arc<AtomicBool>) -> Self {
        Self {
            link,
            cancel,
            events: None,
            log: Mutex::new(Vec::new()),
            previewed: Mutex::new(Vec::new()),
        }
    }

    fn send(&self, event: DownloadEvent) {
        // The download goes on even if the interface stopped listening.
        if let Some(events) = &self.events {
            let _ = events.send(event);
        }
    }
}

fn now_micros() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |time| i64::try_from(time.as_micros()).unwrap_or(0))
}

fn number(value: u64) -> u32 {
    count(usize::try_from(value).unwrap_or(usize::MAX))
}

impl HostServices for Services {
    fn now_micros(&self) -> i64 {
        now_micros()
    }

    fn utc_offset_seconds(&self) -> i32 {
        time::UtcOffset::current_local_offset().map_or(0, |offset| offset.whole_seconds())
    }

    fn sleep_ms(&self, duration_ms: u32) -> Result<(), DriverError> {
        let mut left = duration_ms.min(core_driver::transport::MAX_TIMEOUT_MS);
        while left > 0 {
            if self.cancel.load(Ordering::Relaxed) {
                return Err(DriverError::Cancelled);
            }
            let step = left.min(50);
            thread::sleep(Duration::from_millis(u64::from(step)));
            left = left.saturating_sub(step);
        }
        Ok(())
    }

    fn progress(&self, done: u64, total: Option<u64>) {
        self.send(DownloadEvent::Progress {
            done: number(done),
            total: total.map(number),
        });
    }

    fn log(&self, message: &str) {
        self.log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(message.to_owned());
    }

    /// A preview without units is not drawn: the final decode says why.
    fn preview_channels(&self, values: &[ChannelInfo]) {
        let unit = |channel: &ChannelInfo| {
            let unit = channel.unit.as_deref().unwrap_or_default();
            core_units::display(unit).trim().to_owned()
        };
        if values.iter().any(|channel| unit(channel).is_empty()) {
            return;
        }
        *self
            .previewed
            .lock()
            .unwrap_or_else(PoisonError::into_inner) =
            values.iter().map(|channel| channel.id).collect();
        self.send(DownloadEvent::Channels {
            channels: values
                .iter()
                .map(|channel| api::ChannelInfo {
                    label: channel.label.clone(),
                    unit: unit(channel),
                    min: None,
                    max: None,
                    mean: None,
                })
                .collect(),
        });
    }

    /// Only the first series is drawn.
    fn preview_samples(&self, series: u32, times_micros: &[i64], columns: &[ColumnData]) {
        let previewed = self
            .previewed
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if series != 0 || previewed.is_empty() {
            return;
        }
        let values = previewed
            .iter()
            .map(|&id| {
                let column = columns.iter().find(|column| column.channel == id);
                (0..times_micros.len())
                    .map(|row| {
                        let column = column?;
                        let missing = column.quality_flags.get(row) == Some(&QualityFlag::Missing);
                        column.values.get(row).copied().filter(|_| !missing)
                    })
                    .collect()
            })
            .collect();
        self.send(DownloadEvent::Samples {
            times: times_micros.iter().map(|&time| time as f64 / 1e6).collect(),
            values,
        });
    }

    fn link(&self, _: &Connection) -> Result<DeviceLink, DriverError> {
        Ok(self.link.clone())
    }
}

fn connection(link: &DeviceLink) -> Connection {
    Connection {
        kind: match link {
            DeviceLink::Serial(_) => ConnectionKind::SerialPort,
            DeviceLink::Hid(_) => ConnectionKind::UsbHid,
        },
        handle: 0,
    }
}

/// The journal of a download, one line per message and per exchange.
fn save_journal(folder: &Path, at: i64, services: &Services, journal: &Journal) {
    let mut lines = services
        .log
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    lines.extend(journal.exchanges().iter().map(|entry| format!("{entry:?}")));
    // A journal that cannot be written does not lose the data.
    if fs::create_dir_all(folder).is_ok() {
        let path = folder.join(format!("{at}.log"));
        let _ = core_archive::write_new(&path, lines.join("\n").as_bytes());
    }
}

/// Stores every part of every recording before anything reads them.
fn archive(folder: &Path, driver: &dyn Driver, recordings: &[Recording]) -> Result<(), Failure> {
    for recording in recordings {
        for part in &recording.parts {
            let entry = Entry {
                metadata: Metadata {
                    driver_id: driver.id().to_owned(),
                    driver_version: driver.version().to_owned(),
                    device_model: recording.device.model.clone(),
                    device_serial: recording.device.serial.clone(),
                    read_at_us: recording.host_time_micros,
                    device_clock_us: recording.device_time_micros,
                },
                raw: part.bytes.clone(),
            };
            entry.store(folder).map_err(failure)?;
        }
    }
    Ok(())
}

#[tauri::command(async)]
pub fn devices(
    extensions: State<'_, Extensions>,
    extension: String,
) -> Result<Vec<DeviceInfo>, Failure> {
    let installed = extensions.installed(&extension)?;
    let list = choices(&installed.manifest.id, &installed.manifest.access).map_err(failure)?;
    Ok(list.iter().map(Choice::info).collect())
}

/// Whether the adapter and the logger are there. Asking a logger sends it the
/// identification request of the extension, so this is only done for a device
/// the user chose. These checks are not kept in the journal.
#[tauri::command(async)]
pub fn device_status(
    extensions: State<'_, Extensions>,
    state: State<'_, Devices>,
    extension: String,
    device: String,
) -> Result<DeviceStatus, Failure> {
    let _reading = state
        .reading
        .try_lock()
        .map_err(|_| failure("a device is already being read"))?;
    let installed = extensions.installed(&extension)?;
    let access = &installed.manifest.access;
    let status = |adapter, logger, label| DeviceStatus {
        adapter,
        logger,
        label,
    };
    let found = choices(&installed.manifest.id, access)
        .map_err(failure)?
        .into_iter()
        .find(|choice| choice.info().id == device);
    let Some(choice) = found else {
        return Ok(status(false, LoggerState::Absent, None));
    };
    let driver = extensions.load(&installed).map_err(failure)?;
    if !driver.capabilities().contains(&Capability::Identify) {
        return Ok(status(true, LoggerState::Unknown, None));
    }
    let Ok(link) = choice.open(access) else {
        return Ok(status(false, LoggerState::Absent, None));
    };
    let connection = connection(&link);
    let host: Arc<dyn HostServices> =
        Arc::new(Services::new(link, Arc::new(AtomicBool::new(false))));
    Ok(match driver.identify(&connection, &host) {
        Ok(identity) => {
            let label = [identity.model, identity.serial]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ");
            status(true, LoggerState::Connected, Some(label))
        }
        Err(_) => status(true, LoggerState::Absent, None),
    })
}

/// Downloads the first recording of the device and makes it the current
/// document.
#[tauri::command(async)]
pub fn download(
    app: State<'_, App>,
    extensions: State<'_, Extensions>,
    state: State<'_, Devices>,
    extension: String,
    device: String,
    events: Channel<DownloadEvent>,
) -> Result<DocumentInfo, Failure> {
    // A status check is short: wait for it rather than refuse.
    let _reading = state.reading.lock().unwrap_or_else(PoisonError::into_inner);
    state.cancel.store(false, Ordering::Relaxed);

    let installed = extensions.installed(&extension)?;
    let driver = extensions.load(&installed).map_err(failure)?;
    if !driver.capabilities().contains(&Capability::Download) {
        return Err(failure("this extension cannot download"));
    }
    let access = &installed.manifest.access;
    let choice = choices(&installed.manifest.id, access)
        .map_err(failure)?
        .into_iter()
        .find(|choice| choice.info().id == device)
        .ok_or_else(|| failure("the device is no longer there"))?;
    let link = choice.open(access).map_err(failure)?;
    let connection = connection(&link);
    let journal = Journal::default();
    let mut services = Services::new(
        cancellable(record(link, &journal), &state.cancel),
        Arc::clone(&state.cancel),
    );
    services.events = Some(events);
    let services = Arc::new(services);
    let host: Arc<dyn HostServices> = services.clone();

    let started = now_micros();
    let downloaded = driver.download(&connection, &host);
    save_journal(&state.data.join("journals"), started, &services, &journal);
    if state.cancel.load(Ordering::Relaxed) {
        return Err(failure(DriverError::Cancelled));
    }
    let recordings = downloaded.map_err(failure)?;
    archive(&state.data.join("archive"), driver.as_ref(), &recordings)?;

    let first = recordings
        .first()
        .ok_or_else(|| failure("the logger holds no recording"))?;
    let sources: Vec<Source> = first
        .parts
        .iter()
        .map(|part| Source {
            name: &part.name,
            bytes: &part.bytes,
        })
        .collect();
    let reader = Reader::new(driver.clone(), &installed.manifest);
    // One raw part that the extension reads as a file keeps its own formats.
    if let [part] = first.parts.as_slice()
        && let Ok(document) =
            engine::open_bytes(part.name.clone(), part.bytes.clone().into(), &[], &[reader])
    {
        return Ok(app.show(document));
    }
    let dataset =
        engine::collect::decode(driver.as_ref(), &sources, &[], &host).map_err(failure)?;
    let name = dataset
        .device
        .serial
        .clone()
        .unwrap_or_else(|| installed.manifest.name.clone());
    Ok(app.show(Document {
        name,
        dataset,
        origin: None,
    }))
}

/// A command of an extension's own screen, with the device the user chose. A command
/// declared as writing is confirmed first, in a dialog the screen cannot draw or answer.
#[tauri::command]
pub async fn screen_command(
    window: WebviewWindow,
    extensions: State<'_, Extensions>,
    state: State<'_, Devices>,
    extension: String,
    name: String,
    payload: String,
    device: Option<String>,
) -> Result<String, Failure> {
    let installed = extensions.installed(&extension)?;
    let driver = extensions.load(&installed).map_err(failure)?;
    if !driver.capabilities().contains(&Capability::Command) {
        return Err(failure("this extension has no commands"));
    }
    if device.is_some()
        && installed.manifest.command_writes(&name)
        && !confirmed(&window, &installed.manifest.name, &name).await
    {
        return Err(failure("cancelled: nothing was written"));
    }
    let _reading = state.reading.lock().unwrap_or_else(PoisonError::into_inner);
    let access = &installed.manifest.access;
    let link = match device {
        Some(device) => Some(
            choices(&installed.manifest.id, access)
                .map_err(failure)?
                .into_iter()
                .find(|choice| choice.info().id == device)
                .ok_or_else(|| failure("the device is no longer there"))?
                .open(access)
                .map_err(failure)?,
        ),
        None => None,
    };
    let connection = link.as_ref().map(connection);
    let journal = Journal::default();
    let link = match link {
        Some(link) => record(link, &journal),
        // Never used: without a device the driver gets no connection.
        None => DeviceLink::Serial(transport_simulator::empty_adapter()),
    };
    let services = Arc::new(Services::new(link, Arc::new(AtomicBool::new(false))));
    let host: Arc<dyn HostServices> = services.clone();
    let started = now_micros();
    let answer = driver.command(&name, connection.as_ref(), &payload, &host);
    if connection.is_some() {
        save_journal(&state.data.join("journals"), started, &services, &journal);
    }
    answer.map_err(failure)
}

/// Asks the user before an extension writes to a device.
async fn confirmed(window: &WebviewWindow, extension: &str, command: &str) -> bool {
    let answer = AsyncMessageDialog::new()
        .set_parent(window)
        .set_level(MessageLevel::Warning)
        .set_title("Write to the device?")
        .set_description(format!(
            "The extension \"{extension}\" asks to write to the device (command \"{command}\"). \
             Data in the device may be lost."
        ))
        .set_buttons(MessageButtons::OkCancel)
        .show()
        .await;
    matches!(answer, MessageDialogResult::Ok)
}

#[tauri::command]
pub fn cancel_download(state: State<'_, Devices>) {
    state.cancel.store(true, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_examples_get_the_simulated_logger() {
        let offered = |id| {
            choices(id, &Access::default())
                .map(|list| list.iter().any(|it| it.info().id == SIMULATED))
        };
        assert_eq!(
            offered("https://example.org/openloggerstudio/driver-example-python"),
            Ok(true)
        );
        assert_eq!(offered("https://example.org/other"), Ok(false));
    }

    #[test]
    fn a_cancelled_link_answers_cancelled() {
        let cancel = Arc::new(AtomicBool::new(false));
        let link = DeviceLink::Serial(transport_simulator::example_logger());
        let DeviceLink::Serial(port) = cancellable(link, &cancel) else {
            return;
        };
        assert_eq!(port.write(b"ID?\n"), Ok(()));
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(port.read(16, 0), Err(DriverError::Cancelled));
    }
}
