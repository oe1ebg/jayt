//! The write flow of the desktop application: `write_plan` (the dry run of `jayt write`) and `write` (SPEC R17, M5;
//! docs/SAFETY.md, "The desktop application in this build").
//!
//! **Live writes to a real radio follow the comms library**, exactly as for `jayt write`: a radio of
//! `jayt_core::protocol::LIVE_WRITE_RADIOS` may be written, any other is refused. This module has no switch of its own:
//! a [`Radios`] says whether a write of a radio may run on it ([`Radios::writes_enabled`]); the trait's default is the
//! core's `live_writes_allowed`, the serial radio keeps it, and only the scripted radios of the test builds override it.
//! Below that, the entry of `jayt-serial` that opens a real port asks the same list before it opens anything
//! (`LiveError::WritesNotEnabled`), and the serial driver refuses a write machine of any other radio on a transport that
//! reaches a radio. Both are independent of this module.
//!
//! The machines are built by `jayt_serial::live` from the write-path gate of the spec (`write_set`); nothing here builds
//! a machine, a gate or a frame. This module only builds a [`WriteRequest`] from an image and the options the user named,
//! plans it, remembers the plan, and runs the live flow when everything checks out.
//!
//! `write_plan`, in the order it checks (nothing is opened, nothing is sent):
//!
//! 1. the arguments (`--ex` and `--cat` items as the command line takes them);
//! 2. the port: it must be in the list the operating system gives now and be one `jayt_serial::classify` offers, and when
//!    the classification knows the radio of the port it must be the radio of the image;
//! 3. the image: found by content, only the radio image itself (`ftx1_image`, `ft3185_image`) is accepted;
//! 4. `WriteRequest::validate` (size, model, opt-ins of the write path, EX items and CAT frames);
//! 5. `check` (R10): any error refuses, and nothing overrides that;
//! 6. the dry run: every planned frame through the write-path gate, on a transport that cannot send.
//!
//! A plan that passes gets a **plan id**: random, in memory only, single use, valid for 10 minutes, bound to the port, the
//! radio, the sha256 of the image bytes (the plan holds the bytes themselves: the bytes written are the bytes planned) and
//! every option. At most 16 plans are open.
//!
//! `write`, in the order it checks, each refusal before any port is opened:
//!
//! 1. one radio operation at a time (shared with identify and read);
//! 2. the plan id exists and is not expired (it is only looked at here, so a mistake below does not use it up);
//! 3. the port is still offered and still the radio's;
//! 4. the backup directory the user chose in the dialog exists and accepts a new file;
//! 5. the **typed confirmation**: the radio's model name, exactly (`FTX-1`, `FT-3185`; the name of the spec's link
//!    description, as in `jayt write --confirm`);
//! 6. the plan is taken out of the table (single use from here on, whatever happens next) and the request is validated again;
//! 7. [`Radios::writes_enabled`] for the image's radio: refused with "live writes are not enabled in this build" for a
//!    radio outside `LIVE_WRITE_RADIOS`;
//! 8. only for a radio that may be written: the live flow of `jayt write --live` (FT-3185: the
//!    clone receive first, kept as the backup; FTX-1: the machine asks for its backup, which is stored as a new file,
//!    fsynced, before the first write frame), identity and firmware checks, block writes, read-back and compare.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{BuildHasher, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::MutexGuard;
use std::time::{Duration, Instant};

use jayt_core::protocol::session::{Backup, BackupDir, BaudMode, ReadPlan};
use jayt_serial::backup;
use jayt_serial::live::{self, KeyPlan, ReadRequest, Request, WriteRequest};
use jayt_serial::{Link, Radio};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{CommandError, ProgressEvent, Service};

/// How long a plan id stays valid.
pub const PLAN_LIFETIME: Duration = Duration::from_secs(10 * 60);
/// At most this many plans wait for their write at the same time.
const MAX_OPEN_PLANS: usize = 16;

/// What `write_plan` takes besides the image (which comes from the native file dialog, never from the web view).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct WritePlanArgs {
    pub port: String,
    /// FTX-1: write every planned block, also those the backup says the radio already holds.
    #[serde(default)]
    pub all_blocks: bool,
    /// Opt-ins of the write path by key; `WriteRequest::validate` refuses any other word. The front end of this build
    /// sends none.
    #[serde(default)]
    pub opt_ins: Vec<String>,
    /// FTX-1: EX items to set, `PP-QQ-RR=VALUE`, as `jayt write --ex`. The front end of this build sends none.
    #[serde(default)]
    pub ex: Vec<String>,
    /// FTX-1: CAT set frames, as `jayt write --cat`. The front end of this build sends none.
    #[serde(default)]
    pub cat: Vec<String>,
}

/// What `write` takes: the plan and the typed confirmation. The backup directory is the one the user chose in the dialog.
#[derive(Debug, Clone, Deserialize)]
pub struct WriteArgs {
    pub plan_id: String,
    pub confirmation: String,
}

/// The answer of `write_plan`.
#[derive(Debug, Clone, Serialize)]
pub struct WritePlan {
    /// `dry_run` (planned, gated, nothing sent) or `refused` (the machine or the gate refused the plan: no plan id).
    pub status: String,
    pub reason: Option<String>,
    pub details: Value,
    /// `ftx1` or `ft3185`.
    pub radio: String,
    /// The radio's model name: what the user types to confirm.
    pub model: String,
    pub port: String,
    pub file_name: String,
    pub target_format: String,
    pub target_bytes: usize,
    pub target_sha256: String,
    /// The address ranges of the plan, `0x1000-0x1fff`.
    pub ranges: Vec<String>,
    pub all_blocks: bool,
    pub opt_ins: Vec<String>,
    pub ex: Vec<String>,
    pub cat: Vec<String>,
    /// Frames sent for the plan: none, a dry run sends nothing.
    pub frames: usize,
    /// What a live write would do, in order.
    pub steps: Vec<String>,
    /// The single-use id `write` needs; `None` for a plan the machine refused.
    pub plan_id: Option<String>,
    pub valid_seconds: u64,
    /// The text the user types to confirm the write.
    pub confirmation: String,
    /// Whether a live write of this radio can run in this build (`LIVE_WRITE_RADIOS` of the comms library).
    pub live_writes_enabled: bool,
    pub note: String,
}

/// The ending of a `write`.
#[derive(Debug, Clone, Serialize)]
pub struct WriteOutcome {
    /// `completed`, `written_different`, `aborted` or `refused`.
    pub status: String,
    pub reason: Option<String>,
    pub details: Value,
    pub frames: usize,
    /// The backup file stored before the write (its image the radio held), when one was stored.
    pub backup_path: Option<String>,
    /// The words to show the user after an ending that needs them.
    pub message: Option<String>,
}

/// A plan that passed its dry run and waits for `write`.
pub(super) struct Plan {
    port: String,
    radio: Radio,
    sha256: String,
    /// The request as planned: the image bytes, the options. `live` and the backup are set by the live flow.
    request: WriteRequest,
    expires: Instant,
}

/// The state of the write flow: the open plans and the backup directory the user chose.
pub(super) struct WriteState {
    pub(super) lifetime: Duration,
    plans: std::sync::Mutex<HashMap<String, Plan>>,
    backup_dir: std::sync::Mutex<Option<PathBuf>>,
}

impl WriteState {
    pub(super) fn new(lifetime: Duration) -> WriteState {
        WriteState {
            lifetime,
            plans: std::sync::Mutex::new(HashMap::new()),
            backup_dir: std::sync::Mutex::new(None),
        }
    }

    fn plans(&self) -> MutexGuard<'_, HashMap<String, Plan>> {
        self.plans.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn dir(&self) -> MutexGuard<'_, Option<PathBuf>> {
        self.backup_dir.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Keep a plan and return its id. Expired plans are dropped first.
    fn issue(&self, mut plan: Plan) -> Result<String, CommandError> {
        let mut plans = self.plans();
        let now = Instant::now();
        plans.retain(|_, p| p.expires > now);
        if plans.len() >= MAX_OPEN_PLANS {
            return Err(CommandError::Refused {
                reason: "too_many_plans",
                message: format!(
                    "{MAX_OPEN_PLANS} plans wait for their write already; use or let expire one first (a plan lives {} minutes)",
                    self.lifetime.as_secs() / 60
                ),
            });
        }
        plan.expires = now + self.lifetime;
        let id = new_plan_id();
        plans.insert(id.clone(), plan);
        Ok(id)
    }

    /// The port and radio of an open plan, without using it up. An expired plan is removed.
    fn peek(&self, id: &str) -> Result<(String, Radio), CommandError> {
        let mut plans = self.plans();
        match plans.get(id) {
            None => Err(unknown_plan()),
            Some(p) if Instant::now() >= p.expires => {
                plans.remove(id);
                Err(expired_plan(self.lifetime))
            }
            Some(p) => Ok((p.port.clone(), p.radio)),
        }
    }

    /// Take a plan out of the table: single use, also when it turns out to be expired.
    fn take(&self, id: &str) -> Result<Plan, CommandError> {
        let Some(plan) = self.plans().remove(id) else {
            return Err(unknown_plan());
        };
        if Instant::now() >= plan.expires {
            return Err(expired_plan(self.lifetime));
        }
        Ok(plan)
    }

    #[cfg(test)]
    pub(super) fn open_plans(&self) -> usize {
        self.plans().len()
    }
}

fn unknown_plan() -> CommandError {
    CommandError::Refused {
        reason: "unknown_plan",
        message: "unknown plan: a plan is single use, so one that was used before is gone; plan again. Nothing was opened or sent.".to_owned(),
    }
}

fn expired_plan(lifetime: Duration) -> CommandError {
    CommandError::Refused {
        reason: "plan_expired",
        message: format!(
            "the plan has expired (it lives {} minutes) and is now void; plan again. Nothing was opened or sent.",
            lifetime.as_secs() / 60
        ),
    }
}

/// An id nobody can guess: four values of the keyed hash that `std` seeds from the operating system for every process,
/// over a counter, the clock and the process id. (No dependency is added for it; the id binds a write to its plan, it is
/// not a secret between users. The MCP server makes its plan tokens the same way.)
fn new_plan_id() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let state = std::collections::hash_map::RandomState::new();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let n = N.fetch_add(1, Ordering::Relaxed);
    let mut id = String::from("jayt-plan-");
    for i in 0..4u64 {
        let mut h = state.build_hasher();
        h.write_u64(n);
        h.write_u64(i);
        h.write_u128(nanos);
        h.write_u32(std::process::id());
        id.push_str(&format!("{:016x}", h.finish()));
    }
    id
}

/// A seed for the block keys of a live write. The key obscures the payload and is no secret; it only has to differ.
fn key_seed() -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| u64::try_from(d.as_nanos()).unwrap_or(1));
    nanos ^ (u64::from(std::process::id()) << 32)
}

fn refused(reason: &'static str, message: impl Into<String>) -> CommandError {
    CommandError::Refused {
        reason,
        message: message.into(),
    }
}

/// The name the user types to confirm a write to `radio`: the radio's name in the spec's link description.
pub fn confirmation_text(radio: Radio) -> Result<String, CommandError> {
    Ok(Link::for_radio(radio)
        .map_err(|e| CommandError::Live(e.into()))?
        .radio_name)
}

/// `--ex PP-QQ-RR=VALUE` items.
fn parse_ex(items: &[String]) -> Result<BTreeMap<String, String>, CommandError> {
    let mut map = BTreeMap::new();
    for item in items {
        let Some((key, value)) = item.split_once('=').filter(|(k, _)| !k.is_empty()) else {
            return Err(CommandError::Request(format!(
                "ex {item:?}: expected PP-QQ-RR=VALUE"
            )));
        };
        if map.insert(key.to_owned(), value.to_owned()).is_some() {
            return Err(CommandError::Request(format!("ex {key}: given twice")));
        }
    }
    Ok(map)
}

/// `--cat FRAME` items (a CAT set frame such as `KS030;`).
fn parse_cat(items: &[String]) -> Result<Vec<Vec<u8>>, CommandError> {
    items
        .iter()
        .map(|item| {
            if item.is_empty() || !item.is_ascii() {
                Err(CommandError::Request(format!(
                    "cat {item:?}: expected an ASCII CAT frame such as KS030;"
                )))
            } else {
                Ok(item.as_bytes().to_vec())
            }
        })
        .collect()
}

/// `0x1000-0x1fff` for the half-open range `(start, end)`.
fn range_text((start, end): (u32, u32)) -> String {
    format!("0x{start:04x}-0x{:04x}", end.saturating_sub(1))
}

impl Service {
    /// The dry run of a write of `bytes` (the content of the file `file_name`, which the user picked in the native
    /// dialog) to the radio on `args.port`: see the module documentation for the order of the checks. Opens no port and
    /// sends nothing.
    pub fn write_plan(
        &self,
        args: &WritePlanArgs,
        file_name: &str,
        bytes: Vec<u8>,
    ) -> Result<WritePlan, CommandError> {
        let ex_target = parse_ex(&args.ex)?;
        let cat_target = parse_cat(&args.cat)?;
        // the port: listed now, offered, and (where the classification knows it) the radio of the image
        let classified = self.offered_port(&args.port)?;
        // the image, by content: only the radio image itself
        let detected = jayt_core::detect(&bytes)
            .map_err(|e| refused("unrecognised", format!("{file_name}: {e}")))?;
        let radio = match detected.format.as_str() {
            "ftx1_image" => Radio::Ftx1,
            "ft3185_image" => Radio::Ft3185,
            other => {
                return Err(refused(
                    "format_not_accepted",
                    format!(
                        "{file_name} is a {other} file ({}); the write takes the radio image itself (ftx1_image or ft3185_image, as a read produces it). A vendor or RT Systems file is not turned into an image here: nothing was opened or sent",
                        detected.radio
                    ),
                ))
            }
        };
        if let Some(port_radio) = classified {
            if port_radio != radio {
                return Err(refused(
                    "radio_mismatch",
                    format!(
                        "{file_name} is an image of the {}, but {} is the programming port of the {}: nothing was opened or sent",
                        confirmation_text(radio)?,
                        args.port,
                        confirmation_text(port_radio)?
                    ),
                ));
            }
        }
        let sha256 = jayt_serial::capture::sha256_hex(&bytes);
        let request = WriteRequest {
            radio,
            target: bytes.clone(),
            live: false,
            backup_dir: BackupDir::Missing,
            all_blocks: args.all_blocks,
            opt_ins: args.opt_ins.iter().cloned().collect::<BTreeSet<_>>(),
            ex_target,
            cat_target,
            backup: None,
            keys: KeyPlan::Seeded(key_seed()),
            backup_ve0: None,
            restart_limit: None,
        };
        request.validate()?;
        // `check` (R10): any error refuses, and nothing overrides that
        let report = jayt_core::check_report(&bytes)
            .map_err(|e| refused("check_failed", format!("check: {e}")))?;
        if report.errors() > 0 {
            let errors: Vec<String> = report
                .findings
                .iter()
                .filter(|f| f.severity == jayt_core::Severity::Error)
                .map(|f| format!("{} [{}] in {}: {}", f.code, f.rule, f.region, f.message))
                .collect();
            return Err(refused(
                "check_failed",
                format!(
                    "the file fails the check with {} error(s); a write never goes ahead on a file with errors, and nothing overrides that. Nothing was opened or sent. {}",
                    report.errors(),
                    errors.join("; ")
                ),
            ));
        }
        // the plan: every frame through the write-path gate, on a transport that cannot send
        let dry = live::dry_run(&request)?;
        let outcome = dry.outcome();
        let model = confirmation_text(radio)?;
        let completed = dry.completed();
        let ranges = request
            .planned_ranges()
            .unwrap_or_default()
            .into_iter()
            .map(range_text)
            .collect();
        let plan_id = if completed {
            Some(self.writes.issue(Plan {
                port: args.port.clone(),
                radio,
                sha256: sha256.clone(),
                request: request.clone(),
                expires: Instant::now(),
            })?)
        } else {
            None
        };
        Ok(WritePlan {
            status: outcome.status,
            reason: outcome.reason,
            details: outcome.details,
            radio: radio.key().to_owned(),
            port: args.port.clone(),
            file_name: file_name.to_owned(),
            target_format: detected.format,
            target_bytes: bytes.len(),
            target_sha256: sha256,
            ranges,
            all_blocks: args.all_blocks,
            opt_ins: args.opt_ins.clone(),
            ex: args.ex.clone(),
            cat: args.cat.clone(),
            frames: dry.capture.events().len(),
            steps: live_steps(radio, args.all_blocks),
            plan_id,
            valid_seconds: self.writes.lifetime.as_secs(),
            confirmation: model.clone(),
            live_writes_enabled: self.radios.writes_enabled(radio),
            note: if completed {
                format!(
                    "no port was opened and nothing was sent. To write: choose the backup folder, type {model} and press Write."
                )
            } else {
                "the plan was refused: nothing was opened or sent and there is nothing to write"
                    .to_owned()
            },
            model,
        })
    }

    /// Remember the directory the user chose for backups; it must exist and accept a new file. Returns it as text.
    pub fn set_backup_dir(&self, dir: &Path) -> Result<String, CommandError> {
        backup::dir_usable(dir).map_err(|why| refused("backup_dir_unusable", why))?;
        *self.writes.dir() = Some(dir.to_path_buf());
        Ok(dir.display().to_string())
    }

    /// The backup directory chosen so far.
    pub fn backup_dir(&self) -> Option<PathBuf> {
        self.writes.dir().clone()
    }

    /// The port must be in the current list and offered; the radio its classification knows, if any.
    fn offered_port(&self, port: &str) -> Result<Option<Radio>, CommandError> {
        let list = self.radios.ports().map_err(CommandError::Ports)?;
        match list.iter().find(|c| c.port.name == port) {
            Some(c) if c.class.is_offered() => Ok(c.radio),
            _ => Err(CommandError::PortNotOffered(port.to_owned())),
        }
    }

    /// The write: see the module documentation for the order of the checks. For a radio outside `LIVE_WRITE_RADIOS` it
    /// ends with the refusal "live writes are not enabled in this build", before anything is opened.
    pub fn write(
        &self,
        args: &WriteArgs,
        progress: &mut dyn FnMut(ProgressEvent),
    ) -> Result<WriteOutcome, CommandError> {
        let _busy = self.begin()?;
        let (port, radio) = self.writes.peek(&args.plan_id)?;
        let port_radio = self.offered_port(&port)?;
        if port_radio.is_some_and(|r| r != radio) {
            return Err(refused(
                "radio_mismatch",
                "the port is no longer the programming port of the planned radio; plan again. Nothing was opened or sent.",
            ));
        }
        let dir = self.backup_dir().ok_or_else(|| {
            refused(
                "backup_dir_missing",
                "a write needs a backup folder: choose one first (any location you like); the backup read immediately before the write is stored there. Nothing was opened or sent.",
            )
        })?;
        backup::dir_usable(&dir).map_err(|why| {
            refused(
                "backup_dir_unusable",
                format!("the backup folder: {why}; nothing was opened or sent"),
            )
        })?;
        let want = confirmation_text(radio)?;
        if args.confirmation.is_empty() {
            return Err(refused(
                "confirmation_missing",
                format!("type {want} to confirm the write: nothing was sent"),
            ));
        }
        if args.confirmation != want {
            return Err(refused(
                "confirmation_mismatch",
                format!("the confirmation does not match {want}: nothing was sent"),
            ));
        }
        // from here the plan is gone, whatever happens next
        let plan = self.writes.take(&args.plan_id)?;
        if jayt_serial::capture::sha256_hex(&plan.request.target) != plan.sha256 {
            return Err(refused(
                "plan_changed",
                "the planned image changed since the plan; plan again. Nothing was opened or sent.",
            ));
        }
        plan.request.validate()?;
        // the comms library decides which radios may be written; checked before any port is opened
        if !self.radios.writes_enabled(plan.request.radio) {
            return Err(refused(
                "writes_not_enabled",
                "live writes are not enabled in this build for this radio: the Rust write path is not allowed near a real radio until it has been shown to produce the reference frames and a live write of an unchanged backup has read back byte-identical with the owner present (docs/SAFETY.md, \"Before the first live write\"). Nothing was opened or sent; use your existing tools.",
            ));
        }
        self.live_flow(plan, &dir, progress)
    }

    /// The live flow: backup, then the write. Reached only for a radio that may be written.
    fn live_flow(
        &self,
        plan: Plan,
        dir: &Path,
        progress: &mut dyn FnMut(ProgressEvent),
    ) -> Result<WriteOutcome, CommandError> {
        let Plan { port, request, .. } = plan;
        let mut request = request;
        request.live = true;
        request.backup_dir = BackupDir::Given;
        request.keys = KeyPlan::Seeded(key_seed());
        let radio = request.radio;
        let mut saved: Vec<PathBuf> = Vec::new();
        if radio == Radio::Ft3185 {
            // the clone receive that precedes the clone write: the radio is read first and the image kept as the backup
            let read = Request::Read(ReadRequest {
                radio: Radio::Ft3185,
                baud: BaudMode::Default,
                plan: ReadPlan::Rt,
                ex_keys: Vec::new(),
                opt_ins: BTreeSet::new(),
            });
            let run = self.radios.run(&read, &port, &mut |p| progress(p.into()))?;
            let Some(image) = run.image() else {
                let outcome = run.outcome();
                return Ok(WriteOutcome {
                    status: outcome.status,
                    reason: outcome.reason,
                    details: outcome.details,
                    frames: run.capture.events().len(),
                    backup_path: None,
                    message: Some(
                        "the backup read did not complete; nothing was written".to_owned(),
                    ),
                });
            };
            let path =
                backup::save(dir, Radio::Ft3185, backup::now_secs(), image, None).map_err(|e| {
                    refused(
                        "backup_failed",
                        format!(
                            "the backup could not be stored in {}: {e}; nothing was written",
                            dir.display()
                        ),
                    )
                })?;
            saved.push(path);
            request.backup = Some(image.to_vec());
        }
        let result = {
            let mut sink = |b: &Backup| -> Result<(), String> {
                let p = backup::save(dir, Radio::Ftx1, backup::now_secs(), &b.image, Some(b))
                    .map_err(|e| format!("{}: {e}", dir.display()))?;
                saved.push(p);
                Ok(())
            };
            self.radios
                .run_write(&Request::Write(request), &port, &mut sink, &mut |p| {
                    progress(p.into())
                })
        };
        let backup_path = saved.last().map(|p| p.display().to_string());
        let run = result?;
        let outcome = run.outcome();
        let backup_text = backup_path.clone().unwrap_or_else(|| "(none)".to_owned());
        let message = match outcome.status.as_str() {
            "written_different" => Some(format!(
                "the radio was written, but the read-back differs from the target. The radio now holds data that is neither the backup nor the target in the differing ranges. Backup: {backup_text}"
            )),
            "aborted" => Some(format!(
                "the write stopped before it was complete; the radio may be half written. Backup: {backup_text}"
            )),
            _ => None,
        };
        Ok(WriteOutcome {
            status: outcome.status,
            reason: outcome.reason,
            details: outcome.details,
            frames: run.capture.events().len(),
            backup_path,
            message,
        })
    }
}

/// What a live write would do, in order, for the plan shown to the user.
fn live_steps(radio: Radio, all_blocks: bool) -> Vec<String> {
    match radio {
        Radio::Ftx1 => vec![
            "read the radio's identity and check model, image size and firmware against the image".to_owned(),
            "read the whole radio as the backup and store it in the backup folder as a new file before anything is written".to_owned(),
            if all_blocks {
                "write every planned block of the image".to_owned()
            } else {
                "write only the planned blocks that differ from the backup".to_owned()
            },
            "save and restart the radio as the vendor program does, then read the written blocks back".to_owned(),
            "compare the read-back with the image and report every difference".to_owned(),
        ],
        Radio::Ft3185 => vec![
            "clone receive: read the whole radio first and store it in the backup folder as a new file".to_owned(),
            "clone transfer of the planned ranges to the radio (put the radio into clone receive mode when asked)".to_owned(),
        ],
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn ids_are_long_and_differ() {
        let a = new_plan_id();
        let b = new_plan_id();
        assert_ne!(a, b);
        assert!(a.starts_with("jayt-plan-") && a.len() == "jayt-plan-".len() + 64);
    }

    #[test]
    fn ex_and_cat_items_are_parsed_like_the_command_line() {
        assert_eq!(
            parse_ex(&["01-01-01=+05".to_owned()]).unwrap()["01-01-01"],
            "+05"
        );
        for bad in ["01-01-01", "=x"] {
            assert!(parse_ex(&[bad.to_owned()]).is_err(), "{bad}");
        }
        assert!(parse_ex(&["a=1".to_owned(), "a=2".to_owned()]).is_err());
        assert!(parse_cat(&["KS030;".to_owned()]).is_ok());
        assert!(parse_cat(&[String::new()]).is_err());
        assert!(parse_cat(&["KS\u{e4}".to_owned()]).is_err());
    }

    #[test]
    fn ranges_are_inclusive_hex() {
        assert_eq!(range_text((0x1000, 0x2000)), "0x1000-0x1fff");
    }

    #[test]
    fn the_confirmation_is_the_models_name_of_the_spec() {
        assert_eq!(confirmation_text(Radio::Ftx1).unwrap(), "FTX-1");
        assert_eq!(confirmation_text(Radio::Ft3185).unwrap(), "FT-3185");
    }
}

#[cfg(test)]
#[path = "write_tests.rs"]
mod tests;
