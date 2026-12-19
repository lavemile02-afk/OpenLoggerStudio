//! The extensions installed on the computer.
//!
//! An extension is offered as a `driver.toml` with its `driver.wasm` beside
//! it. OLS keeps its own copy of both, one folder per extension, with the
//! checksum taken at install time.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::manifest::{Manifest, ManifestError, normalize_id};
use crate::registry::{InstalledExtension, checksum};

pub const MANIFEST_FILE: &str = "driver.toml";
pub const COMPONENT_FILE: &str = "driver.wasm";
const CHECKSUM_FILE: &str = "sha256";

const MAX_MANIFEST: u64 = 64 * 1024;
const MAX_COMPONENT: u64 = 256 * 1024 * 1024;
const MAX_SCREEN: u64 = 2 * 1024 * 1024;

/// An extension read from where the user keeps it, not installed yet. What is
/// shown to the user is what gets installed.
#[derive(Debug, Clone)]
pub struct Package {
    pub manifest: Manifest,
    pub component_path: PathBuf,
    pub sha256: String,
    manifest_text: String,
    component: Vec<u8>,
    /// File name and content of each screen.
    screens: Vec<(String, Vec<u8>)>,
}

impl Package {
    /// The extension as it would be installed, still at its source.
    pub fn as_extension(&self) -> InstalledExtension {
        InstalledExtension {
            manifest: self.manifest.clone(),
            component_path: self.component_path.clone(),
            sha256: self.sha256.clone(),
        }
    }
}

#[derive(Debug)]
pub enum StoreError {
    Io(io::Error),
    /// The manifest cannot be read.
    Unreadable(String),
    Manifest(ManifestError),
    TooLarge(&'static str),
    /// The identifier is installed already; it is removed first.
    AlreadyInstalled(String),
    NotInstalled(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => error.fmt(formatter),
            Self::Unreadable(problem) => write!(formatter, "{MANIFEST_FILE}: {problem}"),
            Self::Manifest(error) => error.fmt(formatter),
            Self::TooLarge(file) => write!(formatter, "{file} is too large"),
            Self::AlreadyInstalled(id) => {
                write!(formatter, "{id} is already installed: remove it first")
            }
            Self::NotInstalled(id) => write!(formatter, "{id} is not installed"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<io::Error> for StoreError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

fn read_limited(path: &Path, limit: u64, name: &'static str) -> Result<Vec<u8>, StoreError> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(|error| io::Error::new(error.kind(), format!("{name}: {error}")))?
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limit {
        return Err(StoreError::TooLarge(name));
    }
    Ok(bytes)
}

/// Reads a manifest and the component beside it.
pub fn read_package(manifest_path: &Path) -> Result<Package, StoreError> {
    let bytes = read_limited(manifest_path, MAX_MANIFEST, MANIFEST_FILE)?;
    let manifest_text =
        String::from_utf8(bytes).map_err(|error| StoreError::Unreadable(error.to_string()))?;
    let manifest = Manifest::from_toml(&manifest_text)
        .map_err(|error| StoreError::Unreadable(error.to_string()))?;
    manifest.validate().map_err(StoreError::Manifest)?;
    let component_path = manifest_path.with_file_name(COMPONENT_FILE);
    let component = read_limited(&component_path, MAX_COMPONENT, COMPONENT_FILE)?;
    let screens = manifest
        .screens
        .iter()
        .map(|screen| {
            let path = manifest_path.with_file_name(&screen.entry);
            Ok((
                screen.entry.clone(),
                read_limited(&path, MAX_SCREEN, "screen")?,
            ))
        })
        .collect::<Result<Vec<_>, StoreError>>()?;
    Ok(Package {
        screens,
        manifest,
        component_path,
        sha256: checksum(&component),
        manifest_text,
        component,
    })
}

/// The folder of the installed extensions.
#[derive(Debug, Clone)]
pub struct ExtensionStore {
    root: PathBuf,
}

impl ExtensionStore {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// The identifier is a link: its checksum names the folder, so that no
    /// text of an extension ever becomes a path.
    fn folder(&self, id: &str) -> PathBuf {
        self.root.join(checksum(normalize_id(id).as_bytes()))
    }

    pub fn install(&self, package: &Package) -> Result<(), StoreError> {
        let id = normalize_id(&package.manifest.id);
        let folder = self.folder(&id);
        if folder.exists() {
            return Err(StoreError::AlreadyInstalled(id));
        }
        // Written aside then renamed: an interrupted install leaves no half
        // extension.
        let staging = folder.with_extension("new");
        fs::create_dir_all(&staging)?;
        fs::write(staging.join(MANIFEST_FILE), &package.manifest_text)?;
        fs::write(staging.join(COMPONENT_FILE), &package.component)?;
        fs::write(staging.join(CHECKSUM_FILE), &package.sha256)?;
        for (name, content) in &package.screens {
            fs::write(staging.join(name), content)?;
        }
        fs::rename(&staging, &folder)?;
        Ok(())
    }

    /// Every installed extension, by name. A folder that cannot be read is
    /// reported in place of its extension.
    pub fn list(&self) -> Result<Vec<Result<InstalledExtension, StoreError>>, StoreError> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut list = Vec::new();
        for entry in entries {
            let folder = entry?.path();
            if folder.is_dir() && folder.extension().is_none() {
                list.push(read_installed(&folder));
            }
        }
        list.sort_by_key(|item| {
            item.as_ref()
                .map(|extension| extension.manifest.name.to_lowercase())
                .unwrap_or_default()
        });
        Ok(list)
    }

    /// The HTML of an installed screen.
    pub fn screen(&self, id: &str, screen: &str) -> Result<String, StoreError> {
        let folder = self.folder(id);
        let entry = read_installed(&folder)?
            .manifest
            .screens
            .into_iter()
            .find(|it| it.id == screen)
            .ok_or_else(|| StoreError::Unreadable(format!("no screen {screen}")))?;
        let bytes = read_limited(&folder.join(entry.entry), MAX_SCREEN, "screen")?;
        String::from_utf8(bytes).map_err(|error| StoreError::Unreadable(error.to_string()))
    }

    /// Removes the copy OLS keeps; the files it came from are not touched.
    pub fn remove(&self, id: &str) -> Result<(), StoreError> {
        let folder = self.folder(id);
        if !folder.is_dir() {
            return Err(StoreError::NotInstalled(normalize_id(id)));
        }
        // A manifest that cannot be read names no screen.
        let screens = read_installed(&folder)
            .map(|it| it.manifest.screens)
            .unwrap_or_default();
        let files = [MANIFEST_FILE, COMPONENT_FILE, CHECKSUM_FILE]
            .into_iter()
            .map(str::to_owned)
            .chain(screens.into_iter().map(|it| it.entry));
        for file in files {
            match fs::remove_file(folder.join(file)) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
                _ => {}
            }
        }
        fs::remove_dir(&folder)?;
        Ok(())
    }
}

/// The manifest and the checksum of an installed folder. The component is
/// checked against that checksum when it is loaded.
fn read_installed(folder: &Path) -> Result<InstalledExtension, StoreError> {
    let text = fs::read_to_string(folder.join(MANIFEST_FILE))?;
    let manifest =
        Manifest::from_toml(&text).map_err(|error| StoreError::Unreadable(error.to_string()))?;
    manifest.validate().map_err(StoreError::Manifest)?;
    Ok(InstalledExtension {
        manifest,
        component_path: folder.join(COMPONENT_FILE),
        sha256: fs::read_to_string(folder.join(CHECKSUM_FILE))?,
    })
}
