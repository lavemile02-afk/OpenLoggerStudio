//! The component backend: an installed extension becomes a [`Driver`].
//!
//! Every call runs in a fresh instance with its own memory and compute limits,
//! so nothing survives from one call to the next and a driver that loops is
//! stopped. The component gets the contract imports and nothing else: any other
//! import, WASI included, is a trap. It has no files, network or clock of its
//! own.

#![deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

mod bindings;
mod convert;
mod host;

use std::sync::Arc;

use core_driver::Source;
use core_driver::contract::{
    Action, Capability, Connection, DatasetSink, DeviceState, Driver, DriverError, ExportFormat,
    Field, HostServices, Recording, Setting,
};
use core_driver::manifest::{Access, ManifestError, normalize_id};
use core_driver::registry::InstalledExtension;
pub use core_driver::registry::checksum;
use core_model::DeviceIdentity;
use wasmtime::component::{Component, HasSelf, Linker, Resource};
use wasmtime::{Config, Engine, Store, Trap};

use crate::bindings::exports::openlogger::driver::driver::Guest;
use crate::bindings::openlogger::driver::types::Error;
use crate::bindings::{LoggerDriver, LoggerDriverPre};
use crate::host::State;

/// What one call may use before it is stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Linear memory of the component, and separately the data it hands back.
    pub memory_bytes: usize,
    /// Wasmtime fuel, roughly one unit per executed instruction. Time spent
    /// waiting in the host does not count.
    pub fuel: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            memory_bytes: 1 << 30,
            fuel: 100_000_000_000,
        }
    }
}

/// Why an extension cannot be loaded.
#[derive(Debug)]
pub enum LoadError {
    Manifest(ManifestError),
    Read(std::io::Error),
    /// The file is not the one that was installed.
    Checksum,
    /// The file is not a component of this contract.
    Component(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Manifest(error) => error.fmt(formatter),
            Self::Read(error) => write!(formatter, "cannot read the component: {error}"),
            Self::Checksum => write!(formatter, "the component changed since it was installed"),
            Self::Component(problem) => write!(formatter, "invalid component: {problem}"),
        }
    }
}

impl std::error::Error for LoadError {}

/// A loaded driver component.
pub struct ComponentDriver {
    id: String,
    version: String,
    capabilities: Vec<Capability>,
    access: Arc<Access>,
    limits: Limits,
    pre: LoggerDriverPre<State>,
}

impl std::fmt::Debug for ComponentDriver {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ComponentDriver")
            .field("id", &self.id)
            .field("version", &self.version)
            .finish_non_exhaustive()
    }
}

impl ComponentDriver {
    /// Checks the manifest and the checksum, then compiles the component.
    pub fn load(extension: &InstalledExtension, limits: Limits) -> Result<Self, LoadError> {
        let manifest = &extension.manifest;
        manifest.validate().map_err(LoadError::Manifest)?;
        // Read once: what is checked is what is compiled.
        let bytes = std::fs::read(&extension.component_path).map_err(LoadError::Read)?;
        if !checksum(&bytes).eq_ignore_ascii_case(&extension.sha256) {
            return Err(LoadError::Checksum);
        }
        let pre = prepare(&bytes).map_err(|error| LoadError::Component(format!("{error:#}")))?;
        Ok(Self {
            id: normalize_id(&manifest.id),
            version: manifest.version.clone(),
            capabilities: manifest.capabilities.clone(),
            access: Arc::new(manifest.access.clone()),
            limits,
            pre,
        })
    }

    /// Runs one call of a declared capability in a fresh instance. An
    /// undeclared capability never reaches the component.
    fn call<T>(
        &self,
        capability: Capability,
        services: &Arc<dyn HostServices>,
        run: impl FnOnce(&mut Store<State>, &Guest) -> wasmtime::Result<Result<T, Error>>,
    ) -> Result<(T, Store<State>), DriverError> {
        if !self.capabilities.contains(&capability) {
            return Err(DriverError::Unsupported);
        }
        let state = State::new(
            Arc::clone(services),
            Arc::clone(&self.access),
            self.limits.memory_bytes,
        );
        let mut store = Store::new(self.pre.engine(), state);
        store.limiter(|state| &mut state.limits);
        store.set_fuel(self.limits.fuel).map_err(stopped)?;
        let bindings: LoggerDriver = self.pre.instantiate(&mut store).map_err(stopped)?;
        let value = run(&mut store, bindings.openlogger_driver_driver())
            .map_err(stopped)?
            .map_err(convert::error_from)?;
        Ok((value, store))
    }
}

fn prepare(bytes: &[u8]) -> wasmtime::Result<LoggerDriverPre<State>> {
    let mut config = Config::new();
    config.consume_fuel(true);
    let engine = Engine::new(&config)?;
    let component = Component::from_binary(&engine, bytes)?;
    let mut linker = Linker::new(&engine);
    LoggerDriver::add_to_linker::<_, HasSelf<State>>(&mut linker, |state| state)?;
    // Only after the contract imports, so that those stay real.
    linker.define_unknown_imports_as_traps(&component)?;
    LoggerDriverPre::new(linker.instantiate_pre(&component)?)
}

/// A trap or a runtime refusal: the component did not answer.
fn stopped(error: wasmtime::Error) -> DriverError {
    if error.downcast_ref::<Trap>() == Some(&Trap::OutOfFuel) {
        return DriverError::Other("the extension used up its compute limit".to_owned());
    }
    DriverError::Other(format!("the extension stopped: {error:#}"))
}

impl Driver for ComponentDriver {
    fn id(&self) -> &str {
        &self.id
    }

    fn version(&self) -> &str {
        &self.version
    }

    fn capabilities(&self) -> &[Capability] {
        &self.capabilities
    }

    fn identify(
        &self,
        connection: &Connection,
        host: &Arc<dyn HostServices>,
    ) -> Result<DeviceIdentity, DriverError> {
        let (identity, _) = self.call(Capability::Identify, host, |store, guest| {
            match store.data_mut().open(connection) {
                Ok(link) => guest.call_identify(store, link),
                Err(error) => Ok(Err(error)),
            }
        })?;
        Ok(convert::identity_from(identity))
    }

    fn status(
        &self,
        connection: &Connection,
        host: &Arc<dyn HostServices>,
    ) -> Result<DeviceState, DriverError> {
        let (state, _) = self.call(Capability::Status, host, |store, guest| {
            match store.data_mut().open(connection) {
                Ok(link) => guest.call_status(store, link),
                Err(error) => Ok(Err(error)),
            }
        })?;
        Ok(convert::state_from(state))
    }

    fn download(
        &self,
        connection: &Connection,
        host: &Arc<dyn HostServices>,
    ) -> Result<Vec<Recording>, DriverError> {
        let (recordings, _) = self.call(Capability::Download, host, |store, guest| match store
            .data_mut()
            .open(connection)
        {
            Ok(link) => guest.call_download(store, link),
            Err(error) => Ok(Err(error)),
        })?;
        Ok(recordings
            .into_iter()
            .map(convert::recording_from)
            .collect())
    }

    fn launch_form(
        &self,
        connection: &Connection,
        host: &Arc<dyn HostServices>,
    ) -> Result<Vec<Field>, DriverError> {
        let (fields, _) = self.call(Capability::LaunchForm, host, |store, guest| {
            match store.data_mut().open(connection) {
                Ok(link) => guest.call_launch_form(store, link),
                Err(error) => Ok(Err(error)),
            }
        })?;
        Ok(fields.into_iter().map(convert::field_from).collect())
    }

    fn check_launch(
        &self,
        connection: &Connection,
        settings: &[Setting],
        host: &Arc<dyn HostServices>,
    ) -> Result<String, DriverError> {
        let settings = convert::settings_into(settings);
        let (summary, _) = self.call(Capability::CheckLaunch, host, |store, guest| match store
            .data_mut()
            .open(connection)
        {
            Ok(link) => guest.call_check_launch(store, link, &settings),
            Err(error) => Ok(Err(error)),
        })?;
        Ok(summary)
    }

    fn launch(
        &self,
        connection: &Connection,
        settings: &[Setting],
        host: &Arc<dyn HostServices>,
    ) -> Result<(), DriverError> {
        let settings = convert::settings_into(settings);
        self.call(Capability::Launch, host, |store, guest| {
            match store.data_mut().open(connection) {
                Ok(link) => guest.call_launch(store, link, &settings),
                Err(error) => Ok(Err(error)),
            }
        })?;
        Ok(())
    }

    fn stop(
        &self,
        connection: &Connection,
        host: &Arc<dyn HostServices>,
    ) -> Result<(), DriverError> {
        self.call(Capability::Stop, host, |store, guest| {
            match store.data_mut().open(connection) {
                Ok(link) => guest.call_stop(store, link),
                Err(error) => Ok(Err(error)),
            }
        })?;
        Ok(())
    }

    fn actions(
        &self,
        connection: &Connection,
        host: &Arc<dyn HostServices>,
    ) -> Result<Vec<Action>, DriverError> {
        let (actions, _) = self.call(Capability::Actions, host, |store, guest| {
            match store.data_mut().open(connection) {
                Ok(link) => guest.call_actions(store, link),
                Err(error) => Ok(Err(error)),
            }
        })?;
        Ok(actions.into_iter().map(convert::action_from).collect())
    }

    fn run_action(
        &self,
        connection: &Connection,
        id: &str,
        settings: &[Setting],
        host: &Arc<dyn HostServices>,
    ) -> Result<(), DriverError> {
        let settings = convert::settings_into(settings);
        self.call(Capability::RunAction, host, |store, guest| {
            match store.data_mut().open(connection) {
                Ok(link) => guest.call_run_action(store, link, id, &settings),
                Err(error) => Ok(Err(error)),
            }
        })?;
        Ok(())
    }

    /// The data reaches `output` once the component has succeeded, so a failed
    /// decode leaves it untouched.
    fn decode(
        &self,
        sources: &[Source],
        options: &[Setting],
        output: &mut dyn DatasetSink,
        host: &Arc<dyn HostServices>,
    ) -> Result<(), DriverError> {
        let options = convert::settings_into(options);
        let mut sink = 0;
        let ((), mut store) = self.call(Capability::Decode, host, |store, guest| {
            let files = store.data_mut().add_files(sources);
            sink = store.data_mut().add_sink();
            guest.call_decode(store, &files, &options, Resource::new_borrow(sink))
        })?;
        store.data_mut().replay(sink, output)
    }

    fn export_formats(
        &self,
        sources: &[Source],
        host: &Arc<dyn HostServices>,
    ) -> Result<Vec<ExportFormat>, DriverError> {
        let (formats, _) = self.call(Capability::ExportFormats, host, |store, guest| {
            let files = store.data_mut().add_files(sources);
            guest.call_export_formats(store, &files).map(Ok)
        })?;
        Ok(formats
            .into_iter()
            .map(convert::export_format_from)
            .collect())
    }

    fn render(
        &self,
        format: &str,
        sources: &[Source],
        options: &[Setting],
        host: &Arc<dyn HostServices>,
    ) -> Result<Vec<u8>, DriverError> {
        let options = convert::settings_into(options);
        let (bytes, _) = self.call(Capability::Render, host, |store, guest| {
            let files = store.data_mut().add_files(sources);
            guest.call_render(store, format, &files, &options)
        })?;
        Ok(bytes)
    }

    fn command(
        &self,
        name: &str,
        connection: Option<&Connection>,
        payload: &str,
        host: &Arc<dyn HostServices>,
    ) -> Result<String, DriverError> {
        let (answer, _) = self.call(Capability::Command, host, |store, guest| match connection
            .map(|it| store.data_mut().open(it))
            .transpose()
        {
            Ok(link) => guest.call_command(store, name, link, payload),
            Err(error) => Ok(Err(error)),
        })?;
        Ok(answer)
    }
}
