//! Generic raw archive container: the untouched bytes of one readout and what is known
//! about it. The format is specified in `docs/archive-format.md`.
//!
//! This is the only core crate with file I/O. Nothing it writes ever replaces a file.

#![deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use core_model::Instant;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const MAGIC: &[u8; 8] = b"OLSARCH\0";
pub const FORMAT_VERSION: u16 = 1;
/// File extension of an entry.
pub const EXTENSION: &str = "olsa";
/// Larger headers or contents are refused: no logger memory comes close.
const MAX_HEADER: usize = 1 << 20;
const MAX_RAW: usize = 1 << 28;
const CHECKSUM: usize = 32;

/// What is known about a readout, stored as JSON.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Metadata {
    pub driver_id: String,
    pub driver_version: String,
    pub device_model: Option<String>,
    pub device_serial: Option<String>,
    /// Clock of the computer at the readout, microseconds since the Unix epoch (UTC).
    pub read_at_us: i64,
    /// Clock of the device at the same moment, when the driver reads it.
    pub device_clock_us: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub metadata: Metadata,
    pub raw: Vec<u8>,
}

#[derive(Debug)]
pub enum ArchiveError {
    NotAnArchive,
    UnsupportedVersion(u16),
    Truncated,
    /// Longer than its own lengths say.
    TrailingBytes,
    ChecksumMismatch,
    BadHeader(String),
    TooLarge,
    Io(io::Error),
}

impl std::fmt::Display for ArchiveError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotAnArchive => write!(formatter, "not an archive file"),
            Self::UnsupportedVersion(version) => {
                write!(formatter, "unsupported archive version {version}")
            }
            Self::Truncated => write!(formatter, "archive file is cut short"),
            Self::TrailingBytes => write!(formatter, "archive file has extra bytes"),
            Self::ChecksumMismatch => write!(formatter, "archive file is damaged (checksum)"),
            Self::BadHeader(why) => write!(formatter, "archive header is invalid: {why}"),
            Self::TooLarge => write!(formatter, "archive content is too large"),
            Self::Io(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for ArchiveError {}

impl From<io::Error> for ArchiveError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

fn take<'a>(bytes: &mut &'a [u8], count: usize) -> Result<&'a [u8], ArchiveError> {
    let (head, tail) = bytes
        .split_at_checked(count)
        .ok_or(ArchiveError::Truncated)?;
    *bytes = tail;
    Ok(head)
}

fn number<const N: usize>(bytes: &mut &[u8]) -> Result<[u8; N], ArchiveError> {
    take(bytes, N)?
        .try_into()
        .map_err(|_| ArchiveError::Truncated)
}

impl Entry {
    pub fn to_bytes(&self) -> Result<Vec<u8>, ArchiveError> {
        let header = serde_json::to_vec(&self.metadata)
            .map_err(|error| ArchiveError::BadHeader(error.to_string()))?;
        if header.len() > MAX_HEADER || self.raw.len() > MAX_RAW {
            return Err(ArchiveError::TooLarge);
        }
        let mut bytes = MAGIC.to_vec();
        bytes.extend(FORMAT_VERSION.to_be_bytes());
        bytes.extend(
            u32::try_from(header.len())
                .map_err(|_| ArchiveError::TooLarge)?
                .to_be_bytes(),
        );
        bytes.extend(&header);
        bytes.extend(
            u64::try_from(self.raw.len())
                .map_err(|_| ArchiveError::TooLarge)?
                .to_be_bytes(),
        );
        bytes.extend(&self.raw);
        let checksum = Sha256::digest(&bytes);
        bytes.extend_from_slice(&checksum);
        Ok(bytes)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ArchiveError> {
        let mut rest = bytes;
        if take(&mut rest, MAGIC.len()).ok() != Some(MAGIC.as_slice()) {
            return Err(ArchiveError::NotAnArchive);
        }
        let version = u16::from_be_bytes(number(&mut rest)?);
        if version != FORMAT_VERSION {
            return Err(ArchiveError::UnsupportedVersion(version));
        }
        let header_length = usize::try_from(u32::from_be_bytes(number(&mut rest)?))
            .map_err(|_| ArchiveError::TooLarge)?;
        if header_length > MAX_HEADER {
            return Err(ArchiveError::TooLarge);
        }
        let header = take(&mut rest, header_length)?;
        let raw_length = usize::try_from(u64::from_be_bytes(number(&mut rest)?))
            .map_err(|_| ArchiveError::TooLarge)?;
        if raw_length > MAX_RAW {
            return Err(ArchiveError::TooLarge);
        }
        let raw = take(&mut rest, raw_length)?;
        let covered = bytes.len().saturating_sub(rest.len());
        let stored = take(&mut rest, CHECKSUM)?;
        if !rest.is_empty() {
            return Err(ArchiveError::TrailingBytes);
        }
        let covered = bytes.get(..covered).ok_or(ArchiveError::Truncated)?;
        if Sha256::digest(covered).as_slice() != stored {
            return Err(ArchiveError::ChecksumMismatch);
        }
        Ok(Self {
            metadata: serde_json::from_slice(header)
                .map_err(|error| ArchiveError::BadHeader(error.to_string()))?,
            raw: raw.to_vec(),
        })
    }

    pub fn read(path: &Path) -> Result<Self, ArchiveError> {
        let limit = MAX_HEADER.saturating_add(MAX_RAW).saturating_add(64);
        if fs::metadata(path)?.len() > u64::try_from(limit).unwrap_or(u64::MAX) {
            return Err(ArchiveError::TooLarge);
        }
        Self::from_bytes(&fs::read(path)?)
    }

    /// Writes the entry under `root/<serial>/<UTC time of the readout>.olsa` and returns
    /// the path. A number is added when that name is taken.
    pub fn store(&self, root: &Path) -> Result<PathBuf, ArchiveError> {
        let bytes = self.to_bytes()?;
        let device: String = self
            .metadata
            .device_serial
            .as_deref()
            .unwrap_or_default()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        let folder = root.join(if device.is_empty() {
            "unknown"
        } else {
            &device
        });
        fs::create_dir_all(&folder)?;
        let civil = Instant::from_unix_micros(self.metadata.read_at_us)
            .to_civil(0)
            .ok_or_else(|| ArchiveError::BadHeader("readout time out of range".to_owned()))?;
        let stem = format!(
            "{:04}{:02}{:02}T{:02}{:02}{:02}Z",
            civil.year, civil.month, civil.day, civil.hour, civil.minute, civil.second
        );
        for attempt in 1..1000 {
            let suffix = if attempt == 1 {
                String::new()
            } else {
                format!("-{attempt}")
            };
            let path = folder.join(format!("{stem}{suffix}.{EXTENSION}"));
            match write_new(&path, &bytes) {
                Ok(()) => return Ok(path),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error.into()),
            }
        }
        Err(io::Error::from(io::ErrorKind::AlreadyExists).into())
    }
}

/// Creates `path` with `bytes`, whole or not at all, and never replaces a file: the bytes
/// go to a temporary file that is then linked under the final name.
pub fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let mut temporary_name = std::ffi::OsString::from(".");
    temporary_name.push(name);
    temporary_name.push(format!(
        ".{}-{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let temporary = path.with_file_name(temporary_name);

    let result = create(&temporary, bytes).and_then(|()| {
        match fs::hard_link(&temporary, path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(error),
            // shortcut: volumes without hard links (FAT, some network shares) get a plain
            // exclusive creation, which a power cut can leave partial.
            Err(_) => create(path, bytes),
        }
    });
    // Our own temporary file; the final name keeps the content.
    let _ = fs::remove_file(&temporary);
    result
}

/// Exclusive creation; a file this call created and could not fill is removed.
fn create(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file: File = OpenOptions::new().write(true).create_new(true).open(path)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    if written.is_err() {
        drop(file);
        let _ = fs::remove_file(path);
    }
    written
}

#[cfg(test)]
#[allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    fn sample() -> Entry {
        Entry {
            metadata: Metadata {
                driver_id: "test".to_owned(),
                driver_version: "1".to_owned(),
                device_serial: Some("../a b".to_owned()),
                read_at_us: 946_684_800_000_000,
                ..Metadata::default()
            },
            raw: (0..=255).collect(),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("ols-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn what_is_written_reads_back() {
        let bytes = sample().to_bytes().unwrap();
        assert_eq!(Entry::from_bytes(&bytes).unwrap(), sample());
    }

    #[test]
    fn every_cut_and_every_changed_byte_is_refused() {
        let bytes = sample().to_bytes().unwrap();
        for length in 0..bytes.len() {
            assert!(Entry::from_bytes(&bytes[..length]).is_err(), "{length}");
        }
        for index in 0..bytes.len() {
            for mask in [0x01, 0x80, 0xFF] {
                let mut changed = bytes.clone();
                changed[index] ^= mask;
                assert!(Entry::from_bytes(&changed).is_err(), "{index} {mask}");
            }
        }
        let mut longer = bytes;
        longer.push(0);
        assert!(matches!(
            Entry::from_bytes(&longer),
            Err(ArchiveError::TrailingBytes)
        ));
        assert!(matches!(
            Entry::from_bytes(b"something else"),
            Err(ArchiveError::NotAnArchive)
        ));
    }

    #[test]
    fn entries_never_replace_each_other_and_stay_under_the_root() {
        let root = scratch("archive");
        let first = sample().store(&root).unwrap();
        let second = sample().store(&root).unwrap();
        assert_ne!(first, second);
        assert_eq!(first.parent(), Some(root.join("ab").as_path()));
        assert_eq!(
            first.file_name().unwrap().to_str(),
            Some("20000101T000000Z.olsa")
        );
        assert_eq!(Entry::read(&second).unwrap(), sample());
        // No temporary file is left behind.
        assert_eq!(fs::read_dir(root.join("ab")).unwrap().count(), 2);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_existing_file_is_kept() {
        let root = scratch("write-new");
        let path = root.join("out.csv");
        write_new(&path, b"first").unwrap();
        let error = write_new(&path, b"second").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), b"first");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        fs::remove_dir_all(&root).unwrap();
    }
}
