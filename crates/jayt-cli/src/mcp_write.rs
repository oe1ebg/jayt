//! The write tier of `jayt mcp` (SPEC R12, ADR 0005, docs/SAFETY.md "The MCP server"): `radio_write_plan`,
//! `radio_write` and `radio_set_setting`. The tools exist only when the server was started with
//! `--allow-write --backup-dir DIR`; the default tier registers none of them.
//!
//! How a write goes, in the order the code checks things:
//!
//! 1. **Plan.** `radio_write_plan` (or `radio_set_setting`, which plans one EX item) copies the image file into a
//!    private scratch directory and runs `jayt write` on the copy **without `--live`**: the same dry run as the command
//!    line (image formats only, the check (R10) refuses on any error, write-path opt-ins only, every planned frame
//!    through the write-path gate). No port is opened and nothing is sent. A refusal is a tool error and issues no
//!    token. A plan that passes gets a **plan token**: an opaque random value that the server keeps in memory only. It
//!    is bound to the port, the radio, the sha256 of the image bytes that were planned and every write option.
//! 2. **Write.** `radio_write {token}` takes the token out of the table first, so it is single use: used, refused or
//!    expired, it is gone. It refuses when the token is unknown, used or expired, when another write runs on this
//!    server, and when the file no longer has the sha256 of the plan. Then it runs `jayt write --live` on a scratch
//!    copy of the bytes it just hashed (so the bytes written are the bytes planned), with the server's own backup
//!    directory and the model name of the plan as the confirmation: **the token is the confirmation** (ADR 0005). That
//!    is the live flow of the command line, not a second copy of it: backup read and storage in the backup directory,
//!    identity and firmware checks, block writes, restart, read-back and compare. And it stops, like the command line,
//!    at the one switch `live_writes_enabled`: **a real serial port is enabled for writes only for the radios of jayt-core's
//!    `LIVE_WRITE_RADIOS`** (the FT-3185 since 2026-11-12, the FTX-1 since 2026-11-13), and at the port check (listed
//!    now, offered, of the image's radio).
//!
//! A tool takes no backup directory, no confirmation and no list: the schemas are closed, and the command line the
//! tools build passes every value as `--option=value` and the file after `--`, so no value can become another option.
//! `radio_set_channels` is not built: it needs partial block writes (ADR 0006, proposed).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::AtomicU64;
use std::sync::{Mutex, TryLockError};
use std::time::{Duration, Instant};

use super::*;

/// Tier text of the write tools.
const WRITE: &str = "write, radio";
/// How long a plan token stays valid.
pub(super) const TOKEN_LIFETIME: Duration = Duration::from_secs(10 * 60);
/// At most this many plans wait for their write at the same time.
const MAX_OPEN_PLANS: usize = 16;

/// What every write tool says about this build.
const LIVE_WRITES: &str = "radio_write writes the radio on the port of the plan: a full backup read into the server's backup directory first, then the write, the read-back and the comparison. The port must be listed and offered at write time.";

/// Everything a write is bound to besides the port and the image.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct WriteOptions {
    pub all_blocks: bool,
    /// EX items to set: `PP-QQ-RR` to value.
    pub ex: BTreeMap<String, String>,
    /// CAT set frames.
    pub cat: Vec<String>,
    pub opt_ins: BTreeSet<String>,
}

/// A plan that passed its dry run and waits for `radio_write`.
#[derive(Debug, Clone)]
struct Plan {
    port: String,
    /// `ftx1` or `ft3185`, as the dry run reports it.
    radio: String,
    file: String,
    sha256: String,
    options: WriteOptions,
    expires: Instant,
}

/// The state of the write tier of a server: the backup directory, the open plans and the lock that lets one write run
/// at a time. It lives in the server process only; nothing is stored.
pub(super) struct WriteTier {
    backup_dir: PathBuf,
    lifetime: Duration,
    plans: Mutex<HashMap<String, Plan>>,
    running: Mutex<()>,
}

impl WriteTier {
    pub(super) fn new(backup_dir: PathBuf) -> WriteTier {
        WriteTier::with_lifetime(backup_dir, TOKEN_LIFETIME)
    }

    pub(super) fn with_lifetime(backup_dir: PathBuf, lifetime: Duration) -> WriteTier {
        WriteTier {
            backup_dir,
            lifetime,
            plans: Mutex::new(HashMap::new()),
            running: Mutex::new(()),
        }
    }

    fn plans(&self) -> std::sync::MutexGuard<'_, HashMap<String, Plan>> {
        self.plans.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Keep a plan and return its token. Expired plans are dropped first.
    fn issue(&self, mut plan: Plan) -> Result<String, String> {
        let mut plans = self.plans();
        let now = Instant::now();
        plans.retain(|_, p| p.expires > now);
        if plans.len() >= MAX_OPEN_PLANS {
            return Err(format!(
                "{MAX_OPEN_PLANS} plans wait for their write already; use or let expire one first (a plan token lives {} minutes)",
                self.lifetime.as_secs() / 60
            ));
        }
        plan.expires = now + self.lifetime;
        let token = new_token();
        plans.insert(token.clone(), plan);
        Ok(token)
    }

    /// Take a plan out of the table: the token is single use, also when the plan then turns out to be expired.
    fn take(&self, token: &str) -> Result<Plan, String> {
        let Some(plan) = self.plans().remove(token) else {
            return Err("unknown plan token: a token is single use, so one that was used or refused before is gone; plan again with radio_write_plan. Nothing was opened or sent.".to_owned());
        };
        if Instant::now() >= plan.expires {
            return Err(format!(
                "the plan token has expired (it lives {} minutes) and is now void; plan again with radio_write_plan. Nothing was opened or sent.",
                self.lifetime.as_secs() / 60
            ));
        }
        Ok(plan)
    }

    #[cfg(test)]
    pub(super) fn open_plans(&self) -> usize {
        self.plans().len()
    }
}

/// A token nobody can guess: four values of the keyed hash that `std` seeds from the operating system for every
/// process, over a counter, the clock and the process id. (No dependency is added for it; the token is a confirmation
/// that binds a write to its plan, not a secret between users.)
fn new_token() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    let state = std::collections::hash_map::RandomState::new();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut token = String::from("jayt-plan-");
    for i in 0..4u64 {
        let mut h = state.build_hasher();
        h.write_u64(n);
        h.write_u64(i);
        h.write_u128(nanos);
        h.write_u32(std::process::id());
        token.push_str(&format!("{:016x}", h.finish()));
    }
    token
}

// ---- the tool table --------------------------------------------------------------------------------------------------

pub(super) fn tools() -> Vec<ToolDef> {
    vec![
        ToolDef {
            name: "radio_write_plan",
            tier: WRITE,
            about: "Plan a write of a radio image file to the radio on `port`: the dry run of `jayt write` (image formats only; any error of the check (R10) refuses; write-path opt-ins only; every planned frame through the write-path gate). Opens no port and sends nothing. Returns the plan and a single-use plan token (valid 10 minutes, bound to the port, the radio, the sha256 of the file and every option), which radio_write needs. radio_write writes the radio after a full backup read.",
            schema: || props(
                vec![
                    ("port", st(PORT)),
                    ("file", st("Path of the radio image to write (the raw image as radio_read returns it; found by content).")),
                    ("all_blocks", bo("FTX-1: write every planned block, also those the backup says the radio already holds.")),
                    ("ex", object("FTX-1: EX items to set, as {\"PP-QQ-RR\": \"value\"}; only items of the write set.")),
                    ("cat", list_of("string", "FTX-1: CAT settings set frames (such as `KS030;`); need the opt-in cat_settings.")),
                    ("opt_ins", list_of("string", "Write-path opt-ins (FTX-1): cat_settings, link_change, rt_extra.")),
                ],
                &["port", "file"],
            ),
            run: radio_write_plan,
        },
        ToolDef {
            name: "radio_write",
            tier: WRITE,
            about: "Write the radio with the plan of a plan token from radio_write_plan or radio_set_setting; the token is the confirmation. Refused without a valid token (unknown, used, expired) and when the file changed since the plan. Then the live flow of `jayt write`: a full backup read into the server's backup directory, the identity and firmware checks, the write, the read-back and the comparison. The port must be a programming port of the plan's radio that the computer lists at write time; otherwise the call ends there, nothing is opened or sent.",
            schema: || props(vec![("token", st("The plan token."))], &["token"]),
            run: radio_write,
        },
        ToolDef {
            name: "radio_set_setting",
            tier: WRITE,
            about: "Plan the set of one FTX-1 EX menu item (a dry run like radio_write_plan; the item must be in the write set). Returns a single-use plan token; the write itself is radio_write. The write machine takes the image, so `file` is the radio image the setting goes with: the blocks of it that differ from the backup read at write time are written too, so give the image read from this radio just before.",
            schema: || props(
                vec![
                    ("port", st(PORT)),
                    ("file", st("Path of the radio image (as radio_write_plan).")),
                    ("key", st("EX item key `PP-QQ-RR` (dict_search finds the item of a setting).")),
                    ("value", st("The value as the item takes it (text, as in radio_get_setting `answer`).")),
                ],
                &["port", "file", "key", "value"],
            ),
            run: radio_set_setting,
        },
    ]
}

// ---- helpers ---------------------------------------------------------------------------------------------------------

fn tier(c: &Ctx) -> Result<&Arc<WriteTier>, String> {
    c.write
        .as_ref()
        .ok_or_else(|| "the write tier is not enabled on this server".to_owned())
}

fn port_arg(a: &Args) -> Result<&str, String> {
    let port = req_s(a, "port")?;
    if port.trim().is_empty() {
        return Err("`port` is empty: name the serial port (radio_list_ports lists them)".into());
    }
    Ok(port)
}

fn model_of(radio: &str) -> Result<&'static str, String> {
    match radio {
        "ftx1" => Ok(crate::radio_cmds::model_name(jayt_serial::Radio::Ftx1)),
        "ft3185" => Ok(crate::radio_cmds::model_name(jayt_serial::Radio::Ft3185)),
        other => Err(format!("the plan names an unknown radio {other:?}")),
    }
}

fn options(a: &Args) -> Result<WriteOptions, String> {
    let mut ex = BTreeMap::new();
    if let Some(items) = a.get("ex").and_then(Value::as_object) {
        for (key, value) in items {
            let Some(value) = value.as_str() else {
                return Err(format!("`ex` item {key}: the value must be a string"));
            };
            ex.insert(key.clone(), value.to_owned());
        }
    }
    Ok(WriteOptions {
        all_blocks: flag(a, "all_blocks"),
        ex,
        cat: strings(a, "cat"),
        opt_ins: strings(a, "opt_ins").into_iter().collect(),
    })
}

/// The command line of `jayt write` for these options. Every value goes in as `--option=value` and the file after
/// `--`, so a value that starts with a dash is still a value. With `live` it is the live write: the server's backup
/// directory and the model name as the confirmation.
fn write_argv(
    port: &str,
    options: &WriteOptions,
    live: Option<(&Path, &str)>,
    target: &str,
) -> Vec<String> {
    let mut v = argv(&["write"]);
    v.push(format!("--port={port}"));
    if let Some((dir, model)) = live {
        v.push("--live".into());
        v.push(format!("--backup-dir={}", dir.display()));
        v.push(format!("--confirm={model}"));
    }
    if options.all_blocks {
        v.push("--all-blocks".into());
    }
    for (key, value) in &options.ex {
        v.push(format!("--ex={key}={value}"));
    }
    for frame in &options.cat {
        v.push(format!("--cat={frame}"));
    }
    for o in &options.opt_ins {
        v.push(format!("--opt-in={o}"));
    }
    v.push("--".into());
    v.push(target.to_owned());
    v
}

/// The text of a command that did not end well: its message, or its JSON, and what it said on stderr when that tells
/// more (the live flow names the backup there).
fn refusal(ran: &Ran) -> String {
    let out = parse_out(&ran.out);
    let message = out.get("message").and_then(Value::as_str);
    let mut text = match message {
        Some(m) => match out.get("reason").and_then(Value::as_str) {
            Some(r) => format!("{m} (reason: {r})"),
            None => m.to_owned(),
        },
        None if ran.out.trim().is_empty() => {
            format!("the command failed (exit code {})", ran.code)
        }
        None => ran.out.trim().to_owned(),
    };
    let err = ran.err.trim();
    if !err.is_empty() && message.is_none() {
        text = format!("{text}\n{err}");
    }
    text
}

/// A copy of the image in a private directory, for the command to read: the bytes that were hashed are the bytes used.
fn private_copy(bytes: &[u8]) -> Result<(Scratch, String), String> {
    let scratch = Scratch::new()?;
    let path = scratch.file("target.bin");
    std::fs::write(&path, bytes).map_err(|e| format!("{path}: {e}"))?;
    Ok((scratch, path))
}

// ---- plan ------------------------------------------------------------------------------------------------------------

/// The dry run of a write and, when it passes, the plan token. `radio_must_be` makes a plan for another radio a
/// refusal before a token is issued.
fn make_plan(
    c: &Ctx,
    port: &str,
    file: &str,
    options: WriteOptions,
    radio_must_be: Option<&str>,
) -> Result<Value, String> {
    let tier = tier(c)?;
    let bytes = read_file(file)?;
    let sha256 = jayt_serial::capture::sha256_hex(&bytes);
    let (_scratch, copy) = private_copy(&bytes)?;
    let ran = c.cli(&write_argv(port, &options, None, &copy));
    if ran.code != OK {
        return Err(refusal(&ran).replace(&copy, file));
    }
    let mut plan = parse_out(&ran.out);
    let seen = |k: &str| plan.get(k).and_then(Value::as_str).map(str::to_owned);
    if seen("status").as_deref() != Some("dry_run") {
        return Err(format!(
            "the dry run did not complete, so there is no plan to write: {}",
            ran.out.trim()
        ));
    }
    let (Some(radio), Some(planned)) = (seen("radio"), seen("target_sha256")) else {
        return Err("the dry run did not say which radio and image it planned".to_owned());
    };
    if planned != sha256 {
        return Err("the dry run planned other bytes than the file holds".to_owned());
    }
    if let Some(want) = radio_must_be {
        if radio != want {
            return Err(format!(
                "{file} is an image of the {radio}; this tool plans {want} writes only"
            ));
        }
    }
    let token = tier.issue(Plan {
        port: port.to_owned(),
        radio: radio.clone(),
        file: file.to_owned(),
        sha256: sha256.clone(),
        options: options.clone(),
        expires: Instant::now(),
    })?;
    let m = plan
        .as_object_mut()
        .ok_or("the dry run gave no JSON object")?;
    m.insert(
        "dry_run".into(),
        "no port was opened and nothing was sent; call radio_write with the plan_token to write"
            .into(),
    );
    m.insert("plan_token".into(), token.into());
    m.insert("token_valid_seconds".into(), tier.lifetime.as_secs().into());
    m.insert("file".into(), file.into());
    m.insert("file_sha256".into(), sha256.into());
    m.insert("port".into(), port.into());
    m.insert(
        "bound_to".into(),
        json!({
            "port": port,
            "radio": radio,
            "file_sha256": planned,
            "all_blocks": options.all_blocks,
            "ex": options.ex,
            "cat": options.cat,
            "opt_ins": options.opt_ins,
        }),
    );
    m.insert("live_writes".into(), LIVE_WRITES.into());
    Ok(plan)
}

fn radio_write_plan(c: &Ctx, a: &Args) -> Result<Value, String> {
    make_plan(c, port_arg(a)?, req_s(a, "file")?, options(a)?, None)
}

fn radio_set_setting(c: &Ctx, a: &Args) -> Result<Value, String> {
    let key = req_s(a, "key")?;
    let value = req_s(a, "value")?;
    let opts = WriteOptions {
        ex: BTreeMap::from([(key.to_owned(), value.to_owned())]),
        ..WriteOptions::default()
    };
    let mut plan = make_plan(c, port_arg(a)?, req_s(a, "file")?, opts, Some("ftx1"))?;
    if let Some(m) = plan.as_object_mut() {
        m.insert("setting".into(), json!({"ex_key": key, "value": value}));
    }
    Ok(plan)
}

// ---- write -----------------------------------------------------------------------------------------------------------

fn radio_write(c: &Ctx, a: &Args) -> Result<Value, String> {
    let tier = tier(c)?;
    let token = req_s(a, "token")?;
    // one write at a time on this server; checked before the token is taken, so a busy server does not burn a token
    let _running = match tier.running.try_lock() {
        Ok(g) => g,
        Err(TryLockError::Poisoned(e)) => e.into_inner(),
        Err(TryLockError::WouldBlock) => {
            return Err("another write is running on this server; wait for it to end. Nothing was opened or sent.".to_owned())
        }
    };
    // from here the token is gone, whatever happens next
    let plan = tier.take(token)?;
    let bytes = read_file(&plan.file)
        .map_err(|e| format!("{e}; the plan token is void. Nothing was opened or sent."))?;
    if jayt_serial::capture::sha256_hex(&bytes) != plan.sha256 {
        return Err(format!(
            "{} has changed since the plan (its sha256 is not the planned one); the plan token is void, plan again. Nothing was opened or sent.",
            plan.file
        ));
    }
    let model = model_of(&plan.radio)?;
    let (_scratch, copy) = private_copy(&bytes)?;
    let ran = c.cli(&write_argv(
        &plan.port,
        &plan.options,
        Some((&tier.backup_dir, model)),
        &copy,
    ));
    if ran.code != OK {
        return Err(format!(
            "{} (exit code {})",
            refusal(&ran).replace(&copy, &plan.file),
            ran.code
        ));
    }
    let mut v = parse_out(&ran.out);
    if let Some(m) = v.as_object_mut() {
        m.insert("file".into(), plan.file.into());
        m.insert("file_sha256".into(), plan.sha256.into());
        m.insert("token".into(), "used".into());
    }
    Ok(v)
}

#[cfg(test)]
#[path = "mcp_write_tests.rs"]
mod tests;
