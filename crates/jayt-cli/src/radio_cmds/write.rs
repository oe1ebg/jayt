//! `jayt write FILE` (SPEC R11, R9 write sequence; docs/SAFETY.md, "Write procedure").
//!
//! In the order the code checks things:
//!
//! 1. **Without `--live`: a dry run.** The image comes from FILE by content. `check` (R10) runs and any error refuses.
//!    Then every frame of the write (blocks, EX sets, CAT sets) is planned and run through the write-path gate. No
//!    port is opened, even when `--port` is given, and nothing is sent. Exit 0 with the plan, or 4 when the gate or the
//!    machine refuses it.
//! 2. **With `--live`**, each refusal before any port is opened: `--port` missing (exit 2); `--backup-dir` missing or
//!    not an existing writable directory (exit 4); a capture file that exists (exit 1); the file's format not accepted
//!    or its check reporting errors (exit 4); the machine refusing the plan (exit 4); the typed confirmation
//!    (exit 4). On a terminal the user types the radio's model name; otherwise `--confirm` must carry it.
//! 3. Then [`live_writes_enabled`]: **a real serial port is enabled for writes only for the radios of jayt-core's
//!    `LIVE_WRITE_RADIOS`** (the FT-3185 and the FTX-1; another radio ends here with exit 4), and the port check: the
//!    port must be listed now, offered and of the image's radio (exit 4, nothing opened). Then the live flow, on a real
//!    port or on the scripted transport of the test builds: backup read, backup stored in `--backup-dir` (a new file, fsynced,
//!    before the machine continues), identity and firmware checks, block writes, restart, read-back and compare.
//!
//! There is no `--force`: the one option that writes every block is `--all-blocks`. `--force-capture` only allows
//! replacing an existing capture file.

use std::collections::BTreeMap;
use std::io::BufRead;
use std::path::PathBuf;

use jayt_serial::live::{KeyPlan, WriteRequest};

use super::*;
use crate::backup;
use jayt_core::protocol::session::BackupDir;

pub struct WriteArgs<'a> {
    pub file: &'a Path,
    pub port: Option<&'a str>,
    pub live: bool,
    pub backup_dir: Option<&'a Path>,
    pub confirm: Option<&'a str>,
    pub ex: &'a [String],
    pub cat: &'a [String],
    pub opt_ins: &'a [String],
    pub all_blocks: bool,
    pub progress: bool,
    pub capture: Option<&'a Path>,
    pub force_capture: bool,
    /// Is stdin a terminal (the user can type the confirmation)? Decided by the caller.
    pub stdin_is_terminal: bool,
    /// Is stderr a terminal (one updating progress line)? Decided by the caller.
    pub stderr_is_terminal: bool,
}

/// The name the user types to confirm a live write to this radio.
pub fn model_name(radio: Radio) -> &'static str {
    match radio {
        Radio::Ftx1 => "FTX-1",
        Radio::Ft3185 => "FT-3185",
    }
}

/// Report a refusal before the radio was touched: one JSON value with `--json`, else a line on stderr.
fn stop(
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
    code: u8,
    reason: &str,
    message: &str,
) -> u8 {
    if json {
        let status = match code {
            REFUSED => "refused",
            NOT_IMPLEMENTED => "usage",
            _ => "failed",
        };
        let _ = writeln!(
            out,
            "{}",
            json!({"command": "write", "status": status, "reason": reason, "message": message})
        );
    } else {
        let _ = writeln!(err, "jayt write: {message}");
    }
    code
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A seed for the block keys of a live write. The key obscures the payload and is no secret; it only has to differ.
fn key_seed() -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| u64::try_from(d.as_nanos()).unwrap_or(1));
    nanos ^ (u64::from(std::process::id()) << 32)
}

/// The backup directory must exist and accept a new file (tried with a probe file that is removed again).
pub fn backup_dir_usable(dir: &Path) -> Result<(), String> {
    match std::fs::metadata(dir) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Err(format!("{} is not a directory", dir.display())),
        Err(e) => return Err(format!("{}: {e}", dir.display())),
    }
    let probe = dir.join(format!(".jayt-write-probe-{}", std::process::id()));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            Ok(())
        }
        Err(e) => Err(format!("{} is not writable: {e}", dir.display())),
    }
}

/// `--ex PP-QQ-RR=VALUE` items.
fn parse_ex(items: &[String]) -> Result<BTreeMap<String, String>, String> {
    let mut map = BTreeMap::new();
    for item in items {
        let Some((key, value)) = item.split_once('=').filter(|(k, _)| !k.is_empty()) else {
            return Err(format!("--ex {item:?}: expected PP-QQ-RR=VALUE"));
        };
        if map.insert(key.to_owned(), value.to_owned()).is_some() {
            return Err(format!("--ex {key}: given twice"));
        }
    }
    Ok(map)
}

/// `--cat FRAME` items (a CAT set frame such as `KS030;`).
fn parse_cat(items: &[String]) -> Result<Vec<Vec<u8>>, String> {
    items
        .iter()
        .map(|item| {
            if item.is_empty() || !item.is_ascii() {
                Err(format!(
                    "--cat {item:?}: expected an ASCII CAT frame such as KS030;"
                ))
            } else {
                Ok(item.as_bytes().to_vec())
            }
        })
        .collect()
}

/// The radio and the image of FILE. Only the radio image itself is accepted (see [`load_image`]).
struct Image {
    radio: Radio,
    bytes: Vec<u8>,
    format: String,
}

/// Why FILE is not usable: exit code, reason, message.
type Refusal = (u8, &'static str, String);

/// Read FILE and say what it is by content. Accepted: the raw radio image of the FTX-1 (`ftx1_image`) or of the FT-3185
/// (`ft3185_image`). Every other format is refused with a clear message: a vendor or RT Systems file, an ADMS file or a
/// wire file is not the radio's memory, and an image built from it without the radio's own current content would carry
/// documented defaults, which a write never uses (docs/SAFETY.md, "Write procedure").
fn load_image(file: &Path) -> Result<Image, Refusal> {
    let shown = file.display();
    let bytes = std::fs::read(file).map_err(|e| (FAILED, "unreadable", format!("{shown}: {e}")))?;
    let detected =
        jayt_core::detect(&bytes).map_err(|e| (FAILED, "unrecognised", format!("{shown}: {e}")))?;
    let radio = match detected.format.as_str() {
        "ftx1_image" => Radio::Ftx1,
        "ft3185_image" => Radio::Ft3185,
        other => {
            return Err((
                REFUSED,
                "format_not_accepted",
                format!(
                    "{shown} is a {other} file ({}); jayt write takes the radio image itself (ftx1_image or ft3185_image, \
as `jayt read` writes it). A vendor or RT Systems file is not turned into an image here: nothing was opened or sent",
                    detected.radio
                ),
            ))
        }
    };
    Ok(Image {
        radio,
        bytes,
        format: detected.format,
    })
}

/// Run `check` (R10); any error refuses. The findings go to the output.
fn check_image(
    bytes: &[u8],
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), u8> {
    let report = jayt_core::check_report(bytes).map_err(|e| {
        stop(
            json,
            out,
            err,
            FAILED,
            "check_failed",
            &format!("check: {e}"),
        )
    })?;
    if report.errors() == 0 {
        return Ok(());
    }
    if json {
        let mut v = serde_json::to_value(&report).unwrap_or(Value::Null);
        v["command"] = json!("write");
        v["status"] = json!("refused");
        v["reason"] = json!("check_failed");
        let _ = writeln!(out, "{v}");
    } else {
        for f in report
            .findings
            .iter()
            .filter(|f| f.severity == jayt_core::Severity::Error)
        {
            let _ = writeln!(
                err,
                "  error: {} [{}] in {}: {}",
                f.code, f.rule, f.region, f.message
            );
        }
        let _ = writeln!(
            err,
            "jayt write: the file fails `jayt check` with {} error(s); a write never goes ahead on a file with errors, and no option overrides that. Nothing was opened or sent.",
            report.errors()
        );
    }
    Err(REFUSED)
}

/// The typed confirmation (SAFETY step 7): the radio's model name, exactly. On a terminal the user types it; else
/// `--confirm` carries it. An error is the exit-4 message.
fn confirmed(
    a: &WriteArgs<'_>,
    radio: Radio,
    input: &mut dyn BufRead,
    err: &mut dyn Write,
) -> Result<(), (&'static str, String)> {
    let want = model_name(radio);
    let given = match a.confirm {
        Some(text) => text.to_owned(),
        None if a.stdin_is_terminal => {
            let _ = write!(
                err,
                "Type {want} to write the radio (anything else cancels): "
            );
            let _ = err.flush();
            let mut line = String::new();
            if input.read_line(&mut line).is_err() {
                return Err((
                    "confirmation_missing",
                    "the confirmation could not be read".to_owned(),
                ));
            }
            line.trim_end_matches(['\n', '\r']).to_owned()
        }
        None => {
            return Err((
                "confirmation_missing",
                format!("stdin is not a terminal: give --confirm {want} to confirm the write"),
            ))
        }
    };
    if given == want {
        Ok(())
    } else {
        Err((
            "confirmation_mismatch",
            format!("the confirmation does not match {want}: nothing was sent"),
        ))
    }
}

/// `0x1000-0x1fff` for the half-open range `(start, end)`.
fn range_text((start, end): (u32, u32)) -> String {
    format!("0x{start:04x}-0x{:04x}", end.saturating_sub(1))
}

/// The plan of a dry run as the facts `finish` prints after the details.
fn plan_extras(request: &WriteRequest, image: &Image, dry: &Run) -> Vec<(&'static str, Value)> {
    let ranges: Vec<String> = request
        .planned_ranges()
        .unwrap_or_default()
        .into_iter()
        .map(range_text)
        .collect();
    let mut extra = vec![
        ("target_format", json!(image.format)),
        ("target_bytes", json!(image.bytes.len())),
        ("target_sha256", json!(sha256_hex(&image.bytes))),
        ("ranges", json!(ranges)),
    ];
    if dry.completed() {
        extra.push((
            "gate",
            json!("every planned frame is admitted by the write set"),
        ));
        extra.push((
            "note",
            json!(match request.radio {
                Radio::Ftx1 => "a live write sends only the blocks that differ from the backup it reads first (all of the planned blocks with --all-blocks)",
                Radio::Ft3185 => "a live write is the whole clone transfer of these ranges, after a clone receive of the radio as the backup",
            }),
        ));
    }
    extra
}

/// `jayt write FILE ...`: see the module documentation.
pub fn write(
    a: &WriteArgs<'_>,
    backend: &Backend,
    json: bool,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    // 1. what a live write needs, before anything else is looked at
    let mut live_dir: Option<&Path> = None;
    if a.live {
        if a.port.is_none() {
            return stop(
                json,
                out,
                err,
                NOT_IMPLEMENTED,
                "port_missing",
                "--live needs --port (a port is never picked for you; `jayt ports` lists them)",
            );
        }
        let Some(dir) = a.backup_dir else {
            return stop(json, out, err, REFUSED, "backup_dir_missing", "a live write needs --backup-dir DIR, the directory for the backup read immediately before the write (any location you choose); nothing was opened or sent");
        };
        if let Err(why) = backup_dir_usable(dir) {
            return stop(
                json,
                out,
                err,
                REFUSED,
                "backup_dir_unusable",
                &format!("--backup-dir: {why}; nothing was opened or sent"),
            );
        }
        live_dir = Some(dir);
    }
    if let Some(p) = a.capture {
        if let Some(code) = check_output(p, "capture", a.force_capture, err) {
            return code;
        }
    }
    // 2. the image, the request, the check
    let image = match load_image(a.file) {
        Ok(i) => i,
        Err((code, reason, message)) => return stop(json, out, err, code, reason, &message),
    };
    let (ex_target, cat_target) = match (parse_ex(a.ex), parse_cat(a.cat)) {
        (Ok(e), Ok(c)) => (e, c),
        (Err(m), _) | (_, Err(m)) => {
            return stop(json, out, err, NOT_IMPLEMENTED, "bad_argument", &m)
        }
    };
    let request = WriteRequest {
        radio: image.radio,
        target: image.bytes.clone(),
        live: false,
        backup_dir: if live_dir.is_some() {
            BackupDir::Given
        } else {
            BackupDir::Missing
        },
        all_blocks: a.all_blocks,
        opt_ins: a.opt_ins.iter().cloned().collect::<BTreeSet<_>>(),
        ex_target,
        cat_target,
        backup: None,
        keys: KeyPlan::Seeded(key_seed()),
        backup_ve0: None,
        restart_limit: None,
    };
    if let Err(e) = request.validate() {
        return stop(
            json,
            out,
            err,
            NOT_IMPLEMENTED,
            "bad_argument",
            &e.to_string(),
        );
    }
    if let Err(code) = check_image(&image.bytes, json, out, err) {
        return code;
    }
    // 3. the plan: every frame through the write-path gate, on a transport that cannot send
    let dry = match live::dry_run(&request) {
        Ok(r) => r,
        Err(e) => return live_failure("write", &e, err),
    };
    let mut extra = plan_extras(&request, &image, &dry);
    if !a.live || !dry.completed() {
        if !a.live && dry.completed() {
            extra.push((
                "dry_run",
                json!("no port was opened and nothing was sent; add --live (with --port, --backup-dir and the confirmation) to write"),
            ));
        }
        return finish(
            &Finish {
                command: "write",
                json,
                capture_path: a.capture,
                force: a.force_capture,
                display: None,
                extra,
            },
            &dry,
            None,
            out,
            err,
        );
    }
    // 4. live: show the plan, ask for the confirmation
    let (Some(dir), Some(port)) = (live_dir, a.port) else {
        return NOT_IMPLEMENTED; // unreachable: checked in step 1
    };
    let mut shown = Vec::new();
    let _ = writeln!(shown, "Plan of the live write (nothing has been sent yet):");
    finish(
        &Finish {
            command: "write",
            json: false,
            capture_path: None,
            force: false,
            display: None,
            extra: extra.clone(),
        },
        &dry,
        None,
        &mut shown,
        &mut Vec::new(),
    );
    let _ = if json {
        err.write_all(&shown)
    } else {
        out.write_all(&shown)
    };
    if let Err((reason, message)) = confirmed(a, image.radio, input, err) {
        return stop(json, out, err, REFUSED, reason, &message);
    }
    // 5. a real serial port is enabled for writes only for the radios of jayt-core's `LIVE_WRITE_RADIOS`
    if !live_writes_enabled(backend, image.radio) {
        return stop(
            json,
            out,
            err,
            REFUSED,
            "writes_not_enabled",
            "live writes to a radio are not enabled in this build for this radio: the Rust write path \
is not allowed near a real radio until it has been shown to produce the reference frames and a live write of an unchanged backup has read back \
byte-identical with the owner present (docs/SAFETY.md, \"Before the first live write\"). Nothing was opened or sent; use your existing tools.",
        );
    }
    // 6. the port: listed now, offered, and of the image's radio (listing opens nothing)
    if let Err(why) = port_for_write(backend, port, image.radio) {
        return stop(
            json,
            out,
            err,
            REFUSED,
            "port_not_offered",
            &format!("jayt write: {why}"),
        );
    }
    // 7. the live flow
    live_flow(a, backend, request, (dir, port), extra, json, out, err)
}

/// The live flow: backup, then the write. Reached only on a backend that `live_writes_enabled` allows.
#[allow(clippy::too_many_arguments)]
fn live_flow(
    a: &WriteArgs<'_>,
    backend: &Backend,
    mut request: WriteRequest,
    (dir, port): (&Path, &str),
    mut extra: Vec<(&'static str, Value)>,
    json: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let started = std::time::Instant::now();
    let mut line = ProgressLine::new(a.stderr_is_terminal);
    let mut saved: Vec<PathBuf> = Vec::new();
    request.live = true;
    request.keys = KeyPlan::Seeded(key_seed());
    if request.radio == Radio::Ft3185 {
        // the clone receive that precedes the clone write: the radio is read first and the image kept as the backup
        let _ = writeln!(
            err,
            "Backup first: reading the radio with the clone receive (set the radio to send its clone data)."
        );
        let read = Request::Read(ReadRequest {
            radio: Radio::Ft3185,
            baud: BaudMode::Default,
            plan: ReadPlan::Rt,
            ex_keys: Vec::new(),
            opt_ins: BTreeSet::new(),
        });
        let result = run_request_with(backend, &read, port, &mut |p| {
            if a.progress {
                line.update(err, p, started.elapsed());
            }
        });
        line.finish(err);
        let run = match result {
            Ok(r) => r,
            Err(e) => return live_failure("write", &e, err),
        };
        let Some(image) = run.image() else {
            let _ = writeln!(
                err,
                "jayt write: the backup read did not complete; nothing was written"
            );
            return finish(
                &Finish {
                    command: "write",
                    json,
                    capture_path: None,
                    force: false,
                    display: None,
                    extra,
                },
                &run,
                None,
                out,
                err,
            )
            .max(FAILED);
        };
        match backup::save(dir, Radio::Ft3185, now_secs(), image, None) {
            Ok(p) => saved.push(p),
            Err(e) => {
                return stop(
                    json,
                    out,
                    err,
                    FAILED,
                    "backup_failed",
                    &format!(
                        "the backup could not be stored in {}: {e}; nothing was written",
                        dir.display()
                    ),
                );
            }
        }
        request.backup = Some(image.to_vec());
        let _ = writeln!(
            err,
            "Backup stored. Now set the radio to receive clone data; the write starts when it asks for the data."
        );
    }
    let write_result = {
        let mut sink = |b: &Backup| -> Result<(), String> {
            let p = backup::save(dir, Radio::Ftx1, now_secs(), &b.image, Some(b))
                .map_err(|e| format!("{}: {e}", dir.display()))?;
            saved.push(p);
            Ok(())
        };
        let result = run_with_sink(
            backend,
            &Request::Write(request),
            port,
            &mut sink,
            &mut |p| {
                if a.progress {
                    line.update(err, p, started.elapsed());
                }
            },
        );
        line.finish(err);
        result
    };
    let backup_note = || {
        saved
            .last()
            .map_or(Value::Null, |p| json!(p.display().to_string()))
    };
    let run = match write_result {
        Ok(r) => r,
        Err(e) => {
            let code = live_failure("write", &e, err);
            if matches!(&e, LiveError::Driver(jayt_serial::DriverError::Backup(_))) {
                let _ = writeln!(err, "No write frame was sent.");
            }
            return code;
        }
    };
    extra.retain(|(k, _)| k.starts_with("target_") || *k == "ranges");
    extra.push(("backup", backup_note()));
    let outcome = run.outcome();
    let code = finish(
        &Finish {
            command: "write",
            json,
            capture_path: a.capture,
            force: a.force_capture,
            display: None,
            extra,
        },
        &run,
        None,
        out,
        err,
    );
    let backup_text = saved
        .last()
        .map_or("(none)".to_owned(), |p| p.display().to_string());
    if code == WRITTEN_DIFFERENT {
        let _ = writeln!(
            err,
            "jayt write: the radio was written, but the read-back differs from the target. The radio now holds data that is neither the backup nor the target in the differing ranges. Backup: {backup_text}"
        );
    } else if outcome.status == "aborted" {
        let _ = writeln!(
            err,
            "jayt write: the write stopped before it was complete; the radio may be half written. Backup: {backup_text}"
        );
    }
    code
}
