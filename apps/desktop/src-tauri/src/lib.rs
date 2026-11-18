//! The desktop application of jayt (SPEC R17, ADR 0007): the shared front end (`packages/ui`) in a Tauri 2 window, with
//! the Rust core and the serial transport behind a handful of commands.
//!
//! Commands the web view may invoke (the permission manifest in `build.rs` and `capabilities/main.json` list exactly
//! these and `tests/config.rs` proves the three agree):
//!
//! | command      | does                                                                                          |
//! |--------------|-----------------------------------------------------------------------------------------------|
//! | `list_ports` | the serial ports with their classification; opens nothing                                     |
//! | `identify`   | the FTX-1 identity reads on an offered port (read allowlist only), progress on a channel       |
//! | `read`       | an image from an FTX-1 or the FT-3185 clone receive (read-path gates only), progress on a channel; optional capture, saved where the user chooses |
//! | `open_file`  | the native "open" dialog; returns the chosen file's name and bytes                             |
//! | `save_file`  | the native "save" dialog for bytes the front end hands over; returns whether the user saved   |
//! | `choose_backup_dir` | the native "choose a folder" dialog for the backups of a write; returns the folder (or none) |
//! | `write_plan` | the native "open" dialog for the image to write, then the dry run of `jayt write`: the plan and a single-use plan id; opens no port |
//! | `write`      | a plan id and the typed confirmation; the live flow of `jayt write --live` for a radio of `LIVE_WRITE_RADIOS`, any other refused ("live writes are not enabled in this build") before any port is opened |
//!
//! **Live writes to a real radio follow the comms library**, as for `jayt write`. This crate has no switch for them:
//! `write` asks the [`commands::Radios`] whether a write of the image's radio may run (default: the core's
//! `live_writes_allowed`, i.e. `LIVE_WRITE_RADIOS`; only the scripted radios of the test builds override it), and
//! `jayt-serial` asks the same list again before it opens a port. Nothing in this crate builds a write machine (they come
//! from `jayt_serial::live`). See docs/SAFETY.md, "The desktop application".
//!
//! The web view never names a file path: open and save go through the native dialogs, called from Rust, and the capture
//! of a read is saved to a place the user picks in a dialog. Opening a port needs a name from the current, classified
//! port list. The application does nothing at start-up: it opens no port and sends nothing until the user presses a button.

pub mod commands;
#[cfg(not(all(feature = "e2e", feature = "integration")))]
mod dialogs;
/// Test hook of the end-to-end tests: compiled with `integration`, used (instead of `dialogs` and `SerialRadios`) only
/// when `e2e` is on as well.
#[cfg(feature = "integration")]
pub mod e2e_hook;
#[cfg(all(feature = "e2e", feature = "integration"))]
use e2e_hook as dialogs;

use std::path::PathBuf;
use std::sync::Arc;

use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::ipc::Channel;
use tauri::{AppHandle, Runtime, State};

#[cfg(not(all(feature = "e2e", feature = "integration")))]
use commands::SerialRadios;
use commands::{
    IdentifyArgs, IdentifyOutcome, ProgressEvent, ReadArgs, ReadOutcome, Service, WriteArgs,
    WriteOutcome, WritePlan, WritePlanArgs,
};

/// The largest file `open_file` hands to the web view: codeplug images are a few megabytes.
const MAX_OPEN_BYTES: u64 = 64 * 1024 * 1024;

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

/// A blocking piece of work (a serial exchange, a native dialog) off the async runtime's threads.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| format!("the operation stopped unexpectedly: {e}"))?
}

#[tauri::command]
async fn list_ports(service: State<'_, Arc<Service>>) -> Result<Vec<Value>, String> {
    let service = service.inner().clone();
    blocking(move || service.list_ports().map_err(|e| e.to_string())).await
}

#[tauri::command]
async fn identify(
    service: State<'_, Arc<Service>>,
    request: IdentifyArgs,
    on_progress: Channel<ProgressEvent>,
) -> Result<IdentifyOutcome, String> {
    let service = service.inner().clone();
    blocking(move || {
        service
            .identify(&request, &mut |p| {
                let _ = on_progress.send(p);
            })
            .map_err(|e| e.to_string())
    })
    .await
}

#[tauri::command]
async fn read<R: Runtime>(
    app: AppHandle<R>,
    service: State<'_, Arc<Service>>,
    request: ReadArgs,
    on_progress: Channel<ProgressEvent>,
) -> Result<ReadOutcome, String> {
    let service = service.inner().clone();
    let mut outcome = blocking({
        let request = request.clone();
        move || {
            service
                .read(&request, &mut |p| {
                    let _ = on_progress.send(p);
                })
                .map_err(|e| e.to_string())
        }
    })
    .await?;
    // the capture is saved where the user says (also for a read that failed: that is when it is most useful)
    if let Some(doc) = outcome.capture.take() {
        let radio = request.radio.clone();
        let text = serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?;
        let path = save_with_dialog(&app, format!("{radio}-read-capture.json"), text).await?;
        outcome.capture_path = path.map(|p| p.display().to_string());
    }
    Ok(outcome)
}

/// `write_plan`: the image to write is picked in the native dialog (the web view never names a path); the dry run of
/// `jayt write` follows. Opens no port, sends nothing. `None` when the user cancels the dialog.
#[tauri::command]
async fn write_plan<R: Runtime>(
    app: AppHandle<R>,
    service: State<'_, Arc<Service>>,
    request: WritePlanArgs,
) -> Result<Option<WritePlan>, String> {
    let service = service.inner().clone();
    blocking(move || {
        let Some(path) = dialogs::pick_file(&app, Some("Choose the radio image to write".into()))?
        else {
            return Ok(None);
        };
        let size = std::fs::metadata(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .len();
        if size > MAX_OPEN_BYTES {
            return Err(format!(
                "{} is {size} bytes; the largest file this application opens is {MAX_OPEN_BYTES}",
                path.display()
            ));
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let name = path
            .file_name()
            .map_or_else(|| "file".to_owned(), |n| n.to_string_lossy().into_owned());
        service
            .write_plan(&request, &name, bytes)
            .map(Some)
            .map_err(|e| e.to_string())
    })
    .await
}

/// `choose_backup_dir`: the folder for the backups of a write, picked in the native dialog; it must exist and accept a new
/// file. Returns it as text, or `None` when the user cancels.
#[tauri::command]
async fn choose_backup_dir<R: Runtime>(
    app: AppHandle<R>,
    service: State<'_, Arc<Service>>,
) -> Result<Option<String>, String> {
    let service = service.inner().clone();
    blocking(move || {
        let Some(dir) = dialogs::pick_folder(&app, "Choose the folder for the backups")? else {
            return Ok(None);
        };
        service
            .set_backup_dir(&dir)
            .map(Some)
            .map_err(|e| e.to_string())
    })
    .await
}

/// `write`: a plan id and the typed confirmation. In this build it ends at the refusal "live writes are not enabled in
/// this build" on every real port, before any port is opened.
#[tauri::command]
async fn write(
    service: State<'_, Arc<Service>>,
    request: WriteArgs,
    on_progress: Channel<ProgressEvent>,
) -> Result<WriteOutcome, String> {
    let service = service.inner().clone();
    blocking(move || {
        service
            .write(&request, &mut |p| {
                let _ = on_progress.send(p);
            })
            .map_err(|e| e.to_string())
    })
    .await
}

/// What `open_file` returns.
#[derive(Debug, Serialize)]
struct OpenedFile {
    /// The file name without its directory.
    name: String,
    data_base64: String,
}

/// What the front end hands to `save_file`.
#[derive(Debug, Deserialize)]
struct SaveRequest {
    suggested_name: String,
    data_base64: String,
}

/// The title of the open dialog is the only thing the front end may say about it; the format is found by content.
#[derive(Debug, Deserialize)]
struct OpenRequest {
    #[serde(default)]
    title: Option<String>,
}

#[tauri::command]
async fn open_file<R: Runtime>(
    app: AppHandle<R>,
    request: OpenRequest,
) -> Result<Option<OpenedFile>, String> {
    blocking(move || {
        let Some(path) = dialogs::pick_file(&app, request.title)? else {
            return Ok(None);
        };
        let size = std::fs::metadata(&path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .len();
        if size > MAX_OPEN_BYTES {
            return Err(format!(
                "{} is {size} bytes; the largest file this application opens is {MAX_OPEN_BYTES}",
                path.display()
            ));
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let name = path
            .file_name()
            .map_or_else(|| "file".to_owned(), |n| n.to_string_lossy().into_owned());
        Ok(Some(OpenedFile {
            name,
            data_base64: b64().encode(bytes),
        }))
    })
    .await
}

/// Ask where to save, write the bytes there; `None` when the user cancels.
async fn save_with_dialog<R: Runtime>(
    app: &AppHandle<R>,
    suggested_name: String,
    bytes: Vec<u8>,
) -> Result<Option<PathBuf>, String> {
    let app = app.clone();
    blocking(move || {
        let Some(path) = dialogs::pick_save(&app, &suggested_name)? else {
            return Ok(None);
        };
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(Some(path))
    })
    .await
}

#[tauri::command]
async fn save_file<R: Runtime>(app: AppHandle<R>, request: SaveRequest) -> Result<bool, String> {
    let bytes = b64()
        .decode(request.data_base64)
        .map_err(|e| format!("the data to save is not valid base64: {e}"))?;
    Ok(save_with_dialog(&app, request.suggested_name, bytes)
        .await?
        .is_some())
}

/// The commands' service: the serial radio, the only one in a release build; the scripted radio of the tests does not
/// exist outside test builds.
#[cfg(not(all(feature = "e2e", feature = "integration")))]
fn app_service() -> Service {
    Service::new(Box::new(SerialRadios))
}

/// The end-to-end build (`e2e` and `integration`): the scripted radio over the conformance transcript, no real port.
#[cfg(all(feature = "e2e", feature = "integration"))]
fn app_service() -> Service {
    e2e_hook::service().expect("the end-to-end test service")
}

/// The WebDriver plugin of the desktop end-to-end tests; the `e2e` feature only.
#[cfg(feature = "e2e")]
fn with_e2e_plugin(builder: tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry> {
    builder.plugin(tauri_plugin_wdio_webdriver::init())
}

#[cfg(not(feature = "e2e"))]
fn with_e2e_plugin(builder: tauri::Builder<tauri::Wry>) -> tauri::Builder<tauri::Wry> {
    builder
}

/// Start the application.
pub fn run() {
    with_e2e_plugin(tauri::Builder::default())
        .plugin(tauri_plugin_dialog::init())
        .manage(Arc::new(app_service()))
        .invoke_handler(tauri::generate_handler![
            list_ports,
            identify,
            read,
            open_file,
            save_file,
            choose_backup_dir,
            write_plan,
            write
        ])
        .run(tauri::generate_context!())
        .expect("error while running the jayt desktop application");
}
