//! Sessions, device discovery, operation queue and archiving. For now the file part:
//! open, decode, export and batch, all through drivers: OLS reads no format itself.

#![deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

pub mod collect;
// Every index and sum below is bounded by the clamped range.
#[allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
pub mod downsample;
pub mod plot;

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use core_driver::Source;
use core_driver::contract::{Capability, Driver, DriverError, HostServices};
use core_driver::manifest::Manifest;
use core_model::{Dataset, Instant};

pub use core_driver::contract::{ExportFormat, Setting, Value};
pub use core_export::{Format, iso_time};

/// Larger files are refused before being read.
const MAX_FILE: u64 = 256 * 1024 * 1024;

#[derive(Debug)]
pub enum EngineError {
    Io(io::Error),
    TooLarge,
    /// No installed driver reads this file.
    NoReader,
    /// The driver failed.
    Driver(DriverError),
    Export(core_export::ExportError),
    /// The destination exists; nothing is ever replaced.
    Exists(PathBuf),
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => error.fmt(formatter),
            Self::TooLarge => write!(formatter, "file larger than {MAX_FILE} bytes"),
            Self::NoReader => write!(formatter, "no installed extension reads this file"),
            Self::Driver(error) => error.fmt(formatter),
            Self::Export(error) => error.fmt(formatter),
            Self::Exists(path) => write!(
                formatter,
                "{} already exists and is not replaced",
                path.display()
            ),
        }
    }
}

impl std::error::Error for EngineError {}

impl From<io::Error> for EngineError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<core_export::ExportError> for EngineError {
    fn from(error: core_export::ExportError) -> Self {
        Self::Export(error)
    }
}

/// A driver that reads files, with the files its manifest names.
#[derive(Clone)]
pub struct Reader {
    pub driver: Arc<dyn Driver>,
    /// Logger files, without the dot; a folder stands for those.
    pub file_types: Vec<String>,
    /// Other files, named one by one.
    pub text_file_types: Vec<String>,
}

impl Reader {
    /// The driver of an extension, reading what its manifest says.
    pub fn new(driver: Arc<dyn Driver>, manifest: &Manifest) -> Self {
        Self {
            driver,
            file_types: manifest.file_types.clone(),
            text_file_types: manifest.text_file_types.clone(),
        }
    }

    fn names(&self, path: &Path) -> bool {
        path.extension().is_some_and(|extension| {
            self.file_types
                .iter()
                .chain(&self.text_file_types)
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
    }
}

/// What a driver may use while it reads a file: a clock and nothing else.
struct FileHost;

impl HostServices for FileHost {
    fn now_micros(&self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|since| i64::try_from(since.as_micros()).ok())
            .unwrap_or_default()
    }

    fn utc_offset_seconds(&self) -> i32 {
        0
    }

    fn sleep_ms(&self, _: u32) -> Result<(), DriverError> {
        Err(DriverError::Unsupported)
    }

    fn progress(&self, _: u64, _: Option<u64>) {}

    fn log(&self, _: &str) {}
}

fn file_host() -> Arc<dyn HostServices> {
    Arc::new(FileHost)
}

/// The file a document was read from, kept for the formats of its driver.
#[derive(Clone)]
pub struct Origin {
    driver: Arc<dyn Driver>,
    bytes: Arc<[u8]>,
    pub formats: Vec<ExportFormat>,
}

impl Origin {
    pub fn driver_id(&self) -> &str {
        self.driver.id()
    }
}

impl std::fmt::Debug for Origin {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Origin")
            .field("driver", &self.driver.id())
            .finish_non_exhaustive()
    }
}

/// An opened file, or a download.
#[derive(Debug, Clone)]
pub struct Document {
    /// File name without folders.
    pub name: String,
    pub dataset: Dataset,
    pub origin: Option<Origin>,
}

impl Document {
    /// What the user should know about the content, if anything.
    pub fn warning(&self) -> Option<String> {
        (!self.dataset.warnings.is_empty()).then(|| self.dataset.warnings.join("; "))
    }

    /// Writes the document in a format of its driver, with that driver's own
    /// options. Returns the content and the file name extension.
    pub fn render(
        &self,
        format: &str,
        options: &[Setting],
    ) -> Result<(Vec<u8>, String), EngineError> {
        let origin = self.origin.as_ref().ok_or(EngineError::NoReader)?;
        let found = origin
            .formats
            .iter()
            .find(|known| known.id == format)
            .ok_or(EngineError::Driver(DriverError::Unsupported))?;
        let source = Source {
            name: &self.name,
            bytes: &origin.bytes,
        };
        let bytes = origin
            .driver
            .render(format, &[source], options, &file_host())
            .map_err(EngineError::Driver)?;
        Ok((bytes, plain_extension(&found.file_extension)))
    }

    /// The formats of the driver that read it.
    pub fn formats(&self) -> &[ExportFormat] {
        self.origin.as_ref().map_or(&[], |origin| &origin.formats)
    }
}

pub fn open(path: &Path, options: &[Setting], readers: &[Reader]) -> Result<Document, EngineError> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(MAX_FILE.saturating_add(1))
        .read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_FILE {
        return Err(EngineError::TooLarge);
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    open_bytes(name, bytes.into(), options, readers)
}

/// The drivers that name this kind of file are asked first, then the others;
/// one that does not recognize the file lets the next try.
pub fn open_bytes(
    name: String,
    bytes: Arc<[u8]>,
    options: &[Setting],
    readers: &[Reader],
) -> Result<Document, EngineError> {
    let host = file_host();
    let mut ordered: Vec<&Reader> = readers
        .iter()
        .filter(|reader| reader.driver.capabilities().contains(&Capability::Decode))
        .collect();
    ordered.sort_by_key(|reader| !reader.names(Path::new(&name)));
    for reader in ordered {
        let source = Source {
            name: &name,
            bytes: &bytes,
        };
        let driver = reader.driver.as_ref();
        let dataset = match collect::decode(driver, &[source], options, &host) {
            Ok(dataset) => dataset,
            Err(DriverError::Unsupported) => continue,
            Err(error) => return Err(EngineError::Driver(error)),
        };
        // A driver without formats of its own still opens the file.
        let formats = if driver.capabilities().contains(&Capability::ExportFormats)
            && driver.capabilities().contains(&Capability::Render)
        {
            driver
                .export_formats(&[source], &host)
                .map_err(EngineError::Driver)?
        } else {
            Vec::new()
        };
        return Ok(Document {
            name,
            dataset,
            origin: Some(Origin {
                driver: Arc::clone(&reader.driver),
                bytes,
                formats,
            }),
        });
    }
    Err(EngineError::NoReader)
}

/// What to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportSettings {
    /// A format of OLS, for any data.
    Neutral(Format),
    /// A format of the driver that read the file.
    Driver { driver: String, format: String },
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self::Neutral(Format::default())
    }
}

impl ExportSettings {
    /// The format of the document's driver these settings name, if it has it.
    fn of<'a>(&self, document: &'a Document) -> Option<(&'a Origin, &'a ExportFormat)> {
        let Self::Driver { driver, format } = self else {
            return None;
        };
        let origin = document.origin.as_ref()?;
        if origin.driver_id() != driver {
            return None;
        }
        let found = origin.formats.iter().find(|known| &known.id == format)?;
        Some((origin, found))
    }

    /// A batch holds files of several kinds: one without the chosen driver
    /// format is written in the first neutral one.
    fn neutral(&self) -> Format {
        match self {
            Self::Neutral(format) => *format,
            Self::Driver { .. } => Format::default(),
        }
    }
}

/// The files of an export: a suffix for the file name, and the content. A driver
/// format is one file; a neutral one puts events in a second file.
pub fn export(
    document: &Document,
    settings: &ExportSettings,
) -> Result<Vec<(&'static str, Vec<u8>)>, EngineError> {
    if let Some((origin, format)) = settings.of(document) {
        let source = Source {
            name: &document.name,
            bytes: &origin.bytes,
        };
        let bytes = origin
            .driver
            .render(&format.id, &[source], &[], &file_host())
            .map_err(EngineError::Driver)?;
        return Ok(vec![("", bytes)]);
    }
    let format = settings.neutral();
    if format == Format::Json {
        let text = core_export::json(&document.dataset)?;
        return Ok(vec![("", text.into_bytes())]);
    }
    let series = core_export::series_table(&document.dataset, 0, format)?;
    let mut files = vec![("", series.into_bytes())];
    if !document.dataset.events.is_empty() {
        let events = core_export::events_table(&document.dataset, format)?;
        files.push(("_events", events.into_bytes()));
    }
    Ok(files)
}

/// The file name extension of what [`export`] writes for this document.
pub fn extension(document: &Document, settings: &ExportSettings) -> String {
    match settings.of(document) {
        Some((_, format)) => plain_extension(&format.file_extension),
        None => settings.neutral().extension().to_owned(),
    }
}

/// Never a path: an extension is letters and digits.
fn plain_extension(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .take(10)
        .collect()
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    if suffix.is_empty() {
        return path.to_path_buf();
    }
    let mut name = OsString::from(path.file_stem().unwrap_or_default());
    name.push(suffix);
    if let Some(extension) = path.extension() {
        name.push(".");
        name.push(extension);
    }
    path.with_file_name(name)
}

/// Exports to `path`. No existing file is replaced: all destinations are checked before
/// the first one is written.
pub fn export_to(
    document: &Document,
    path: &Path,
    settings: &ExportSettings,
) -> Result<Vec<PathBuf>, EngineError> {
    let files: Vec<(PathBuf, Vec<u8>)> = export(document, settings)?
        .into_iter()
        .map(|(suffix, bytes)| (with_suffix(path, suffix), bytes))
        .collect();
    if let Some((taken, _)) = files.iter().find(|(path, _)| path.exists()) {
        return Err(EngineError::Exists(taken.clone()));
    }
    for (path, bytes) in &files {
        core_archive::write_new(path, bytes).map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists {
                EngineError::Exists(path.clone())
            } else {
                EngineError::Io(error)
            }
        })?;
    }
    Ok(files.into_iter().map(|(path, _)| path).collect())
}

/// Replaces each folder by the logger files in it, in name order. Text files have to be
/// named one by one: a folder usually holds exports next to its logger files.
pub fn expand(inputs: &[PathBuf], readers: &[Reader]) -> Result<Vec<PathBuf>, EngineError> {
    let mut files = Vec::new();
    for input in inputs {
        if !input.is_dir() {
            files.push(input.clone());
            continue;
        }
        let mut found = Vec::new();
        for entry in fs::read_dir(input)? {
            let path = entry?.path();
            let is_logger_file = path.extension().is_some_and(|extension| {
                readers
                    .iter()
                    .flat_map(|reader| &reader.file_types)
                    .any(|known| extension.eq_ignore_ascii_case(known))
            });
            if is_logger_file && path.is_file() {
                found.push(path);
            }
        }
        found.sort();
        files.append(&mut found);
    }
    Ok(files)
}

#[derive(Debug)]
pub struct BatchItem {
    pub input: PathBuf,
    /// The files written, or why there are none.
    pub result: Result<Vec<PathBuf>, EngineError>,
    pub warning: Option<String>,
}

/// Exports each input to `<output>/<name>.<extension>`. A file that fails does not stop
/// the others. `progress` is called after each file with the number done and the total;
/// `cancel` is checked between files.
pub fn batch(
    inputs: &[PathBuf],
    output: &Path,
    options: &[Setting],
    readers: &[Reader],
    settings: &ExportSettings,
    cancel: &AtomicBool,
    mut progress: impl FnMut(usize, usize, &BatchItem),
) -> Vec<BatchItem> {
    let mut done = Vec::new();
    for input in inputs {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let mut warning = None;
        let result = open(input, options, readers).and_then(|document| {
            warning = document.warning();
            let mut name = OsString::from(input.file_stem().unwrap_or_default());
            name.push(".");
            name.push(extension(&document, settings));
            export_to(&document, &output.join(name), settings)
        });
        let item = BatchItem {
            input: input.clone(),
            result,
            warning,
        };
        progress(done.len().saturating_add(1), inputs.len(), &item);
        done.push(item);
    }
    done
}

/// First and last sample times of a document.
pub fn time_span(document: &Document) -> Option<(Instant, Instant)> {
    let times = &document.dataset.series.first()?.times;
    Some((*times.iter().min()?, *times.iter().max()?))
}

#[cfg(test)]
#[allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;
    use core_driver::contract::{ChannelInfo, ColumnData, DatasetSink, QualityFlag};

    const TEXT: &[u8] = b"made up\n";

    /// A driver for files that start like [`TEXT`], with one format of its own.
    struct TestDriver;

    impl Driver for TestDriver {
        fn id(&self) -> &str {
            "test"
        }

        fn version(&self) -> &str {
            "1"
        }

        fn capabilities(&self) -> &[Capability] {
            &[
                Capability::Decode,
                Capability::ExportFormats,
                Capability::Render,
            ]
        }

        fn decode(
            &self,
            sources: &[Source],
            _: &[Setting],
            output: &mut dyn DatasetSink,
            _: &Arc<dyn HostServices>,
        ) -> Result<(), DriverError> {
            if !sources[0].bytes.starts_with(TEXT) {
                return Err(DriverError::Unsupported);
            }
            output.warning("the logger memory is full");
            output.channels(&[ChannelInfo {
                id: 1,
                label: "Temp".to_owned(),
                quantity: None,
                unit: Some("1".to_owned()),
                position_m: None,
            }]);
            output.samples(
                0,
                &[0, 3_600_000_000],
                &[ColumnData {
                    channel: 1,
                    values: vec![1.5, 2.0],
                    quality_flags: vec![QualityFlag::Ok; 2],
                }],
            )
        }

        fn export_formats(
            &self,
            _: &[Source],
            _: &Arc<dyn HostServices>,
        ) -> Result<Vec<ExportFormat>, DriverError> {
            Ok(vec![ExportFormat {
                id: "own".to_owned(),
                label: "Its own".to_owned(),
                file_extension: "../out".to_owned(),
            }])
        }

        fn render(
            &self,
            _: &str,
            sources: &[Source],
            _: &[Setting],
            _: &Arc<dyn HostServices>,
        ) -> Result<Vec<u8>, DriverError> {
            Ok(sources[0].bytes.to_vec())
        }
    }

    fn readers() -> Vec<Reader> {
        vec![Reader {
            driver: Arc::new(TestDriver),
            file_types: vec!["dat".to_owned()],
            text_file_types: vec!["csv".to_owned()],
        }]
    }

    fn own() -> ExportSettings {
        ExportSettings::Driver {
            driver: "test".to_owned(),
            format: "own".to_owned(),
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("ols-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("in")).unwrap();
        fs::create_dir_all(folder.join("out")).unwrap();
        folder
    }

    #[test]
    fn a_batch_reports_each_file_and_replaces_nothing() {
        let folder = scratch("batch");
        let inputs = [
            folder.join("in/a.dat"),
            folder.join("in/broken.dat"),
            folder.join("in/c.dat"),
        ];
        fs::write(&inputs[0], TEXT).unwrap();
        fs::write(&inputs[1], b"nothing").unwrap();
        fs::write(&inputs[2], TEXT).unwrap();
        fs::write(folder.join("out/c.csv"), "kept").unwrap();

        let mut seen = Vec::new();
        let done = batch(
            &inputs,
            &folder.join("out"),
            &[],
            &readers(),
            &ExportSettings::default(),
            &AtomicBool::new(false),
            |done, total, _| seen.push((done, total)),
        );
        assert_eq!(seen, [(1, 3), (2, 3), (3, 3)]);
        assert!(done[0].result.is_ok());
        assert!(done[0].warning.is_some());
        assert!(matches!(done[1].result, Err(EngineError::NoReader)));
        assert!(matches!(done[2].result, Err(EngineError::Exists(_))));
        assert_eq!(fs::read(folder.join("out/c.csv")).unwrap(), b"kept");
        assert!(folder.join("out/a.csv").is_file());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_cancelled_batch_stops_between_files() {
        let folder = scratch("cancel");
        let inputs = [folder.join("in/a.dat"), folder.join("in/b.dat")];
        for input in &inputs {
            fs::write(input, TEXT).unwrap();
        }
        let cancel = AtomicBool::new(false);
        let done = batch(
            &inputs,
            &folder.join("out"),
            &[],
            &readers(),
            &ExportSettings::default(),
            &cancel,
            |_, _, _| cancel.store(true, Ordering::Relaxed),
        );
        assert_eq!(done.len(), 1);
        assert!(!folder.join("out/b.csv").exists());
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn a_driver_format_is_rendered_by_the_driver() {
        let document = open_bytes("a.dat".to_owned(), TEXT.into(), &[], &readers()).unwrap();
        assert_eq!(export(&document, &own()).unwrap(), [("", TEXT.to_vec())]);
        // Never a path, whatever the driver says.
        assert_eq!(extension(&document, &own()), "out");

        let other = ExportSettings::Driver {
            driver: "another".to_owned(),
            format: "own".to_owned(),
        };
        assert_eq!(extension(&document, &other), "csv");
        assert!(
            export(&document, &other).unwrap()[0]
                .1
                .starts_with(b"time,")
        );
    }

    #[test]
    fn a_folder_stands_for_its_logger_files() {
        let folder = scratch("expand");
        for name in ["b.dat", "a.DAT", "a.csv"] {
            fs::write(folder.join("in").join(name), "x").unwrap();
        }
        let found = expand(&[folder.join("in"), folder.join("in/a.csv")], &readers()).unwrap();
        let names: Vec<_> = found
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a.DAT", "b.dat", "a.csv"]);
        fs::remove_dir_all(&folder).unwrap();
    }
}
