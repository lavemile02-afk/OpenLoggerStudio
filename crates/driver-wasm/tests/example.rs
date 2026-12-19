//! The example driver of `platform/`, built here and run against a simulated
//! logger on serial.

// Helpers of a test: a failure is a failed test.
#![allow(clippy::unwrap_used)]

use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};

use core_driver::Source;
use core_driver::contract::{
    Capability, ChannelInfo, ColumnData, Connection, ConnectionKind, DatasetSink, Driver,
    DriverError, EventInfo, HostServices,
};
use core_driver::manifest::{Access, Manifest, SerialAccess};
use core_driver::registry::InstalledExtension;
use core_driver::transport::{DeviceLink, SerialLink};
use core_model::DeviceIdentity;
use driver_wasm::{ComponentDriver, Limits, LoadError, checksum};
use transport_recorder::{Journal, record};
use transport_replay::Replay;

const RECORDING: &str = "SIMREC SIM0001\n1700000000000000,1.2\n1700003600000000,1.21\n";

/// Builds the guest once. It has its own workspace and target folder.
fn component() -> PathBuf {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            let platform = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../platform");
            let status = Command::new(env!("CARGO"))
                .args([
                    "build",
                    "--quiet",
                    "--locked",
                    "--package",
                    "driver-example",
                ])
                .args(["--target", "wasm32-wasip2"])
                .env_remove("CARGO_TARGET_DIR")
                .current_dir(&platform)
                .status()
                .unwrap();
            assert!(status.success(), "the example driver does not build");
            platform.join("target/wasm32-wasip2/debug/driver_example.wasm")
        })
        .clone()
}

fn extension(capabilities: &[Capability]) -> InstalledExtension {
    let component_path = component();
    let sha256 = checksum(&std::fs::read(&component_path).unwrap());
    InstalledExtension {
        manifest: Manifest {
            contract: "0.1".to_owned(),
            id: "https://example.org/Example/driver.git".to_owned(),
            name: "Example".to_owned(),
            version: "1.0.0".to_owned(),
            license: "MIT".to_owned(),
            capabilities: capabilities.to_vec(),
            writes_to_device: false,
            models: Vec::new(),
            file_types: Vec::new(),
            text_file_types: Vec::new(),
            screens: Vec::new(),
            commands: Vec::new(),
            access: Access {
                serial: vec![SerialAccess {
                    baud_rates: vec![9600],
                }],
                ..Access::default()
            },
        },
        component_path,
        sha256,
    }
}

const READS: &[Capability] = &[
    Capability::Identify,
    Capability::Status,
    Capability::Download,
    Capability::Decode,
];

fn load(limits: Limits) -> ComponentDriver {
    ComponentDriver::load(&extension(READS), limits).unwrap()
}

#[derive(Default)]
struct Simulated {
    ready: Mutex<VecDeque<u8>>,
    silent: bool,
}

impl SerialLink for Simulated {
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
        if self.silent {
            return Ok(());
        }
        let answer = match data {
            b"ID?\n" => "SIMULATED|SimLogger|SIM0001|1.0.0\n".to_owned(),
            b"STAT?\n" => "SIMULATED|battery=86|memory=12|idle\n".to_owned(),
            b"READ?\n" => format!("REC {}\n{RECORDING}", RECORDING.len()),
            _ => return Err(DriverError::Other("unknown command".to_owned())),
        };
        self.ready.lock().unwrap().extend(answer.bytes());
        Ok(())
    }

    fn read(&self, max: u32, _: u32) -> Result<Vec<u8>, DriverError> {
        let mut ready = self.ready.lock().unwrap();
        let count = ready.len().min(max as usize);
        Ok(ready.drain(..count).collect())
    }
}

struct Host(DeviceLink, Mutex<Vec<f64>>);

impl HostServices for Host {
    fn now_micros(&self) -> i64 {
        42
    }

    fn utc_offset_seconds(&self) -> i32 {
        0
    }

    fn sleep_ms(&self, _: u32) -> Result<(), DriverError> {
        Ok(())
    }

    fn progress(&self, _: u64, _: Option<u64>) {}

    fn log(&self, _: &str) {}

    fn preview_samples(&self, _: u32, _: &[i64], columns: &[ColumnData]) {
        self.1.lock().unwrap().extend_from_slice(&columns[0].values);
    }

    fn link(&self, _: &Connection) -> Result<DeviceLink, DriverError> {
        Ok(self.0.clone())
    }
}

fn on(link: DeviceLink) -> Arc<dyn HostServices> {
    Arc::new(Host(link, Mutex::default()))
}

fn host(silent: bool) -> Arc<dyn HostServices> {
    on(simulated(silent))
}

#[test]
fn the_samples_are_previewed_while_they_arrive() {
    let driver = load(Limits::default());
    let services = Arc::new(Host(simulated(false), Mutex::default()));
    let host: Arc<dyn HostServices> = services.clone();
    driver.download(&PORT, &host).unwrap();
    assert_eq!(*services.1.lock().unwrap(), [1.2, 1.21]);
}

fn simulated(silent: bool) -> DeviceLink {
    DeviceLink::Serial(Arc::new(Simulated {
        silent,
        ..Simulated::default()
    }))
}

#[test]
fn a_recorded_session_replays_without_the_device() {
    let driver = load(Limits::default());
    let journal = Journal::default();
    let live = on(record(simulated(false), &journal));
    let downloaded = driver.download(&PORT, &live).unwrap();

    let replay = Replay::new(journal.exchanges());
    let replayed = on(DeviceLink::Serial(replay.serial()));
    assert_eq!(driver.download(&PORT, &replayed).unwrap(), downloaded);
    assert_eq!(replay.remaining(), 0);
}

#[test]
fn an_undeclared_device_is_refused() {
    let mut installed = extension(READS);
    installed.manifest.access = Access::default();
    let driver = ComponentDriver::load(&installed, Limits::default()).unwrap();
    assert!(matches!(
        driver.identify(&PORT, &host(false)),
        Err(DriverError::Other(problem)) if problem.contains("does not declare")
    ));
    let hid = on(DeviceLink::Hid(Replay::new(Vec::new()).hid(1, 2)));
    assert!(matches!(
        load(Limits::default()).identify(&PORT, &hid),
        Err(DriverError::Other(problem)) if problem.contains("does not declare")
    ));
}

const PORT: Connection = Connection {
    kind: ConnectionKind::SerialPort,
    handle: 1,
};

#[derive(Default)]
struct Collected {
    serial: Option<String>,
    units: Vec<Option<String>>,
    values: Vec<f64>,
}

impl DatasetSink for Collected {
    fn device(&mut self, value: &DeviceIdentity) {
        self.serial.clone_from(&value.serial);
    }

    fn time_basis(&mut self, _: Option<i32>, _: Option<String>) {}

    fn channels(&mut self, values: &[ChannelInfo]) {
        self.units = values.iter().map(|channel| channel.unit.clone()).collect();
    }

    fn samples(&mut self, _: u32, _: &[i64], columns: &[ColumnData]) -> Result<(), DriverError> {
        for column in columns {
            self.values.extend_from_slice(&column.values);
        }
        Ok(())
    }

    fn events(&mut self, _: &[EventInfo]) -> Result<(), DriverError> {
        Ok(())
    }

    fn title(&mut self, _: &str) {}

    fn warning(&mut self, _: &str) {}

    fn attachment(&mut self, _: &str, _: &str, _: &[u8]) -> Result<(), DriverError> {
        Ok(())
    }
}

#[test]
fn the_example_driver_reads_and_decodes() {
    let driver = load(Limits::default());
    let host = host(false);
    assert_eq!(driver.id(), "example.org/example/driver");

    let identity = driver.identify(&PORT, &host).unwrap();
    assert_eq!(identity.serial.as_deref(), Some("SIM0001"));
    assert_eq!(
        driver.status(&PORT, &host).unwrap().battery_percent,
        Some(86.0)
    );
    let recordings = driver.download(&PORT, &host).unwrap();
    assert_eq!(recordings[0].host_time_micros, 42);
    assert_eq!(recordings[0].parts[0].bytes, RECORDING.as_bytes());

    let part = &recordings[0].parts[0];
    let mut data = Collected::default();
    let source = Source {
        name: &part.name,
        bytes: &part.bytes,
    };
    driver.decode(&[source], &[], &mut data, &host).unwrap();
    assert_eq!(data.serial.as_deref(), Some("SIM0001"));
    assert_eq!(data.units, [Some("m".to_owned())]);
    assert_eq!(data.values, [1.2, 1.21]);
}

#[test]
fn a_failure_of_the_driver_is_reported() {
    let driver = load(Limits::default());
    assert_eq!(
        driver.identify(&PORT, &host(true)),
        Err(DriverError::Timeout)
    );
    let mut data = Collected::default();
    let bad = Source {
        name: "bad",
        bytes: b"SIMREC X\nnot a sample\n",
    };
    assert!(matches!(
        driver.decode(&[bad], &[], &mut data, &host(false)),
        Err(DriverError::InvalidData(_))
    ));
    assert!(data.values.is_empty());
}

#[test]
fn an_undeclared_capability_never_reaches_the_component() {
    let driver =
        ComponentDriver::load(&extension(&[Capability::Decode]), Limits::default()).unwrap();
    assert_eq!(
        driver.identify(&PORT, &host(false)),
        Err(DriverError::Unsupported)
    );
}

#[test]
fn the_limits_stop_a_driver() {
    let fuel = load(Limits {
        fuel: 100,
        ..Limits::default()
    });
    assert!(matches!(
        fuel.identify(&PORT, &host(false)),
        Err(DriverError::Other(problem)) if problem.contains("compute limit")
    ));
    let memory = load(Limits {
        memory_bytes: 1024,
        ..Limits::default()
    });
    assert!(matches!(
        memory.identify(&PORT, &host(false)),
        Err(DriverError::Other(_))
    ));
}

#[test]
fn a_changed_component_is_refused() {
    let mut changed = extension(READS);
    changed.sha256 = checksum(b"something else");
    assert!(matches!(
        ComponentDriver::load(&changed, Limits::default()),
        Err(LoadError::Checksum)
    ));
}

/// Builds the Python example. Needs `componentize-py`, hence ignored.
fn python_component() -> PathBuf {
    let tool = std::env::var_os("OLS_COMPONENTIZE_PY").unwrap_or_else(|| "componentize-py".into());
    let folder =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../platform/driver-example-python");
    let output = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("driver_python.wasm");
    let status = Command::new(tool)
        .args(["-d", "../wit", "-w", "logger-driver", "componentize"])
        .args(["--stub-wasi", "app", "-o"])
        .arg(&output)
        .current_dir(folder)
        .status()
        .unwrap();
    assert!(status.success(), "the Python driver does not build");
    output
}

#[test]
#[ignore = "needs componentize-py (see platform/driver-example-python)"]
fn a_python_driver_reads_and_decodes() {
    let mut installed = extension(READS);
    installed.component_path = python_component();
    let bytes = std::fs::read(&installed.component_path).unwrap();
    installed.sha256 = checksum(&bytes);
    let driver = ComponentDriver::load(&installed, Limits::default()).unwrap();
    let host = host(false);

    let identity = driver.identify(&PORT, &host).unwrap();
    assert_eq!(identity.serial.as_deref(), Some("SIM0001"));
    assert_eq!(
        driver.status(&PORT, &host).unwrap().battery_percent,
        Some(86.0)
    );
    let recordings = driver.download(&PORT, &host).unwrap();
    assert_eq!(recordings[0].parts[0].bytes, RECORDING.as_bytes());
    let mut data = Collected::default();
    let source = Source {
        name: "recording.sim",
        bytes: &recordings[0].parts[0].bytes,
    };
    driver.decode(&[source], &[], &mut data, &host).unwrap();
    assert_eq!(data.values, [1.2, 1.21]);
    assert_eq!(
        driver.identify(&PORT, &self::host(true)),
        Err(DriverError::Timeout)
    );
    println!("component: {} bytes", bytes.len());
}
