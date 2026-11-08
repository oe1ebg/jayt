//! The subcommands that talk to a radio or read a capture: `ports`, `identify`, `read`, `write` (refused), and
//! `capture decode` (R11, R12; docs/SAFETY.md "The read path of the command-line tool").
//!
//! Gating, in the order the code checks it:
//!
//! 1. Every live command needs an explicit `--port`; nothing here lists ports and picks one.
//! 2. The flags are the only way to open an opt-in. No environment variable and no file is read, and nothing here can
//!    change a list: the machines are built on read-path gates of the embedded dictionary (`jayt-serial::live`).
//! 3. Everything that can be refused is refused before the port is opened: unknown flags, an output inside a git
//!    working tree, an output that already exists.
//! 4. `write` is declared and refuses; no write machine is built anywhere in this crate.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;

use jayt_core::protocol::session::{BaudMode, ReadPlan};
use jayt_serial::live::{self, LiveError, ReadRequest, Request, Run};
use jayt_serial::transcript::Transcript;
use jayt_serial::{decode_document, Link, Radio, Verdict};
use serde_json::{json, Value};

use crate::{FAILED, NOT_IMPLEMENTED, OK, REFUSED};

/// Where the bytes of a live command come from.
pub enum Backend {
    /// The serial port named by `--port`.
    Serial,
    /// Test builds only: the radio of a transcript, played by the scripted transport. The variant does not exist in a
    /// release build (see the `not(feature = "integration")` test in `tests/no_test_hook.rs`).
    #[cfg(any(test, feature = "integration"))]
    Script(std::path::PathBuf),
}

fn run_request(backend: &Backend, request: &Request, port: &str) -> Result<Run, LiveError> {
    match backend {
        Backend::Serial => live::run_on_port(request, port),
        #[cfg(any(test, feature = "integration"))]
        Backend::Script(path) => {
            let t = Transcript::from_file(path, false)
                .map_err(|e| LiveError::Request(e.to_string()))?;
            let mut transport = jayt_serial::ScriptedTransport::from_transcript(&t);
            live::run_on(request, &mut transport)
        }
    }
}

// ---- ports ---------------------------------------------------------------------------------------------------------

/// `jayt ports`: the serial ports with USB vendor and product id and description. Opens nothing.
pub fn ports(json: bool, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let list = match jayt_serial::list_ports() {
        Ok(l) => l,
        Err(e) => {
            let _ = writeln!(err, "jayt ports: {e}");
            return FAILED;
        }
    };
    if json {
        let ports: Vec<Value> = list
            .iter()
            .map(|p| {
                json!({
                    "name": p.name,
                    "kind": p.kind,
                    "vid": p.vid.map(|v| format!("{v:04x}")),
                    "pid": p.pid.map(|v| format!("{v:04x}")),
                    "manufacturer": p.manufacturer,
                    "product": p.product,
                    "radios": p.radios,
                })
            })
            .collect();
        let _ = writeln!(out, "{}", json!({ "ports": ports }));
        return OK;
    }
    if list.is_empty() {
        let _ = writeln!(out, "no serial ports");
    }
    for p in &list {
        let ids = match (p.vid, p.pid) {
            (Some(v), Some(i)) => format!("{v:04x}:{i:04x}"),
            _ => "-".to_owned(),
        };
        let mut line = format!("{}  {}  {}", p.name, p.kind, ids);
        if !p.description().is_empty() {
            line.push_str(&format!("  {}", p.description()));
        }
        if !p.radios.is_empty() {
            line.push_str(&format!("  (USB ids of the {})", p.radios.join(", ")));
        }
        let _ = writeln!(out, "{line}");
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

/// Is `path` (not yet existing) inside a git working tree? The nearest existing ancestor is searched upwards for `.git`.
pub(crate) fn inside_repository(path: &Path) -> bool {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    absolute
        .ancestors()
        .skip(1)
        .filter(|a| a.exists())
        .any(|a| a.join(".git").exists())
}

/// Refuse an output file before the port is opened: inside a repository (exit 4), or already there (exit 1).
fn check_output(path: &Path, what: &str, err: &mut dyn Write) -> Option<u8> {
    if inside_repository(path) {
        let _ = writeln!(
            err,
            "jayt: refusing to write the {what} {} inside a git working tree (real radio data must stay out of repositories)",
            path.display()
        );
        return Some(REFUSED);
    }
    if path.exists() {
        let _ = writeln!(
            err,
            "jayt: the {what} {} already exists; it is never overwritten",
            path.display()
        );
        return Some(FAILED);
    }
    None
}

fn create_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    f.write_all(bytes)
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
}

pub(crate) fn exit_code(run: &Run) -> u8 {
    use jayt_core::protocol::session::Failure;
    use jayt_serial::driver::End;
    match &run.end {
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
        match create_new(p, &text) {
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
        if let Some(i) = image {
            v["image"] = i;
        }
        let _ = writeln!(out, "{v}");
        return code;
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
}

/// `jayt identify --port P [--baud auto|N] [--capture FILE]`: the FTX-1 identity reads only (`ID;`, `VE0;`..`VE5;`,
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
        if let Some(code) = check_output(p, "capture", err) {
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
            },
            &run,
            None,
            out,
            err,
        ),
        Err(e) => live_failure("identify", &e, err),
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
/// [--ex KEY]... [--capture FILE]`.
///
/// FTX-1: the plan `rt` (the default) reads the whole image; `adms` only the regions the ADMS-19 reads; `none` reads
/// no image (identity and the optional reads only; `-o` is not needed). FT-3185: the clone receive. The image file is
/// the radio image itself (see [`container_words`]); it is created, never overwritten, and only after the read ended
/// as `completed`.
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
    if wants_image && a.output.is_none() {
        let _ = writeln!(err, "jayt read: -o FILE is required (or --plan none)");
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
            if let Some(code) = check_output(p, what, err) {
                return code;
            }
        }
    }
    let run = match run_request(backend, &request, a.port) {
        Ok(r) => r,
        Err(e) => return live_failure("read", &e, err),
    };
    let mut image_note = None;
    let mut write_failed = false;
    if let (Some(image), Some(path)) = (run.image(), a.output) {
        let detected = jayt_core::detect(image).ok();
        match create_new(path, image) {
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
    let code = finish(
        &Finish {
            command: "read",
            json,
            capture_path: a.capture,
        },
        &run,
        image_note,
        out,
        err,
    );
    if write_failed {
        code.max(FAILED)
    } else {
        code
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    jayt_serial::capture::sha256_hex(bytes)
}

// ---- write ---------------------------------------------------------------------------------------------------------

/// `jayt write ...`: declared, and refused. Live writes are not enabled in this build (AGENTS.md, "Radio safety": the
/// Rust write path stays off real ports until its frames equal the reference for the same input and a live write of an
/// unchanged backup has read back byte-identical with the owner present). Nothing is opened, nothing is sent.
pub fn write(json: bool, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let message = "live writes are not enabled in this build: the Rust write path is not allowed near a real radio \
until it has been shown to produce the reference frames and a live write of an unchanged backup has read back \
byte-identical with the owner present (AGENTS.md, Radio safety). Nothing was opened or sent; use your existing tools.";
    if json {
        let _ = writeln!(
            out,
            "{}",
            json!({"command": "write", "status": "refused", "reason": "writes_not_enabled", "message": message})
        );
    } else {
        let _ = writeln!(err, "jayt write: {message}");
    }
    REFUSED
}

// ---- capture decode ------------------------------------------------------------------------------------------------

/// `jayt capture decode FILE`: the frames of a capture or transcript (JSON), with the gate's verdict on every host
/// frame. Exit 1 when a host frame is refused by the gate or admitted under another entry than the file records.
/// pcap and pcapng files are not decoded yet.
pub fn capture_decode(file: &Path, json: bool, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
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
    let decoded = match decode_document(&transcript) {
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
