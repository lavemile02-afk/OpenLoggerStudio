//! The registry of installed extensions.
//!
//! Installation keeps the component file and its checksum (`CONTRAT-PILOTES.md`
//! section 3); one extension per repository, so one normalised identifier per
//! extension (decision 2026-12-15).

use std::path::PathBuf;

use sha2::{Digest, Sha256};

use crate::manifest::{Manifest, ManifestError, normalize_id};

/// The SHA-256 of bytes, in hexadecimal, as an installed extension keeps it.
pub fn checksum(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// An installed extension: its manifest, its component file and the checksum
/// kept at install time.
#[derive(Debug, Clone)]
pub struct InstalledExtension {
    pub manifest: Manifest,
    pub component_path: PathBuf,
    /// SHA-256 of the component file, kept at install time.
    pub sha256: String,
}

/// Why the registry refuses an extension.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryError {
    /// The manifest does not meet the rules.
    InvalidManifest(ManifestError),
    /// The normalised identifier is already installed.
    DuplicateId(String),
}

impl std::fmt::Display for RegistryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidManifest(error) => error.fmt(formatter),
            Self::DuplicateId(id) => write!(formatter, "{id} is already installed"),
        }
    }
}

impl std::error::Error for RegistryError {}

/// The installed extensions, keyed by their normalised identifier.
#[derive(Debug, Default)]
pub struct Registry {
    extensions: Vec<InstalledExtension>,
}

impl Registry {
    /// Validates the manifest, then installs. A duplicate identifier is
    /// refused: one extension per repository.
    pub fn register(&mut self, extension: InstalledExtension) -> Result<(), RegistryError> {
        extension
            .manifest
            .validate()
            .map_err(RegistryError::InvalidManifest)?;
        let id = normalize_id(&extension.manifest.id);
        if self
            .extensions
            .iter()
            .any(|other| normalize_id(&other.manifest.id) == id)
        {
            return Err(RegistryError::DuplicateId(id));
        }
        self.extensions.push(extension);
        Ok(())
    }

    /// Finds an installed extension by its source link, normalised.
    pub fn find(&self, id: &str) -> Option<&InstalledExtension> {
        let id = normalize_id(id);
        self.extensions
            .iter()
            .find(|other| normalize_id(&other.manifest.id) == id)
    }

    /// Every installed extension.
    pub fn all(&self) -> &[InstalledExtension] {
        &self.extensions
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::Capability;
    use crate::manifest::Access;

    fn manifest(id: &str) -> Manifest {
        Manifest {
            contract: String::from("0.1"),
            id: String::from(id),
            name: String::from("Test"),
            version: String::from("1.0.0"),
            license: String::new(),
            capabilities: vec![Capability::Decode],
            writes_to_device: false,
            models: Vec::new(),
            file_types: Vec::new(),
            text_file_types: Vec::new(),
            screens: Vec::new(),
            commands: Vec::new(),
            access: Access::default(),
        }
    }

    fn installed(id: &str) -> InstalledExtension {
        InstalledExtension {
            manifest: manifest(id),
            component_path: PathBuf::from("driver.wasm"),
            sha256: String::from("00"),
        }
    }

    #[test]
    fn registration_validates_and_finds_by_normalised_id() {
        let mut registry = Registry::default();
        registry
            .register(installed("https://github.com/mon-auteur/pilote"))
            .unwrap();
        assert!(
            registry
                .find("HTTPS://github.com/mon-auteur/Pilote.git")
                .is_some()
        );
        assert_eq!(registry.all().len(), 1);
    }

    #[test]
    fn a_duplicate_identifier_is_refused() {
        let mut registry = Registry::default();
        registry.register(installed("github.com/a/b")).unwrap();
        assert_eq!(
            registry.register(installed("https://github.com/A/B.git")),
            Err(RegistryError::DuplicateId(String::from("github.com/a/b")))
        );
        assert_eq!(registry.all().len(), 1);
    }

    #[test]
    fn an_invalid_manifest_is_refused() {
        let mut registry = Registry::default();
        let mut extension = installed("github.com/a/b");
        extension.manifest.contract = String::from("0.9");
        assert!(matches!(
            registry.register(extension),
            Err(RegistryError::InvalidManifest(_))
        ));
        assert!(registry.all().is_empty());
    }
}
