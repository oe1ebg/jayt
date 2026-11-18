//! The test hook of the desktop end-to-end tests (WebDriver, SPEC R22). Compiled only with the `integration` feature and
//! used by the application only with `e2e` **and** `integration` together; a release build contains none of it.
//!
//! The hook replaces everything that would reach outside the process:
//!
//! - the radio is [`E2eRadios`]: the scripted radio fed from the conformance read transcript `ftx1_read_ok`, one made-up
//!   FTX-1 port, no real port function. Live writes stay refused: `writes_enabled` is `false` for every radio and the
//!   write entry refuses, whatever `LIVE_WRITE_RADIOS` says, so no real port can be opened by the write flow either.
//! - the native dialogs are replaced by fixed answers: "open" returns the synthetic FTX-1 fixture
//!   `conformance/files/synthetic_ftx1_image_basic.bin` (an FTX-1 radio image, the one kind of file the write flow takes),
//!   "choose a folder" and "save" use a scratch directory the
//!   application chooses. The web view supplies no path; a path outside `conformance/` is rejected ([`restricted`]).

use std::path::{Path, PathBuf};

use jayt_core::ports::PortInfo;
use jayt_core::protocol::session::{Backup, Progress};
use jayt_serial::live::{LiveError, Request, Run};
use jayt_serial::transcript::Transcript;
use jayt_serial::{ClassifiedPort, Link, Radio, ScriptedTransport};
use tauri::{AppHandle, Runtime};

use crate::commands::{Radios, ScriptedRadios, Service};

/// The one port the scripted FTX-1 answers on; it is not a real device name.
pub const PORT: &str = "/dev/cu.jayt-e2e-fake";
/// The fixture `open_file` and the file pick of `write_plan` return, relative to `conformance/`.
pub const FIXTURE: &str = "files/synthetic_ftx1_image_basic.bin";
/// The read transcript the scripted radio plays, relative to `conformance/`.
pub const TRANSCRIPT: &str = "protocol/ftx1_read_ok.transcript.json";

fn conformance_root() -> Result<PathBuf, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../conformance");
    root.canonicalize()
        .map_err(|e| format!("{}: {e}", root.display()))
}

/// `path` as an absolute path when it is inside `conformance/`; any other path (also one that gets out by `..` or a link)
/// is an error.
pub fn restricted(path: &Path) -> Result<PathBuf, String> {
    let root = conformance_root()?;
    let full = path
        .canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if full.starts_with(&root) {
        Ok(full)
    } else {
        Err(format!(
            "{} is outside the conformance directory; the test build opens nothing else",
            path.display()
        ))
    }
}

/// The fixture of the "open" dialog.
pub fn fixture_path() -> Result<PathBuf, String> {
    restricted(&conformance_root()?.join(FIXTURE))
}

/// The directory of the application's own scratch files (saved exports, backups). Created on demand.
pub fn scratch_dir() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join(format!("jayt-e2e-{}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    Ok(dir)
}

/// Where `save_file` writes: the scratch directory, under the last component of the suggested name only.
pub fn save_target(suggested_name: &str) -> Result<PathBuf, String> {
    let name = suggested_name
        .rsplit(['/', '\\'])
        .next()
        .filter(|n| !n.is_empty() && *n != "." && *n != "..")
        .unwrap_or("export");
    Ok(scratch_dir()?.join(name))
}

/// The scripted radio of the end-to-end build: the transcript `ftx1_read_ok` on [`PORT`], and no live writes.
pub struct E2eRadios {
    inner: ScriptedRadios,
}

impl E2eRadios {
    pub fn new() -> Result<E2eRadios, String> {
        let path = restricted(&conformance_root()?.join(TRANSCRIPT))?;
        let transcript =
            Transcript::from_file(&path, false).map_err(|e| format!("{TRANSCRIPT}: {e:?}"))?;
        let link = Link::for_radio(Radio::Ftx1)
            .map_err(|e| format!("no link description for the FTX-1: {e}"))?;
        let port = PortInfo {
            name: PORT.into(),
            kind: "usb",
            vid: Some(link.vid),
            pid: Some(link.pid),
            manufacturer: None,
            product: None,
            interface: None,
            radios: vec![],
        };
        Ok(E2eRadios {
            inner: ScriptedRadios::new(vec![port], move |p| {
                (p == PORT).then(|| ScriptedTransport::from_transcript(&transcript))
            }),
        })
    }

    /// The names of the ports that were opened, in order (only ever [`PORT`]).
    pub fn opened(&self) -> Vec<String> {
        self.inner.opened()
    }
}

impl Radios for E2eRadios {
    fn ports(&self) -> Result<Vec<ClassifiedPort>, String> {
        self.inner.ports()
    }

    fn run(
        &self,
        request: &Request,
        port: &str,
        progress: &mut dyn FnMut(&Progress),
    ) -> Result<Run, LiveError> {
        self.inner.run(request, port, progress)
    }

    /// Never: the scripted radio says yes to a write, the end-to-end build must not.
    fn writes_enabled(&self, _radio: Radio) -> bool {
        false
    }

    fn run_write(
        &self,
        _request: &Request,
        _port: &str,
        _save_backup: &mut dyn FnMut(&Backup) -> Result<(), String>,
        _progress: &mut dyn FnMut(&Progress),
    ) -> Result<Run, LiveError> {
        Err(LiveError::WritesNotEnabled)
    }
}

/// The `Service` of the end-to-end build.
pub fn service() -> Result<Service, String> {
    Ok(Service::new(Box::new(E2eRadios::new()?)))
}

// ---- the replacements of the native dialogs (same signatures as `dialogs.rs`) ------------------------------------

/// "Open": the fixture, whatever the title.
pub fn pick_file<R: Runtime>(
    _app: &AppHandle<R>,
    _title: Option<String>,
) -> Result<Option<PathBuf>, String> {
    fixture_path().map(Some)
}

/// "Choose a folder": the scratch directory.
pub fn pick_folder<R: Runtime>(
    _app: &AppHandle<R>,
    _title: &str,
) -> Result<Option<PathBuf>, String> {
    scratch_dir().map(Some)
}

/// "Save": a file in the scratch directory.
pub fn pick_save<R: Runtime>(
    _app: &AppHandle<R>,
    suggested_name: &str,
) -> Result<Option<PathBuf>, String> {
    save_target(suggested_name).map(Some)
}
