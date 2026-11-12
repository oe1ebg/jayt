//! The subcommands that talk to a radio or read a capture: `ports`, `identify`, `read`, `write` (dry run; the live
//! flow runs on the simulated transport only, see `write.rs`), and `capture decode` (R11, R12; docs/SAFETY.md
//! "The read path of the command-line tool").
//!
//! Gating, in the order the code checks it:
//!
//! 1. Every live command needs an explicit `--port`; nothing here lists ports and picks one.
//! 2. The flags are the only way to open an opt-in. No environment variable and no file is read, and nothing here can
//!    change a list: the machines are built on read-path gates of the embedded dictionary (`jayt-serial::live`).
//! 3. Everything that can be refused is refused before the port is opened: unknown flags, an output that already
//!    exists (unless `--force`), the image to a terminal, `--json` mixed with an image on stdout.
//! 4. `write` plans and gates a write without a port (the dry run, the default). A live write needs `--live`, the
//!    backup directory and the typed confirmation; then [`live_writes_enabled`] (jayt-core's `LIVE_WRITE_RADIOS`) and
//!    [`port_for_write`] decide whether the real port is opened for the live flow.

mod write;
pub use write::{backup_dir_usable, model_name, write, WriteArgs};

use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;

use jayt_core::protocol::session::{Backup, BaudMode, Progress, ReadPlan};
use jayt_serial::identity;
use jayt_serial::live::{self, LiveError, ReadRequest, Request, Run};
use jayt_serial::transcript::Transcript;
use jayt_serial::{
    decode_document_with, ClassifiedPort, Link, PortClass, PortInfo, Radio, Verdict,
};
use serde_json::{json, Value};

use crate::progress::ProgressLine;
use crate::{FAILED, NOT_IMPLEMENTED, OK, REFUSED, WRITTEN_DIFFERENT};

/// Where the bytes of a live command come from.
pub enum Backend {
    /// The serial port named by `--port`, the ports the operating system lists.
    Serial,
    /// Test builds only: the radio of a transcript, played by the scripted transport. The variant does not exist in a
    /// release build (see the `not(feature = "integration")` test in `tests/no_test_hook.rs`).
    #[cfg(any(test, feature = "integration"))]
    Script(std::path::PathBuf),
    /// Test builds only: as `Script`, with a second transcript for the clone receive that precedes an FT-3185 write
    /// (every request but a write plays `backup`).
    #[cfg(any(test, feature = "integration"))]
    ScriptPair {
        write: std::path::PathBuf,
        backup: std::path::PathBuf,
    },
    /// Unit tests only: a radio that must never be reached. Using it panics, which proves a refusal came first.
    #[cfg(test)]
    Forbidden,
    /// Unit tests only: a serial backend whose live writes are off (as for a radio not in `LIVE_WRITE_RADIOS`), so the
    /// not-enabled refusal stays tested now that every real radio is enabled. Reaching the radio panics.
    #[cfg(test)]
    Refusing,
    /// Test builds only: a made-up list of ports, each with the transcript its radio plays. A port without a
    /// transcript must never be opened: opening it is an error the tests look for.
    #[cfg(any(test, feature = "integration"))]
    FakePorts(Vec<FakePort>),
}

/// A port of the test-only port list.
#[cfg(any(test, feature = "integration"))]
pub struct FakePort {
    pub info: PortInfo,
    pub transcript: Option<std::path::PathBuf>,
}

#[cfg(any(test, feature = "integration"))]
impl Backend {
    /// Load the test-only port list: a JSON array of `{name, vid, pid, interface, manufacturer, product, transcript}`
    /// (`vid` and `pid` as hex text; everything but `name` is optional).
    pub fn fake_ports(path: &Path) -> Result<Backend, String> {
        let text = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let doc: Value = serde_json::from_slice(&text).map_err(|e| e.to_string())?;
        let items = doc.as_array().ok_or("the port list is not an array")?;
        let hex = |v: &Value, k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .and_then(|t| u16::from_str_radix(t, 16).ok())
        };
        let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let mut fakes = Vec::new();
        for v in items {
            let name = text(v, "name").ok_or("a port has no name")?;
            let (vid, pid) = (hex(v, "vid"), hex(v, "pid"));
            fakes.push(FakePort {
                info: PortInfo {
                    name,
                    kind: if vid.is_some() { "usb" } else { "unknown" },
                    vid,
                    pid,
                    manufacturer: text(v, "manufacturer"),
                    product: text(v, "product"),
                    interface: v
                        .get("interface")
                        .and_then(Value::as_u64)
                        .and_then(|n| u8::try_from(n).ok()),
                    radios: vec![],
                },
                transcript: text(v, "transcript").map(std::path::PathBuf::from),
            });
        }
        Ok(Backend::FakePorts(fakes))
    }
}

fn run_request(backend: &Backend, request: &Request, port: &str) -> Result<Run, LiveError> {
    run_request_with(backend, request, port, &mut |_| {})
}

fn run_request_with(
    backend: &Backend,
    request: &Request,
    port: &str,
    progress: &mut dyn FnMut(&Progress),
) -> Result<Run, LiveError> {
    let mut no_backup = |_: &Backup| Err("this operation stores no backup".to_owned());
    run_with_sink(backend, request, port, &mut no_backup, progress)
}

/// Run `request` on the backend. `save_backup` stores the backup of a write (the FTX-1 write hands its backup over
/// before its first write frame). On the serial backend `jayt-serial` refuses a write of a radio that is not in
/// `LIVE_WRITE_RADIOS` before the port is opened (and `write` stops earlier, at [`live_writes_enabled`]).
fn run_with_sink(
    backend: &Backend,
    request: &Request,
    port: &str,
    save_backup: &mut dyn FnMut(&Backup) -> Result<(), String>,
    progress: &mut dyn FnMut(&Progress),
) -> Result<Run, LiveError> {
    match backend {
        Backend::Serial => live::run_on_port_with_sink(request, port, save_backup, progress),
        #[cfg(any(test, feature = "integration"))]
        Backend::Script(path) => play(request, path, save_backup, progress),
        #[cfg(any(test, feature = "integration"))]
        Backend::ScriptPair { write, backup } => {
            let path = if matches!(request, Request::Write(_)) {
                write
            } else {
                backup
            };
            play(request, path, save_backup, progress)
        }
        #[cfg(test)]
        Backend::Forbidden | Backend::Refusing => panic!("TEST-ONLY: the radio was reached"),
        #[cfg(any(test, feature = "integration"))]
        Backend::FakePorts(fakes) => match fakes.iter().find(|f| f.info.name == port) {
            Some(FakePort {
                transcript: Some(path),
                ..
            }) => play(request, path, save_backup, progress),
            _ => Err(LiveError::Request(format!(
                "TEST-ONLY: the port {port} was opened"
            ))),
        },
    }
}

/// Whether a live write of `radio` may reach this backend. On the serial backend that is the policy of jayt-core,
/// `LIVE_WRITE_RADIOS` (AGENTS.md "Radio safety", docs/SAFETY.md "Before the first live write"): today the FT-3185 and
/// the FTX-1. The driver and the port-opening entry of `jayt-serial` ask the same policy on their own. The simulated
/// backends of the test builds say yes; the `Refusing` backend of the unit tests says no.
pub(crate) fn live_writes_enabled(backend: &Backend, radio: Radio) -> bool {
    match backend {
        Backend::Serial => jayt_core::protocol::live_writes_allowed(Some(radio)),
        #[cfg(any(test, feature = "integration"))]
        Backend::Script(_) | Backend::ScriptPair { .. } | Backend::FakePorts(_) => true,
        #[cfg(test)]
        Backend::Forbidden => true,
        #[cfg(test)]
        Backend::Refusing => false,
    }
}

/// A live write goes only to a port the operating system lists now and the classification offers (class `candidate` or
/// `interface_unknown`), and, where the classification knows the port's radio, to a port of the image's radio. Listing
/// opens nothing; this comes before the first open. The made-up port lists of the test builds are only checked for the
/// name (their ports carry no USB ids); the script backends have no list and pass.
pub(crate) fn port_for_write(backend: &Backend, port: &str, radio: Radio) -> Result<(), String> {
    match backend {
        Backend::Serial => {
            let list = jayt_serial::list_classified()
                .map_err(|e| format!("the ports could not be listed: {e}"))?;
            check_port_for_write(&list, port, radio)
        }
        #[cfg(any(test, feature = "integration"))]
        Backend::FakePorts(fakes) => match fakes.iter().any(|f| f.info.name == port) {
            true => Ok(()),
            false => Err(NOT_LISTED.to_owned()),
        },
        #[cfg(any(test, feature = "integration"))]
        Backend::Script(_) | Backend::ScriptPair { .. } => Ok(()),
        #[cfg(test)]
        Backend::Forbidden | Backend::Refusing => Ok(()),
    }
}

const NOT_LISTED: &str =
    "the port is not in the list of this computer's serial ports (see `jayt ports`); nothing was opened or sent";

/// The verdict of [`port_for_write`] on a classified port list.
pub(crate) fn check_port_for_write(
    list: &[ClassifiedPort],
    port: &str,
    radio: Radio,
) -> Result<(), String> {
    match list.iter().find(|c| c.port.name == port) {
        Some(c) if c.class.is_offered() => match c.radio {
            Some(r) if r != radio => Err(format!(
                "the port is a port of the {}, not of the {}; nothing was opened or sent",
                model_name(r),
                model_name(radio)
            )),
            _ => Ok(()),
        },
        Some(_) => Err(
            "the port is not a programming port of a radio (see `jayt ports --all`); nothing was opened or sent"
                .to_owned(),
        ),
        None => Err(NOT_LISTED.to_owned()),
    }
}

#[cfg(any(test, feature = "integration"))]
fn play(
    request: &Request,
    path: &Path,
    save_backup: &mut dyn FnMut(&Backup) -> Result<(), String>,
    progress: &mut dyn FnMut(&Progress),
) -> Result<Run, LiveError> {
    use std::time::Duration;
    let t = Transcript::from_file(path, false).map_err(|e| LiveError::Request(e.to_string()))?;
    let mut request = request.clone();
    if let Request::Write(w) = &mut request {
        // a replay sends the frames of the recording: the block keys and the two machine settings it was made with
        w.keys = live::KeyPlan::Fixed(t.recorded_write_keys());
        if let Some(v) = t
            .doc
            .pointer("/host/args/backup_ve0")
            .and_then(Value::as_str)
        {
            w.backup_ve0 = Some(v.to_owned());
        }
        if let Some(s) = t
            .doc
            .pointer("/host/args/restart_limit")
            .and_then(Value::as_f64)
        {
            w.restart_limit = Some(Duration::from_secs_f64(s));
        }
    }
    let mut transport = jayt_serial::ScriptedTransport::from_transcript(&t);
    live::run_on_with_sink(&request, &mut transport, save_backup, progress)
}

// ---- ports ---------------------------------------------------------------------------------------------------------

/// The ports of this computer with the verdict of `jayt_serial::classify`. Opens nothing.
fn classified_ports(backend: &Backend) -> Result<Vec<ClassifiedPort>, jayt_serial::TransportError> {
    match backend {
        #[cfg(any(test, feature = "integration"))]
        Backend::FakePorts(fakes) => {
            let links: Vec<Link> = Radio::ALL
                .into_iter()
                .filter_map(|r| Link::for_radio(r).ok())
                .collect();
            Ok(jayt_serial::classify(
                fakes.iter().map(|f| f.info.clone()).collect(),
                &links,
            ))
        }
        _ => jayt_serial::list_classified(),
    }
}

fn usb_ids(p: &PortInfo) -> Option<String> {
    match (p.vid, p.pid) {
        (Some(v), Some(i)) => Some(format!("{v:04x}:{i:04x}")),
        _ => None,
    }
}

/// `Maker Product, 10c4:ea70` as far as known.
fn usb_text(p: &PortInfo) -> String {
    [Some(p.description()).filter(|d| !d.is_empty()), usb_ids(p)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ")
}

fn port_json(c: &ClassifiedPort) -> Value {
    let p = &c.port;
    json!({
        "name": p.name,
        "class": c.class.key(),
        "offered": c.class.is_offered(),
        "reason": c.reason,
        "radio": c.radio.map(Radio::key),
        "radio_name": c.radio_name,
        "role": c.role,
        "kind": p.kind,
        "vid": p.vid.map(|v| format!("{v:04x}")),
        "pid": p.pid.map(|v| format!("{v:04x}")),
        "interface": p.interface,
        "manufacturer": p.manufacturer,
        "product": p.product,
        "radios": p.radios,
    })
}

/// `jayt ports [--all]`: the ports that can be a radio's programming port (class `candidate`, and `interface_unknown`
/// with a note), each with the radio, the port's role and the USB description; `--all` lists every port with its class
/// and a one-line reason. `--json` carries the class of every port. Opens nothing.
pub fn ports(
    all: bool,
    backend: &Backend,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let list = match classified_ports(backend) {
        Ok(l) => l,
        Err(e) => {
            let _ = writeln!(err, "jayt ports: {e}");
            return FAILED;
        }
    };
    if json {
        let ports: Vec<Value> = list.iter().map(port_json).collect();
        let _ = writeln!(out, "{}", json!({ "ports": ports }));
        return OK;
    }
    if all {
        if list.is_empty() {
            let _ = writeln!(out, "no serial ports");
        }
        for c in &list {
            let _ = writeln!(
                out,
                "{}  [{}]  {}",
                c.port.name,
                c.class.key(),
                usb_text(&c.port)
            );
            let _ = writeln!(out, "    {}", c.reason);
        }
        return OK;
    }
    let offered: Vec<&ClassifiedPort> = list.iter().filter(|c| c.class.is_offered()).collect();
    for c in &offered {
        let role = c.role_text().unwrap_or_default();
        let _ = writeln!(out, "{}  {}  ({})", c.port.name, role, usb_text(&c.port));
        if c.class == PortClass::InterfaceUnknown {
            let _ = writeln!(
                out,
                "    note: the USB interface is unknown, so this may be the programming port or not"
            );
        }
    }
    if offered.is_empty() {
        let _ = writeln!(out, "no serial port can be a radio's programming port");
        let _ = writeln!(
            out,
            "  `jayt ports --all` lists every port with the reason it is not offered; check that the radio is on and \
             connected with a data cable, and that the USB driver of its bridge is installed"
        );
    } else if offered.len() < list.len() {
        let _ = writeln!(
            out,
            "{} other port(s) not shown (`jayt ports --all` lists them)",
            list.len() - offered.len()
        );
    }
    OK
}

// ---- shared pieces -------------------------------------------------------------------------------------------------

fn radio_of(text: &str) -> Radio {
    Radio::parse(text).unwrap_or(Radio::Ftx1)
}

fn baud_of(text: Option<&str>, radio: Radio) -> Result<BaudMode, String> {
    match text {
        None => Ok(BaudMode::Default),
        Some(t) => {
            let link = Link::for_radio(radio).map_err(|e| e.to_string())?;
            live::parse_baud(t, &link).map_err(|e| e.to_string())
        }
    }
}

/// Refuse an output file before the port is opened when it already exists (exit 1) and `--force` is not given.
fn check_output(path: &Path, what: &str, force: bool, err: &mut dyn Write) -> Option<u8> {
    if path.exists() && !force {
        let _ = writeln!(
            err,
            "jayt: the {what} {} already exists; use --force to overwrite it",
            path.display()
        );
        return Some(FAILED);
    }
    None
}

/// Create the file; without `force` an existing file is an error.
fn create_file(path: &Path, bytes: &[u8], force: bool) -> std::io::Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true);
    if force {
        opts.create(true).truncate(true);
    } else {
        opts.create_new(true);
    }
    opts.open(path)?.write_all(bytes)
}

/// The details of a run as `key: value` lines.
fn print_details(run: &Run, out: &mut dyn Write) {
    let details = run.outcome().details;
    if let Some(map) = details.as_object() {
        for (k, v) in map {
            let _ = match v {
                Value::String(s) => writeln!(out, "  {k}: {s}"),
                other => writeln!(out, "  {k}: {other}"),
            };
        }
    }
}

/// What the ending of a run needs to know about the command line.
struct Finish<'a> {
    command: &'a str,
    json: bool,
    capture_path: Option<&'a Path>,
    /// Overwrite an existing capture file (`--force`).
    force: bool,
    /// The one-line display of an identified radio (`identify` only): printed first, and the `display` of the JSON.
    display: Option<String>,
    /// More facts of the command (`write`: the plan, the backup file), after the details.
    extra: Vec<(&'static str, Value)>,
}

pub(crate) fn exit_code(run: &Run) -> u8 {
    use jayt_core::protocol::session::Failure;
    use jayt_serial::driver::End;
    match &run.end {
        End::Done(d) if d.status == jayt_core::protocol::session::Status::WrittenDifferent => {
            WRITTEN_DIFFERENT
        }
        End::Done(_) => OK,
        End::Failed(f) => match f.failure {
            Failure::Refused { .. } => REFUSED,
            Failure::Aborted(_) => FAILED,
        },
    }
}

/// Failures before or while the port is in use.
fn live_failure(command: &str, e: &LiveError, err: &mut dyn Write) -> u8 {
    let _ = writeln!(err, "jayt {command}: {e}");
    match e {
        LiveError::Request(_) | LiveError::Gate(_) => NOT_IMPLEMENTED,
        LiveError::WritesNotEnabled => REFUSED,
        _ => FAILED,
    }
}

fn finish(
    f: &Finish<'_>,
    run: &Run,
    image: Option<Value>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let mut code = exit_code(run);
    let mut capture_note = Value::Null;
    if let Some(p) = f.capture_path {
        let doc = run.capture_document();
        let text = serde_json::to_vec_pretty(&doc).unwrap_or_default();
        match create_file(p, &text, f.force) {
            Ok(()) => capture_note = json!(p.display().to_string()),
            Err(e) => {
                let _ = writeln!(err, "jayt {}: capture {}: {e}", f.command, p.display());
                code = code.max(FAILED);
            }
        }
    }
    let outcome = run.outcome();
    if f.json {
        let mut v = json!({
            "command": f.command,
            "radio": run.radio.key(),
            "status": outcome.status,
            "reason": outcome.reason,
            "details": outcome.details,
            "frames": run.capture.events().len(),
            "capture": capture_note,
        });
        if f.command == "identify" {
            v["display"] = json!(f.display);
        }
        for (k, value) in &f.extra {
            v[*k] = value.clone();
        }
        if let Some(i) = image {
            v["image"] = i;
        }
        let _ = writeln!(out, "{v}");
        return code;
    }
    if let Some(d) = &f.display {
        let _ = writeln!(out, "{d}");
    }
    match &outcome.reason {
        None => {
            let _ = writeln!(out, "{}: {}", f.command, outcome.status);
        }
        Some(r) => {
            let _ = writeln!(err, "jayt {}: {} ({r})", f.command, outcome.status);
            if let Some(g) = outcome.details.get("gate").and_then(Value::as_str) {
                let _ = writeln!(err, "  gate: {g}");
            }
        }
    }
    print_details(run, out);
    for (k, value) in &f.extra {
        let _ = match value {
            Value::String(s) => writeln!(out, "  {k}: {s}"),
            Value::Array(items) if items.iter().all(Value::is_string) => {
                let words: Vec<&str> = items.iter().filter_map(Value::as_str).collect();
                if words.len() > 16 {
                    writeln!(
                        out,
                        "  {k}: {}, ... ({} more; --json lists all)",
                        words[..16].join(", "),
                        words.len() - 16
                    )
                } else {
                    writeln!(out, "  {k}: {}", words.join(", "))
                }
            }
            Value::Null => Ok(()),
            other => writeln!(out, "  {k}: {other}"),
        };
    }
    if let Some(i) = image {
        let _ = writeln!(
            out,
            "  image: {} bytes, sha256 {}, {}",
            i["bytes"],
            i["sha256"].as_str().unwrap_or_default(),
            i["container"].as_str().unwrap_or_default()
        );
        let _ = writeln!(out, "  written: {}", i["path"].as_str().unwrap_or_default());
    }
    if let Value::String(p) = &capture_note {
        let _ = writeln!(out, "  capture: {p}");
    }
    code
}

/// The ending of a run as the commands report it (no capture file, no image).
#[cfg(test)]
pub(crate) fn report(
    run: &Run,
    command: &str,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    finish(
        &Finish {
            command,
            json,
            capture_path: None,
            force: false,
            display: None,
            extra: Vec::new(),
        },
        run,
        None,
        out,
        err,
    )
}

// ---- identify ------------------------------------------------------------------------------------------------------

pub struct IdentifyArgs<'a> {
    pub port: &'a str,
    pub baud: Option<&'a str>,
    pub capture: Option<&'a Path>,
    pub force: bool,
}

/// `jayt identify --port P [--baud auto|N] [--capture FILE [--force]]`: the FTX-1 identity reads only (`ID;`, `VE0;`..`VE5;`,
/// A2, A1); every frame passes the read-path gate.
pub fn identify(
    a: &IdentifyArgs<'_>,
    backend: &Backend,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let baud = match baud_of(a.baud, Radio::Ftx1) {
        Ok(b) => b,
        Err(e) => {
            let _ = writeln!(err, "jayt identify: {e}");
            return NOT_IMPLEMENTED;
        }
    };
    if let Some(p) = a.capture {
        if let Some(code) = check_output(p, "capture", a.force, err) {
            return code;
        }
    }
    let request = Request::Identify { baud };
    match run_request(backend, &request, a.port) {
        Ok(run) => finish(
            &Finish {
                command: "identify",
                json,
                capture_path: a.capture,
                force: a.force,
                display: jayt_serial::identity::display_line(
                    Radio::Ftx1,
                    &run.outcome().details,
                    Some(a.port),
                ),
                extra: Vec::new(),
            },
            &run,
            None,
            out,
            err,
        ),
        Err(e) => live_failure("identify", &e, err),
    }
}

// ---- identify without --port ---------------------------------------------------------------------------------------

/// What probing one offered port found.
#[derive(Debug)]
pub enum ProbeResult {
    /// The identity reads completed: the details of the run (`id`, `ve`, `variant`, `model`).
    Identified(Value),
    /// The port is open but the radio did not answer, or answered as another radio, or the run failed.
    NoRadio { reason: String, details: Value },
    /// The port could not be opened.
    CouldNotOpen(String),
    /// Offered but not probed: the radio starts the transfer itself (FT-3185 clone).
    NotProbed(String),
}

#[derive(Debug)]
pub struct Probe {
    pub port: String,
    pub radio: Radio,
    pub role: String,
    pub note: Option<String>,
    pub result: ProbeResult,
}

/// `jayt read ...` for a port: the command that reads the radio found there.
fn read_command(radio: Radio, port: &str) -> String {
    let quoted = if port
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-:\\".contains(c))
    {
        port.to_owned()
    } else {
        format!("\"{port}\"")
    };
    match radio {
        Radio::Ftx1 => format!("jayt read --port {quoted} -o <file>"),
        Radio::Ft3185 => format!("jayt read --radio ft3185 --port {quoted} -o <file>"),
    }
}

/// Probe the offered ports. Only ports of class `candidate` or `interface_unknown` are ever looked at (`not_programming`
/// and `other` ports never reach `open`), and of those only the FTX-1's: `open` runs the identify machine of the read
/// path on the named port. FT-3185 ports are listed with the instruction to start the clone on the radio.
pub fn probe_ports(
    ports: &[ClassifiedPort],
    open: &mut dyn FnMut(&str) -> Result<Run, LiveError>,
) -> Vec<Probe> {
    ports
        .iter()
        .filter(|c| c.class.is_offered())
        .filter_map(|c| {
            let radio = c.radio?;
            let result = match radio {
                Radio::Ft3185 => ProbeResult::NotProbed(format!(
                    "put the radio in clone mode, then `{}`",
                    read_command(radio, &c.port.name)
                )),
                Radio::Ftx1 => match open(&c.port.name) {
                    Ok(run) => {
                        let o = run.outcome();
                        match o.reason {
                            // the identity reads end as completed also when nothing answered: no ID, no radio
                            None if o.details.get("id").is_none_or(Value::is_null) => {
                                ProbeResult::NoRadio {
                                    reason: "no_answer".to_owned(),
                                    details: o.details,
                                }
                            }
                            None => ProbeResult::Identified(o.details),
                            Some(reason) => ProbeResult::NoRadio {
                                reason,
                                details: o.details,
                            },
                        }
                    }
                    Err(e) => ProbeResult::CouldNotOpen(e.to_string()),
                },
            };
            Some(Probe {
                port: c.port.name.clone(),
                radio,
                role: c.role_text().unwrap_or_default(),
                note: (c.class == PortClass::InterfaceUnknown)
                    .then(|| "the USB interface is unknown".to_owned()),
                result,
            })
        })
        .collect()
}

fn ve_text(details: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(map) = details.get("ve").and_then(Value::as_object) {
        for (k, v) in map {
            if let Some(s) = v.as_str() {
                parts.push(format!("VE{k}={s}"));
            }
        }
    }
    parts.join(" ")
}

/// The raw answers: `ID 0840, model AH084M, variant optima, VE0=0113 ...`.
fn raw_text(details: &Value) -> String {
    let get = |k: &str| details.get(k).and_then(Value::as_str);
    let mut parts = Vec::new();
    if let Some(id) = get("id") {
        parts.push(format!("ID {id}"));
    }
    if let Some(m) = get("model") {
        parts.push(format!("model {m}"));
    }
    if let Some(v) = get("variant") {
        parts.push(format!("variant {v}"));
    }
    let ve = ve_text(details);
    if !ve.is_empty() {
        parts.push(ve);
    }
    parts.join(", ")
}

fn no_radio_text(reason: &str, details: &Value) -> String {
    match reason {
        "wrong_radio" => format!(
            "not an FTX-1 (it answered ID with {})",
            details.get("id").and_then(Value::as_str).unwrap_or("?")
        ),
        "no_answer" | "timeout" => "no answer".to_owned(),
        other => format!("no radio ({other})"),
    }
}

/// `jayt identify` without `--port`: probe each offered FTX-1 port with the identity reads of the read path (the read
/// allowlist only), list the FT-3185 ports, and print for each identified radio the `jayt read` command.
pub fn identify_all(
    baud: Option<&str>,
    backend: &Backend,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let baud = match baud_of(baud, Radio::Ftx1) {
        Ok(b) => b,
        Err(e) => {
            let _ = writeln!(err, "jayt identify: {e}");
            return NOT_IMPLEMENTED;
        }
    };
    let list = match classified_ports(backend) {
        Ok(l) => l,
        Err(e) => {
            let _ = writeln!(err, "jayt identify: {e}");
            return FAILED;
        }
    };
    let request = Request::Identify { baud };
    let probes = probe_ports(&list, &mut |port| run_request(backend, &request, port));
    let found = probes
        .iter()
        .filter(|p| matches!(p.result, ProbeResult::Identified(_)))
        .count();
    if json {
        let items: Vec<Value> = probes
            .iter()
            .map(|p| {
                let mut v = json!({
                    "port": p.port,
                    "radio": p.radio.key(),
                    "role": p.role,
                    "note": p.note,
                });
                match &p.result {
                    ProbeResult::Identified(d) => {
                        v["status"] = json!("identified");
                        v["display"] = json!(identity::display_line(p.radio, d, Some(&p.port)));
                        v["details"] = d.clone();
                        v["read_command"] = json!(read_command(p.radio, &p.port));
                    }
                    ProbeResult::NoRadio { reason, details } => {
                        v["status"] = json!("no_radio");
                        v["reason"] = json!(reason);
                        v["details"] = details.clone();
                    }
                    ProbeResult::CouldNotOpen(e) => {
                        v["status"] = json!("could_not_open");
                        v["reason"] = json!(e);
                    }
                    ProbeResult::NotProbed(hint) => {
                        v["status"] = json!("not_probed");
                        v["hint"] = json!(hint);
                        v["read_command"] = json!(read_command(p.radio, &p.port));
                    }
                }
                v
            })
            .collect();
        let _ = writeln!(
            out,
            "{}",
            json!({"command": "identify", "probes": items, "identified": found})
        );
    } else {
        for p in &probes {
            match &p.result {
                ProbeResult::Identified(d) => {
                    let line = identity::display_line(p.radio, d, Some(&p.port));
                    let _ = writeln!(out, "{}", line.unwrap_or_else(|| p.port.clone()));
                    let _ = writeln!(out, "    {}", p.role);
                }
                _ => {
                    let _ = writeln!(out, "{}  {}", p.port, p.role);
                }
            }
            if let Some(n) = &p.note {
                let _ = writeln!(out, "    note: {n}");
            }
            match &p.result {
                ProbeResult::Identified(d) => {
                    let _ = writeln!(out, "    {}", raw_text(d));
                    let _ = writeln!(out, "    read it with: {}", read_command(p.radio, &p.port));
                }
                ProbeResult::NoRadio { reason, details } => {
                    let _ = writeln!(out, "    {}", no_radio_text(reason, details));
                }
                ProbeResult::CouldNotOpen(e) => {
                    let _ = writeln!(out, "    could not open the port: {e}");
                }
                ProbeResult::NotProbed(hint) => {
                    let _ = writeln!(
                        out,
                        "    not probed (the radio starts the transfer): {hint}"
                    );
                }
            }
        }
        if probes.is_empty() {
            let _ = writeln!(out, "no serial port can be a radio's programming port");
            let _ = writeln!(
                out,
                "  `jayt ports --all` lists every port with the reason it is not offered; check that the radio is on \
                 and connected with a data cable, and that the USB driver of its bridge is installed"
            );
        }
    }
    let listed_only = probes
        .iter()
        .any(|p| matches!(p.result, ProbeResult::NotProbed(_)));
    if found > 0 || listed_only {
        OK
    } else {
        FAILED
    }
}

// ---- read ----------------------------------------------------------------------------------------------------------

pub struct ReadArgs<'a> {
    pub port: &'a str,
    pub output: Option<&'a Path>,
    pub radio: &'a str,
    pub plan: Option<&'a str>,
    pub baud: Option<&'a str>,
    pub opt_ins: &'a [String],
    pub ex_keys: &'a [String],
    pub capture: Option<&'a Path>,
    pub force: bool,
    /// Is stdout a terminal? Decided by the caller (a test hook can set it).
    pub stdout_is_terminal: bool,
    /// `--progress`: report how far the read is on stderr.
    pub progress: bool,
    /// Is stderr a terminal (one updating line instead of plain lines)? Decided by the caller.
    pub stderr_is_terminal: bool,
}

/// What the file holds, in the words of the user.
fn container_words(radio: Radio, detected: Option<&jayt_core::Detected>) -> String {
    let what = match radio {
        Radio::Ftx1 => "raw radio image as the radio holds it (not the ADMS-19 or RT Systems container)",
        Radio::Ft3185 => "raw radio image assembled from the clone transfer (not the vendor wire file or an RT Systems container)",
    };
    match detected {
        Some(d) => format!("{what}; jayt detect: {} layout {}", d.format, d.layout),
        None => format!("{what}; jayt detect does not recognise it"),
    }
}

/// `jayt read --port P -o FILE [--radio ftx1|ft3185] [--plan rt|adms|none] [--baud auto|N] [--opt-in KEY]...
/// [--ex KEY]... [--capture FILE] [--force]`.
///
/// FTX-1: the plan `rt` (the default) reads the whole image; `adms` only the regions the ADMS-19 reads; `none` reads
/// no image (identity and the optional reads only; `-o` is not needed). FT-3185: the clone receive. The image file is
/// the radio image itself (see [`container_words`]); it goes to `-o FILE` (an existing file is refused unless
/// `--force`) or, without `-o`, to stdout when that is not a terminal (then every human message goes to stderr). It
/// is written only after the read ended as `completed`.
pub fn read(
    a: &ReadArgs<'_>,
    backend: &Backend,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let radio = radio_of(a.radio);
    let plan = match a.plan {
        None => ReadPlan::Rt,
        Some("adms") => ReadPlan::Adms,
        Some("none") => ReadPlan::None,
        Some(_) => ReadPlan::Rt,
    };
    if radio == Radio::Ft3185 && a.plan.is_some() {
        let _ = writeln!(err, "jayt read: the FT-3185 clone receive has no --plan");
        return NOT_IMPLEMENTED;
    }
    let baud = match baud_of(a.baud, radio) {
        Ok(b) => b,
        Err(e) => {
            let _ = writeln!(err, "jayt read: {e}");
            return NOT_IMPLEMENTED;
        }
    };
    let wants_image = plan != ReadPlan::None;
    let to_stdout = wants_image && a.output.is_none();
    if to_stdout && a.stdout_is_terminal {
        let _ = writeln!(
            err,
            "jayt read: refusing to write the binary image to a terminal; use -o FILE or redirect stdout (jayt read ... > FILE)"
        );
        return NOT_IMPLEMENTED;
    }
    if to_stdout && json {
        let _ = writeln!(
            err,
            "jayt read: --json cannot be combined with the image on stdout; give -o FILE"
        );
        return NOT_IMPLEMENTED;
    }
    let request = Request::Read(ReadRequest {
        radio,
        baud,
        plan,
        ex_keys: a.ex_keys.to_vec(),
        opt_ins: a.opt_ins.iter().cloned().collect::<BTreeSet<_>>(),
    });
    if let Err(e) = request.validate() {
        return live_failure("read", &e, err);
    }
    for (path, what) in [(a.output, "image"), (a.capture, "capture")] {
        if let Some(p) = path {
            if let Some(code) = check_output(p, what, a.force, err) {
                return code;
            }
        }
    }
    // what the person at the radio does while the command waits for the radio (the spec's words, on stderr)
    if radio == Radio::Ft3185 {
        operator_hints(radio, "jayt_read", err);
    }
    let run = if a.progress {
        let started = std::time::Instant::now();
        let mut line = ProgressLine::new(a.stderr_is_terminal);
        let result = run_request_with(backend, &request, a.port, &mut |p| {
            line.update(err, p, started.elapsed());
        });
        line.finish(err);
        result
    } else {
        run_request(backend, &request, a.port)
    };
    let run = match run {
        Ok(r) => r,
        Err(e) => return live_failure("read", &e, err),
    };
    let mut image_note = None;
    let mut write_failed = false;
    let mut stdout_image: Option<&[u8]> = None;
    if let (Some(image), None, true) = (run.image(), a.output, to_stdout) {
        let detected = jayt_core::detect(image).ok();
        stdout_image = Some(image);
        image_note = Some(json!({
            "path": "stdout",
            "bytes": image.len(),
            "sha256": sha256_hex(image),
            "container": container_words(radio, detected.as_ref()),
            "format": detected.as_ref().map(|d| d.format.clone()),
            "layout": detected.as_ref().map(|d| d.layout.clone()),
        }));
    }
    if let (Some(image), Some(path)) = (run.image(), a.output) {
        let detected = jayt_core::detect(image).ok();
        match create_file(path, image, a.force) {
            Ok(()) => {
                image_note = Some(json!({
                    "path": path.display().to_string(),
                    "bytes": image.len(),
                    "sha256": sha256_hex(image),
                    "container": container_words(radio, detected.as_ref()),
                    "format": detected.as_ref().map(|d| d.format.clone()),
                    "layout": detected.as_ref().map(|d| d.layout.clone()),
                }));
            }
            Err(e) => {
                let _ = writeln!(err, "jayt read: {}: {e}", path.display());
                write_failed = true;
            }
        }
    }
    let finish_args = Finish {
        command: "read",
        json,
        capture_path: a.capture,
        force: a.force,
        display: None,
        extra: Vec::new(),
    };
    let mut code = if to_stdout {
        // the image owns stdout: every human message goes to stderr
        let mut messages = Vec::new();
        let code = finish(&finish_args, &run, image_note, &mut messages, err);
        let _ = err.write_all(&messages);
        code
    } else {
        finish(&finish_args, &run, image_note, out, err)
    };
    if let Some(image) = stdout_image {
        if out.write_all(image).and_then(|()| out.flush()).is_err() {
            let _ = writeln!(err, "jayt read: could not write the image to stdout");
            code = code.max(FAILED);
        }
    }
    if write_failed {
        code.max(FAILED)
    } else {
        code
    }
}

/// The operator hints of a sequence of the protocol dictionary, one line each, for the time the command waits for the radio.
pub(crate) fn operator_hints(radio: Radio, sequence: &str, err: &mut dyn Write) {
    if let Ok(spec) = jayt_core::spec::spec() {
        for text in spec.operator_hints(radio.key(), sequence) {
            let _ = writeln!(err, "{text}");
        }
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    jayt_serial::capture::sha256_hex(bytes)
}

/// The image of `--target`: a file whose content is an FT-3185 radio image (found by content, never by name).
fn load_target(path: &Path) -> Result<Vec<u8>, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    match jayt_core::detect(&bytes) {
        Ok(d) if d.format == "ft3185_image" => Ok(bytes),
        Ok(d) => Err(format!(
            "is a {} file; the target of a clone write is the radio image itself (ft3185_image)",
            d.format
        )),
        Err(e) => Err(format!("is not a recognised file ({e})")),
    }
}

// ---- capture decode ------------------------------------------------------------------------------------------------

/// `jayt capture decode FILE`: the frames of a capture or transcript (JSON), with the gate's verdict on every host
/// frame. Exit 1 when a host frame is refused by the gate or admitted under another entry than the file records.
/// pcap and pcapng files are not decoded yet. `target` is the image of an FT-3185 write whose file does not carry it.
pub fn capture_decode(
    file: &Path,
    target: Option<&Path>,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let target_bytes = match target {
        None => None,
        Some(p) => match load_target(p) {
            Ok(b) => Some(b),
            Err(e) => {
                let _ = writeln!(err, "jayt capture decode: --target {}: {e}", p.display());
                return NOT_IMPLEMENTED;
            }
        },
    };
    let bytes = match std::fs::read(file) {
        Ok(b) => b,
        Err(e) => {
            let _ = writeln!(err, "{}: {e}", file.display());
            return FAILED;
        }
    };
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        let _ = writeln!(
            err,
            "jayt capture decode: {} is not a JSON capture or transcript; pcap and pcapng decoding is not implemented yet",
            file.display()
        );
        return NOT_IMPLEMENTED;
    }
    let transcript = match Transcript::from_file(file, true) {
        Ok(t) => t,
        Err(e) => {
            let _ = writeln!(err, "{}: {e}", file.display());
            return FAILED;
        }
    };
    let decoded = match decode_document_with(&transcript, target_bytes.as_deref()) {
        Ok(d) => d,
        Err(e) => {
            let _ = writeln!(err, "{}: {e}", file.display());
            return FAILED;
        }
    };
    let code = if decoded.problems() > 0 { FAILED } else { OK };
    if json {
        let _ = writeln!(out, "{}", decoded.to_json());
        return code;
    }
    let opt = if decoded.opt_ins.is_empty() {
        "none".to_owned()
    } else {
        decoded.opt_ins.join(", ")
    };
    let _ = writeln!(
        out,
        "{}: {} radio, {} path, opt-ins: {opt}, {} events",
        file.display(),
        decoded.radio,
        decoded.path,
        decoded.frames.len()
    );
    for n in &decoded.notes {
        let _ = writeln!(out, "  note: {n}");
    }
    for f in &decoded.frames {
        let dir = if f.host { "host->radio" } else { "radio->host" };
        let at = f.t_ms.map(|t| format!(" t={t:.3}ms")).unwrap_or_default();
        let shown = if f.disconnect {
            "(disconnect)".to_owned()
        } else if let Some(u) = &f.unavailable {
            format!("(bytes unavailable: {u})")
        } else {
            let hex: Vec<String> = f.data.iter().take(24).map(|b| format!("{b:02x}")).collect();
            let more = if f.data.len() > 24 {
                format!(" ... ({} bytes)", f.data.len())
            } else {
                String::new()
            };
            format!(
                "{}{more}  |{}|",
                hex.join(" "),
                jayt_serial::capture::ascii(&f.data[..f.data.len().min(24)])
            )
        };
        let verdict = match &f.verdict {
            Some(Verdict::Admitted(e)) if f.disagrees() => format!(
                "  gate: admitted by {e}, file records {}",
                f.recorded_entry.as_deref().unwrap_or("-")
            ),
            Some(Verdict::Admitted(e)) => format!("  gate: admitted by {e}"),
            Some(Verdict::Refused(r)) => format!("  gate: REFUSED ({r})"),
            Some(Verdict::NotCheckable(r)) => format!("  gate: {r}"),
            None => String::new(),
        };
        let lost = if f.lost { " [write failed]" } else { "" };
        let _ = writeln!(
            out,
            "#{} {dir}{at} {}: {shown}{lost}{verdict}",
            f.index, f.label
        );
    }
    if decoded.problems() > 0 {
        let _ = writeln!(
            err,
            "jayt capture decode: {} host frame(s) refused or admitted under another entry",
            decoded.problems()
        );
    }
    code
}
