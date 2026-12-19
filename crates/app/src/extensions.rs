//! Installing, listing and removing extensions. Loading one compiles its
//! component, which takes about a second for a large one: the result is kept.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use core_driver::contract::Capability;
use core_driver::manifest::{Manifest, normalize_id};
use core_driver::registry::InstalledExtension;
use core_driver::store::{ExtensionStore, Package, read_package};
use driver_wasm::{ComponentDriver, Limits};
use engine::Reader;
use tauri::http::{HeaderValue, Response};
use tauri::{State, WebviewWindow};

use crate::api::{ExtensionInfo, Failure, ScreenInfo};
use crate::{dialog, failure};

pub struct Extensions {
    store: ExtensionStore,
    /// Shown to the user, waiting for a yes.
    pending: Mutex<Option<Package>>,
    /// By checksum of the component.
    loaded: Mutex<HashMap<String, Arc<ComponentDriver>>>,
    /// HTML of the screen being shown.
    screen: Mutex<String>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Extensions {
    pub fn new(store: ExtensionStore) -> Self {
        Self {
            store,
            pending: Mutex::new(None),
            loaded: Mutex::new(HashMap::new()),
            screen: Mutex::new(String::new()),
        }
    }

    /// The installed extension with this identifier.
    pub fn installed(&self, id: &str) -> Result<InstalledExtension, Failure> {
        let id = normalize_id(id);
        self.store
            .list()
            .map_err(failure)?
            .into_iter()
            .flatten()
            .find(|extension| normalize_id(&extension.manifest.id) == id)
            .ok_or_else(|| failure("this extension is not installed"))
    }

    pub fn load(&self, extension: &InstalledExtension) -> Result<Arc<ComponentDriver>, String> {
        if let Some(driver) = lock(&self.loaded).get(&extension.sha256) {
            return Ok(Arc::clone(driver));
        }
        let driver = ComponentDriver::load(extension, Limits::default())
            .map(Arc::new)
            .map_err(|error| error.to_string())?;
        lock(&self.loaded).insert(extension.sha256.clone(), Arc::clone(&driver));
        Ok(driver)
    }

    /// The manifests of the installed extensions that read files.
    fn file_readers(&self) -> Vec<InstalledExtension> {
        let Ok(list) = self.store.list() else {
            return Vec::new();
        };
        list.into_iter()
            .flatten()
            .filter(|it| it.manifest.capabilities.contains(&Capability::Decode))
            .collect()
    }

    /// Those extensions, loaded. One that does not load is left out: the list
    /// of extensions says why.
    pub fn readers(&self) -> Vec<Reader> {
        self.file_readers()
            .iter()
            .filter_map(|extension| {
                let driver = self.load(extension).ok()?;
                Some(Reader::new(driver, &extension.manifest))
            })
            .collect()
    }

    /// The file extensions they name, for the filter of a dialog.
    pub fn file_types(&self) -> Vec<String> {
        let mut types: Vec<String> = self
            .file_readers()
            .into_iter()
            .flat_map(|it| {
                let manifest = it.manifest;
                manifest
                    .file_types
                    .into_iter()
                    .chain(manifest.text_file_types)
            })
            .collect();
        types.sort();
        types.dedup();
        types
    }

    fn list(&self) -> Result<Vec<ExtensionInfo>, Failure> {
        let list = self.store.list().map_err(failure)?;
        Ok(list
            .into_iter()
            .map(|item| match item {
                Ok(extension) => {
                    let problem = self.load(&extension).err();
                    describe(&extension.manifest, problem)
                }
                Err(error) => ExtensionInfo {
                    id: String::new(),
                    name: "?".to_owned(),
                    version: String::new(),
                    license: String::new(),
                    capabilities: Vec::new(),
                    devices: Vec::new(),
                    files: Vec::new(),
                    writes_to_device: false,
                    problem: Some(error.to_string()),
                },
            })
            .collect())
    }
}

/// What the manifest declares, as the user reads it.
fn describe(manifest: &Manifest, problem: Option<String>) -> ExtensionInfo {
    let access = &manifest.access;
    let mut devices: Vec<String> = access
        .usb_hid
        .iter()
        .flat_map(|entry| {
            entry
                .product_ids
                .iter()
                .map(|product| format!("USB {:04x}:{product:04x}", entry.vendor_id))
        })
        .collect();
    if access.allows_serial() {
        devices.push("serial port".to_owned());
    }
    ExtensionInfo {
        id: normalize_id(&manifest.id),
        name: manifest.name.clone(),
        version: manifest.version.clone(),
        license: manifest.license.clone(),
        capabilities: manifest
            .capabilities
            .iter()
            .map(|capability| capability.name().to_owned())
            .collect(),
        devices,
        files: manifest
            .file_types
            .iter()
            .chain(&manifest.text_file_types)
            .map(|it| format!(".{it}"))
            .collect(),
        writes_to_device: manifest.writes_to_device,
        problem,
    }
}

#[tauri::command(async)]
pub fn screens(state: State<'_, Extensions>) -> Result<Vec<ScreenInfo>, Failure> {
    let list = state.store.list().map_err(failure)?;
    Ok(list
        .into_iter()
        .flatten()
        .flat_map(|extension| {
            let manifest = extension.manifest;
            let id = normalize_id(&manifest.id);
            manifest.screens.into_iter().map(move |screen| ScreenInfo {
                extension: id.clone(),
                id: screen.id,
                title: screen.title,
            })
        })
        .collect())
}

/// Makes a screen the one the frame is given.
#[tauri::command(async)]
pub fn show_screen(
    state: State<'_, Extensions>,
    extension: String,
    screen: String,
) -> Result<(), Failure> {
    let html = state.store.screen(&extension, &screen).map_err(failure)?;
    *lock(&state.screen) = html;
    Ok(())
}

impl Extensions {
    /// The page of the frame. Its own policy lets it run its own code and styles
    /// and reach nothing: no network, no file, no command of the application.
    pub fn screen_response(&self) -> Response<Vec<u8>> {
        let mut response = Response::new(lock(&self.screen).clone().into_bytes());
        let headers = response.headers_mut();
        headers.insert(
            "content-type",
            HeaderValue::from_static("text/html; charset=utf-8"),
        );
        headers.insert(
            "content-security-policy",
            HeaderValue::from_static(
                "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; \
                 img-src data:; form-action 'none'; base-uri 'none'",
            ),
        );
        headers.insert("cache-control", HeaderValue::from_static("no-store"));
        response
    }
}

#[tauri::command(async)]
pub fn extensions(state: State<'_, Extensions>) -> Result<Vec<ExtensionInfo>, Failure> {
    state.list()
}

/// Chooses a manifest and checks that its component loads. Nothing is
/// installed until [`install_extension`]. `None`: the dialog was closed.
#[tauri::command]
pub async fn choose_extension(
    window: WebviewWindow,
    state: State<'_, Extensions>,
) -> Result<Option<ExtensionInfo>, Failure> {
    lock(&state.pending).take();
    let chosen = dialog(&window)
        .set_title("Manifest of the extension (driver.toml)")
        .add_filter("Manifest", &["toml"])
        .pick_file()
        .await;
    let Some(file) = chosen else {
        return Ok(None);
    };
    let package = read_package(file.path()).map_err(failure)?;
    state.load(&package.as_extension()).map_err(failure)?;
    let info = describe(&package.manifest, None);
    *lock(&state.pending) = Some(package);
    Ok(Some(info))
}

#[tauri::command(async)]
pub fn install_extension(state: State<'_, Extensions>) -> Result<(), Failure> {
    let package = lock(&state.pending).take();
    let package = package.ok_or_else(|| failure("no extension was chosen"))?;
    state.store.install(&package).map_err(failure)
}

#[tauri::command(async)]
pub fn remove_extension(state: State<'_, Extensions>, id: String) -> Result<(), Failure> {
    state.store.remove(&id).map_err(failure)
}
