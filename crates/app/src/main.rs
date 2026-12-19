//! The desktop application: a thin layer of commands over `engine`.
//!
//! `openloggerstudio [file]`. The interface never sends a path: files are chosen in the
//! system dialogs, opened from here.
//!
//! If `OLS_BENCH_OUTPUT` is set, the interface measures itself, the report is written to
//! that file and the application closes.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod devices;
mod extensions;

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use core_driver::contract::DriverError;
use core_driver::store::ExtensionStore;
use core_model::{ChannelId, Dataset, Quality};
use engine::plot::Plot;
use engine::{Document, EngineError, Setting};
use rfd::AsyncFileDialog;
use tauri::ipc::{Channel, Response};
use tauri::{AppHandle, Manager, State, WebviewWindow};

use api::{
    BatchProgress, BatchSummary, ChannelInfo, DocumentInfo, ExportRequest, Failure, ImportRequest,
    ScreenValue, Startup,
};
use extensions::Extensions;

const BENCH_VARIABLE: &str = "OLS_BENCH_OUTPUT";

struct Session {
    /// The file last chosen, kept to reopen it with other options.
    path: Option<PathBuf>,
    document: Option<Document>,
    plot: Plot,
}

struct App {
    session: Mutex<Session>,
    cancel: AtomicBool,
    started: Instant,
}

impl App {
    /// A panic elsewhere cannot leave the session half written: it is replaced whole.
    fn session(&self) -> MutexGuard<'_, Session> {
        self.session.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Makes a document that comes from no file the current one.
    fn show(&self, document: Document) -> DocumentInfo {
        let plot = Plot::new(&document);
        let info = describe(&document, &plot);
        let mut session = self.session();
        session.path = None;
        session.plot = plot;
        session.document = Some(document);
        info
    }
}

fn failure(message: impl std::fmt::Display) -> Failure {
    Failure {
        message: message.to_string(),
        needs_import_options: false,
    }
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// Lowest, highest and mean of a channel over its values that are not missing.
fn statistics(dataset: &Dataset, id: ChannelId) -> (Option<f64>, Option<f64>, Option<f64>) {
    let values = dataset
        .series
        .iter()
        .flat_map(|series| &series.columns)
        .filter(|column| column.channel == id)
        .flat_map(|column| column.values.iter().zip(&column.flags))
        .filter(|(value, flag)| **flag != Quality::Missing && value.is_finite())
        .map(|(value, _)| *value);
    let (mut min, mut max, mut sum, mut count) = (f64::INFINITY, f64::NEG_INFINITY, 0.0, 0_u32);
    for value in values {
        min = min.min(value);
        max = max.max(value);
        sum += value;
        count = count.saturating_add(1);
    }
    if count == 0 {
        return (None, None, None);
    }
    (Some(min), Some(max), Some(sum / f64::from(count)))
}

fn describe(document: &Document, plot: &Plot) -> DocumentInfo {
    let dataset = &document.dataset;
    let offset = dataset.time_basis.offset_seconds;
    let span = engine::time_span(document);
    let show = |instant| engine::iso_time(instant, offset).ok();
    let (start, end) = plot.span().unwrap_or_default();
    DocumentInfo {
        name: document.name.clone(),
        title: dataset.title.clone(),
        model: dataset.device.model.clone(),
        serial: dataset.device.serial.clone(),
        samples: count(dataset.series.first().map_or(0, |s| s.times.len())),
        events: count(dataset.events.len()),
        first: span.and_then(|(first, _)| show(first)),
        last: span.and_then(|(_, last)| show(last)),
        start,
        end,
        channels: dataset
            .channels
            .iter()
            .map(|channel| {
                let (min, max, mean) = statistics(dataset, channel.id);
                ChannelInfo {
                    label: channel.label.clone(),
                    unit: channel
                        .unit
                        .as_deref()
                        .map_or("", |unit| core_units::display(unit))
                        .to_owned(),
                    min,
                    max,
                    mean,
                }
            })
            .collect(),
        warning: document.warning(),
        formats: api::formats(document),
    }
}

/// Opens `path` and makes it the current document. On failure the previous one stays.
fn load(
    app: &App,
    extensions: &Extensions,
    path: PathBuf,
    options: &[Setting],
) -> Result<DocumentInfo, Failure> {
    app.session().path = Some(path.clone());
    let document =
        engine::open(&path, options, &extensions.readers()).map_err(|error| Failure {
            // The file is the extension's; other options may let it be read.
            needs_import_options: matches!(error, EngineError::Driver(DriverError::InvalidData(_))),
            message: format!("{}: {error}", file_name(&path)),
        })?;
    let plot = Plot::new(&document);
    let info = describe(&document, &plot);
    let mut session = app.session();
    session.plot = plot;
    session.document = Some(document);
    Ok(info)
}
fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn dialog(window: &WebviewWindow) -> AsyncFileDialog {
    AsyncFileDialog::new().set_parent(window)
}

#[tauri::command(async)]
fn startup(app: State<'_, App>, extensions: State<'_, Extensions>) -> Startup {
    let path = env::args_os().nth(1).map(PathBuf::from);
    let bench = env::var_os(BENCH_VARIABLE).is_some();
    let opened = path.map(|path| load(&app, &extensions, path, &[]));
    let (document, failure) = match opened {
        Some(Ok(document)) => (Some(document), None),
        Some(Err(failure)) => (None, Some(failure)),
        None => (None, None),
    };
    Startup {
        document,
        failure,
        bench,
    }
}

/// `None`: the user closed the dialog.
#[tauri::command]
async fn open_dialog(
    window: WebviewWindow,
    app: State<'_, App>,
    extensions: State<'_, Extensions>,
    options: ImportRequest,
) -> Result<Option<DocumentInfo>, Failure> {
    let chosen = data_dialog(&window, &extensions)
        .add_filter("All files", &["*"])
        .pick_file()
        .await;
    match chosen {
        Some(file) => {
            let path = file.path().to_path_buf();
            load(&app, &extensions, path, &options.options()).map(Some)
        }
        None => Ok(None),
    }
}

#[tauri::command(async)]
fn reopen(
    app: State<'_, App>,
    extensions: State<'_, Extensions>,
    options: ImportRequest,
) -> Result<DocumentInfo, Failure> {
    let path = app.session().path.clone();
    let path = path.ok_or_else(|| failure("no file to open"))?;
    load(&app, &extensions, path, &options.options())
}

/// Little-endian `f64`: all the times, then each channel (see `Plot::window`).
#[tauri::command(async)]
fn view(app: State<'_, App>, from: f64, to: f64, points: u32) -> Response {
    // Wider than any screen: the interface cannot ask for the whole series.
    let points = usize::try_from(points.min(20_000)).unwrap_or(0);
    let data = app.session().plot.window(from, to, points);
    Response::new(
        data.into_iter()
            .flat_map(f64::to_le_bytes)
            .collect::<Vec<u8>>(),
    )
}

/// A dialog that shows the files the installed extensions read.
fn data_dialog(window: &WebviewWindow, extensions: &Extensions) -> AsyncFileDialog {
    let types = extensions.file_types();
    if types.is_empty() {
        dialog(window)
    } else {
        dialog(window).add_filter("Data files", &types)
    }
}
/// Writes the open document in a format of the extension that read it, with the
/// options its screen chose. `None`: the dialog was closed.
#[tauri::command]
async fn screen_export(
    window: WebviewWindow,
    app: State<'_, App>,
    format: String,
    options: BTreeMap<String, ScreenValue>,
) -> Result<Option<String>, Failure> {
    let document = app.session().document.clone();
    let document = document.ok_or_else(|| failure("no file is open"))?;
    let options: Vec<Setting> = options
        .into_iter()
        .map(|(id, value)| Setting {
            id,
            value: value.value(),
        })
        .collect();
    let (bytes, extension) = document.render(&format, &options).map_err(failure)?;
    let suggested = PathBuf::from(&document.name).with_extension(&extension);
    let chosen = dialog(&window)
        .add_filter(extension.to_uppercase(), &[&extension])
        .set_file_name(file_name(&suggested))
        .save_file()
        .await;
    let Some(file) = chosen else {
        return Ok(None);
    };
    core_archive::write_new(file.path(), &bytes).map_err(failure)?;
    Ok(Some(file_name(file.path())))
}

/// The names of the files written, or `None` when the user closed the dialog.
#[tauri::command]
async fn export_dialog(
    window: WebviewWindow,
    app: State<'_, App>,
    request: ExportRequest,
) -> Result<Option<Vec<String>>, Failure> {
    let document = app.session().document.clone();
    let document = document.ok_or_else(|| failure("no file is open"))?;
    let settings = request.settings();
    let extension = engine::extension(&document, &settings);
    let suggested = PathBuf::from(&document.name).with_extension(&extension);
    let chosen = dialog(&window)
        .add_filter(extension.to_uppercase(), &[&extension])
        .set_file_name(file_name(&suggested))
        .save_file()
        .await;
    let Some(file) = chosen else {
        return Ok(None);
    };
    let written = engine::export_to(&document, file.path(), &settings).map_err(failure)?;
    Ok(Some(written.iter().map(|path| file_name(path)).collect()))
}

/// Chooses files (or a folder of logger files) and an output folder, then exports.
#[tauri::command]
async fn batch_dialog(
    window: WebviewWindow,
    app: State<'_, App>,
    extensions: State<'_, Extensions>,
    folder: bool,
    request: ExportRequest,
    options: ImportRequest,
    progress: Channel<BatchProgress>,
) -> Result<Option<BatchSummary>, Failure> {
    let inputs = if folder {
        dialog(&window)
            .set_title("Folder of logger files")
            .pick_folder()
            .await
            .map(|chosen| vec![chosen])
    } else {
        data_dialog(&window, &extensions)
            .set_title("Files to export")
            .pick_files()
            .await
    };
    let Some(inputs) = inputs else {
        return Ok(None);
    };
    let Some(output) = dialog(&window)
        .set_title("Folder for the exported files")
        .pick_folder()
        .await
    else {
        return Ok(None);
    };
    let inputs: Vec<PathBuf> = inputs.iter().map(|f| f.path().to_path_buf()).collect();
    let readers = extensions.readers();
    let inputs = engine::expand(&inputs, &readers).map_err(failure)?;
    app.cancel.store(false, Ordering::Relaxed);
    let done = engine::batch(
        &inputs,
        output.path(),
        &options.options(),
        &readers,
        &request.settings(),
        &app.cancel,
        |done, total, item| {
            // The batch goes on even if the interface stopped listening.
            let _ = progress.send(BatchProgress {
                done: count(done),
                total: count(total),
                name: file_name(&item.input),
                error: item.result.as_ref().err().map(ToString::to_string),
                warning: item.warning.clone(),
            });
        },
    );
    let exported = done.iter().filter(|item| item.result.is_ok()).count();
    Ok(Some(BatchSummary {
        total: count(inputs.len()),
        exported: count(exported),
        failed: count(done.len().saturating_sub(exported)),
    }))
}

#[tauri::command]
fn cancel_batch(app: State<'_, App>) {
    app.cancel.store(true, Ordering::Relaxed);
}

/// Milliseconds since the program started.
#[tauri::command]
fn elapsed_ms(app: State<'_, App>) -> f64 {
    app.started.elapsed().as_secs_f64() * 1000.0
}

#[tauri::command]
fn bench_report(handle: AppHandle, text: String) -> Result<(), String> {
    let Some(path) = env::var_os(BENCH_VARIABLE) else {
        return Ok(());
    };
    fs::write(path, text).map_err(|error| error.to_string())?;
    handle.exit(0);
    Ok(())
}

fn main() -> ExitCode {
    let app = App {
        session: Mutex::new(Session {
            path: None,
            document: None,
            plot: Plot::default(),
        }),
        cancel: AtomicBool::new(false),
        started: Instant::now(),
    };
    let result = tauri::Builder::default()
        .manage(app)
        .register_uri_scheme_protocol("olsscreen", |context, _| {
            context.app_handle().state::<Extensions>().screen_response()
        })
        .setup(|handle| {
            let data = handle.path().app_data_dir()?;
            let store = ExtensionStore::new(data.join("extensions"));
            handle.manage(extensions::Extensions::new(store));
            handle.manage(devices::Devices::new(data));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            startup,
            open_dialog,
            reopen,
            view,
            export_dialog,
            screen_export,
            extensions::screens,
            extensions::show_screen,
            devices::screen_command,
            batch_dialog,
            cancel_batch,
            elapsed_ms,
            extensions::extensions,
            extensions::choose_extension,
            extensions::install_extension,
            extensions::remove_extension,
            devices::devices,
            devices::device_status,
            devices::download,
            devices::cancel_download,
            bench_report
        ])
        .run(tauri::generate_context!());
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("openloggerstudio: {error}");
            ExitCode::FAILURE
        }
    }
}
