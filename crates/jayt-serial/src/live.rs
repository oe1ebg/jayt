//! The operations of the command-line tool: identify, read and write (R11).
//!
//! The identify and read machines are built from a **read-path** gate ([`Path::Read`]) of the embedded dictionary, so a
//! frame outside `read_allowlist` (and every set form) is refused inside the machine before it can reach the transport.
//!
//! A write ([`Request::Write`]) is built from a **write-path** gate ([`Path::Write`]) of the embedded dictionary
//! (`write_set`), through the same gate constructors, and run by the same driver. It can only run on a transport the
//! caller passes in ([`run_on_with_sink`]) and that does not reach a radio: the driver refuses a write-path machine on
//! a transport that does ([`DriverError::WritesNotEnabled`]), and the entry that opens a real serial port
//! ([`run_on_port`]) refuses a write request before it opens anything ([`LiveError::WritesNotEnabled`]). These are two
//! independent refusals (AGENTS.md, "Radio safety": the Rust write path stays off real ports until conformance and an
//! owner-present live test; docs/SAFETY.md, "Before the first live write"). A dry run ([`dry_run`]) plans and gates
//! every frame on an offline transport that cannot send.
//!
//! The opt-ins come from the request alone (the caller's explicit flags); nothing here reads an environment variable
//! or a file.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Duration;

use jayt_core::protocol::gate::{Gate, GateError, Path};
use jayt_core::protocol::session::{
    keys_from_seed, Backup, BackupDir, BaudMode, Ft3185Read, Ft3185Write, Ft3185WriteConfig,
    Ftx1Identify, Ftx1Read, Ftx1ReadConfig, Ftx1Write, Ftx1WriteConfig, KeySource, Machine,
    Progress, ReadPlan,
};
use serde_json::{json, Value};

use crate::capture::{Capture, Meta, Outcome};
use crate::driver::{drive_with_progress, DriverError, End};
use crate::hex;
use crate::link::{Link, LinkError, Radio};
use crate::serial::SerialTransport;
use crate::transport::{Transport, TransportError};

/// What to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// FTX-1 identity: the optional baud search, `ID;`, `VE0;`..`VE5;`, A2 and A1.
    Identify { baud: BaudMode },
    /// A read. For the FT-3185 (clone receive) `baud`, `plan`, `ex_keys` and `opt_ins` must be at their defaults.
    Read(ReadRequest),
    /// A write (dry run, or live on a simulated transport only; see the module documentation).
    Write(WriteRequest),
}

/// Where the keys of the FTX-1 block frames come from. The key obscures the payload and is no secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyPlan {
    /// A deterministic generator from this seed.
    Seeded(u64),
    /// These keys in this order (a replay of a recorded session); after the last one the key is 1.
    Fixed(Vec<u8>),
}

impl KeyPlan {
    fn source(&self) -> KeySource {
        match self {
            KeyPlan::Seeded(seed) => keys_from_seed(*seed),
            KeyPlan::Fixed(keys) => {
                let mut keys: VecDeque<u8> = keys.iter().copied().collect();
                Box::new(move || keys.pop_front().unwrap_or(1))
            }
        }
    }
}

/// A write. The target is the radio's own image (FTX-1 `memory_usage` bytes, FT-3185 `image_size` bytes with its model
/// code); the machine refuses any other size or model before it sends anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteRequest {
    pub radio: Radio,
    pub target: Vec<u8>,
    /// Without it the write plans and gates every frame and sends nothing.
    pub live: bool,
    /// Whether the caller has named a directory for the backup (the caller stores it; the machine only asks for it).
    pub backup_dir: BackupDir,
    /// FTX-1: write every planned block, also those the backup says the radio already holds.
    pub all_blocks: bool,
    /// Explicit opt-ins of the write path ([`jayt_core::protocol::write_opt_ins`]).
    pub opt_ins: BTreeSet<String>,
    /// FTX-1: EX items to set (`PP-QQ-RR` -> value).
    pub ex_target: BTreeMap<String, String>,
    /// FTX-1: CAT settings set frames (`KS030;`), with the `cat_settings` opt-in.
    pub cat_target: Vec<Vec<u8>>,
    /// FT-3185: the image read from the same radio immediately before (the caller reads it with a [`Request::Read`]).
    pub backup: Option<Vec<u8>>,
    pub keys: KeyPlan,
    /// FTX-1: the `VE0` version of a backup made in an earlier session; the radio must still report it.
    pub backup_ve0: Option<String>,
    /// FTX-1: override of the restart probe limit (the sequence's value by default).
    pub restart_limit: Option<Duration>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadRequest {
    pub radio: Radio,
    pub baud: BaudMode,
    pub plan: ReadPlan,
    pub ex_keys: Vec<String>,
    /// Explicit opt-ins, each one of `jayt_core::protocol::read_opt_ins`.
    pub opt_ins: BTreeSet<String>,
}

/// Why an operation did not run to one of the machine's endings.
#[derive(Debug, thiserror::Error)]
pub enum LiveError {
    #[error(transparent)]
    Link(#[from] LinkError),
    #[error("gate: {0}")]
    Gate(#[from] GateError),
    #[error("{0}")]
    Machine(#[from] jayt_core::Error),
    #[error("{0}")]
    Transport(#[from] TransportError),
    #[error("{0}")]
    Driver(#[from] DriverError),
    /// A flag the radio or the operation does not take.
    #[error("{0}")]
    Request(String),
    /// A write on a real serial port: refused before anything is opened (docs/SAFETY.md, "Before the first live write").
    #[error(
        "live writes to a radio are not enabled in this build (docs/SAFETY.md, \"Before the first live write\"); \
         nothing was opened or sent"
    )]
    WritesNotEnabled,
}

/// A finished operation: how it ended and everything that crossed the wire.
#[derive(Debug)]
pub struct Run {
    pub radio: Radio,
    pub end: End,
    pub capture: Capture,
    pub meta: Meta,
}

fn baud_json(b: BaudMode) -> Value {
    match b {
        BaudMode::Default => json!("default"),
        BaudMode::Auto => json!("auto"),
        BaudMode::Fixed(n) => json!(n),
    }
}

fn plan_name(p: ReadPlan) -> &'static str {
    match p {
        ReadPlan::Rt => "rt",
        ReadPlan::Adms => "adms",
        ReadPlan::None => "none",
    }
}

impl Run {
    /// The image a read assembled.
    pub fn image(&self) -> Option<&[u8]> {
        match &self.end {
            End::Done(d) => d.image.as_deref(),
            End::Failed(_) => None,
        }
    }

    /// Ended as `completed`.
    pub fn completed(&self) -> bool {
        matches!(&self.end, End::Done(_))
    }

    /// The transcript `outcome` of the run.
    pub fn outcome(&self) -> Outcome {
        match &self.end {
            End::Done(d) => Outcome {
                status: d.status.as_str().to_owned(),
                reason: None,
                image_sha256: d.image.as_deref().map(hex::sha256),
                details: d.details.to_value(),
            },
            End::Failed(f) => {
                let mut details = f.details.to_value();
                if let jayt_core::protocol::session::Failure::Refused { gate: Some(g), .. } =
                    &f.failure
                {
                    details["gate"] = json!(g.to_string());
                }
                Outcome {
                    status: f.failure.status().to_owned(),
                    reason: Some(f.failure.reason().to_owned()),
                    image_sha256: None,
                    details,
                }
            }
        }
    }

    /// The capture as a transcript document.
    pub fn capture_document(&self) -> Value {
        self.capture.to_document(&self.meta, &self.outcome())
    }
}

/// The baud mode a `--baud` text asks for: `auto`, or one of the rates the radio offers.
pub fn parse_baud(text: &str, link: &Link) -> Result<BaudMode, LinkError> {
    if text == "auto" {
        return Ok(BaudMode::Auto);
    }
    let rate: u32 = text
        .parse()
        .map_err(|_| LinkError::Spec(format!("--baud {text:?}: expected auto or a number")))?;
    Ok(BaudMode::Fixed(link.check_baud(rate)?))
}

/// The rate to open the port at: a fixed rate, else the default of the link description.
pub fn open_baud(link: &Link, mode: BaudMode) -> u32 {
    match mode {
        BaudMode::Fixed(n) => n,
        BaudMode::Default | BaudMode::Auto => link.default_baud,
    }
}

impl Request {
    pub fn radio(&self) -> Radio {
        match self {
            Request::Identify { .. } => Radio::Ftx1,
            Request::Read(r) => r.radio,
            Request::Write(w) => w.radio,
        }
    }

    pub fn baud(&self) -> BaudMode {
        match self {
            Request::Identify { baud } => *baud,
            Request::Read(r) => r.baud,
            Request::Write(_) => BaudMode::Default,
        }
    }

    /// Refuse a request the radio cannot serve, before anything is opened.
    pub fn validate(&self) -> Result<(), LiveError> {
        if let Request::Read(r) = self {
            // (the opt-ins of the read path are the ones the FTX-1 read_allowlist names; the FT-3185 clone receive
            // takes none, which is checked below)
            let read = jayt_core::protocol::read_opt_ins("ftx1")?;
            if let Some(k) = r.opt_ins.iter().find(|k| !read.contains(*k)) {
                return Err(LiveError::Request(format!(
                    "opt-in {k:?} does not belong to the read path ({})",
                    read.iter().cloned().collect::<Vec<_>>().join(", ")
                )));
            }
            if r.radio == Radio::Ft3185
                && (r.baud != BaudMode::Default
                    || r.plan != ReadPlan::Rt
                    || !r.ex_keys.is_empty()
                    || !r.opt_ins.is_empty())
            {
                return Err(LiveError::Request(
                    "the FT-3185 clone receive takes no --baud, --plan, --ex or --opt-in"
                        .to_owned(),
                ));
            }
        }
        if let Request::Write(w) = self {
            w.validate()?;
        }
        Ok(())
    }

    fn meta(&self) -> Meta {
        let (opt_ins, args) = match self {
            Request::Identify { baud } => (
                BTreeSet::new(),
                json!({"identify_only": true, "baud": baud_json(*baud), "plan": "none"}),
            ),
            Request::Write(w) => {
                return Meta {
                    radio: w.radio.key().to_owned(),
                    sequence: "jayt_write".to_owned(),
                    path: "write".to_owned(),
                    opt_ins: w.opt_ins.iter().cloned().collect(),
                    args: json!({
                        "live": w.live,
                        "target_sha256": hex::sha256(&w.target),
                        "backup_dir": w.backup_dir == BackupDir::Given,
                        "all_blocks": w.all_blocks,
                        "ex_target": w.ex_target,
                        "cat_target": w
                            .cat_target
                            .iter()
                            .map(|f| String::from_utf8_lossy(f).into_owned())
                            .collect::<Vec<_>>(),
                    }),
                };
            }
            Request::Read(r) if r.radio == Radio::Ft3185 => (BTreeSet::new(), json!({})),
            Request::Read(r) => (
                r.opt_ins.clone(),
                json!({
                    "baud": baud_json(r.baud),
                    "plan": plan_name(r.plan),
                    "ex_keys": r.ex_keys,
                    "cat": r.opt_ins.contains("cat_settings"),
                    "p105": r.opt_ins.contains("p105"),
                }),
            ),
        };
        Meta {
            radio: self.radio().key().to_owned(),
            sequence: "jayt_read".to_owned(),
            path: "read".to_owned(),
            opt_ins: opt_ins.into_iter().collect(),
            args,
        }
    }

    /// The machine, built on a read-path gate.
    fn machine(&self) -> Result<Box<dyn Machine>, LiveError> {
        self.validate()?;
        let radio = self.radio().key();
        Ok(match self {
            Request::Write(w) => w.machine()?,
            Request::Identify { baud } => {
                let gate = Gate::load(radio, Path::Read, &BTreeSet::new(), None)?;
                Box::new(Ftx1Identify::new(gate, *baud)?)
            }
            Request::Read(r) if r.radio == Radio::Ft3185 => {
                let gate = Gate::load(radio, Path::Read, &BTreeSet::new(), None)?;
                Box::new(Ft3185Read::new(gate)?)
            }
            Request::Read(r) => {
                let gate = Gate::load(radio, Path::Read, &r.opt_ins, None)?;
                Box::new(Ftx1Read::new(
                    gate,
                    Ftx1ReadConfig {
                        baud: r.baud,
                        plan: r.plan,
                        ex_keys: r.ex_keys.clone(),
                        cat: r.opt_ins.contains("cat_settings"),
                        p105: r.opt_ins.contains("p105"),
                    },
                )?)
            }
        })
    }
}

impl WriteRequest {
    /// Refuse a write the radio cannot serve, before anything is built or opened.
    pub fn validate(&self) -> Result<(), LiveError> {
        let allowed = jayt_core::protocol::write_opt_ins(self.radio.key())?;
        if let Some(k) = self.opt_ins.iter().find(|k| !allowed.contains(*k)) {
            return Err(LiveError::Request(format!(
                "opt-in {k:?} does not belong to the write path ({})",
                if allowed.is_empty() {
                    "none".to_owned()
                } else {
                    allowed.iter().cloned().collect::<Vec<_>>().join(", ")
                }
            )));
        }
        match self.radio {
            Radio::Ft3185 => {
                if !self.opt_ins.is_empty()
                    || !self.ex_target.is_empty()
                    || !self.cat_target.is_empty()
                    || self.all_blocks
                    || self.backup_ve0.is_some()
                    || self.restart_limit.is_some()
                {
                    return Err(LiveError::Request(
                        "the FT-3185 clone write takes no --opt-in, --ex, --cat or --all-blocks"
                            .to_owned(),
                    ));
                }
            }
            Radio::Ftx1 => {
                if self.backup.is_some() {
                    return Err(LiveError::Request(
                        "the FTX-1 write reads its own backup; none can be passed in".to_owned(),
                    ));
                }
                if !self.cat_target.is_empty() && !self.opt_ins.contains("cat_settings") {
                    return Err(LiveError::Request(
                        "CAT settings need the cat_settings opt-in".to_owned(),
                    ));
                }
            }
        }
        Ok(())
    }

    fn ftx1_machine(&self) -> Result<Ftx1Write, LiveError> {
        let gate = Gate::load("ftx1", Path::Write, &self.opt_ins, None)?;
        Ok(Ftx1Write::new(
            gate,
            Ftx1WriteConfig {
                target: self.target.clone(),
                live: self.live,
                backup_dir: self.backup_dir,
                force: self.all_blocks,
                pmg: false,
                opt_ins: self.opt_ins.clone(),
                ex_target: self.ex_target.clone(),
                cat_target: self.cat_target.clone(),
                backup_ve0: self.backup_ve0.clone(),
                restart_wait: None,
                restart_limit: self.restart_limit,
                keys: self.keys.source(),
            },
        )?)
    }

    fn ft3185_machine(&self) -> Result<Ft3185Write, LiveError> {
        let gate = Gate::load("ft3185", Path::Write, &BTreeSet::new(), Some(&self.target))?;
        Ok(Ft3185Write::new(
            gate,
            Ft3185WriteConfig {
                target: self.target.clone(),
                live: self.live,
                backup: self.backup.clone(),
            },
        )?)
    }

    fn machine(&self) -> Result<Box<dyn Machine>, LiveError> {
        Ok(match self.radio {
            Radio::Ftx1 => Box::new(self.ftx1_machine()?),
            Radio::Ft3185 => Box::new(self.ft3185_machine()?),
        })
    }

    /// The byte ranges `(start, end)` the plan covers, adjacent ones merged: for the FTX-1 the blocks of the planned
    /// regions (which of them a live write sends depends on the backup), for the FT-3185 the clone transfer.
    pub fn planned_ranges(&self) -> Result<Vec<(u32, u32)>, LiveError> {
        self.validate()?;
        let mut raw: Vec<(u32, u32)> = match self.radio {
            Radio::Ftx1 => self
                .ftx1_machine()?
                .planned_blocks()
                .iter()
                .map(|&(a, n)| (a, a + u32::from(n)))
                .collect(),
            Radio::Ft3185 => self
                .ft3185_machine()?
                .planned_ranges()
                .into_iter()
                .filter_map(|(a, b)| Some((u32::try_from(a).ok()?, u32::try_from(b).ok()?)))
                .collect(),
        };
        raw.sort_unstable();
        let mut out: Vec<(u32, u32)> = Vec::new();
        for (a, b) in raw {
            match out.last_mut() {
                Some(last) if a <= last.1 => last.1 = last.1.max(b),
                _ => out.push((a, b)),
            }
        }
        Ok(out)
    }
}

/// Run `request` over `transport` (already open). The capture is kept in the result also when the machine failed.
pub fn run_on<T: Transport + ?Sized>(
    request: &Request,
    transport: &mut T,
) -> Result<Run, LiveError> {
    run_on_with_progress(request, transport, &mut |_| {})
}

/// As [`run_on`], reporting the progress of the sequence to `progress`.
pub fn run_on_with_progress<T: Transport + ?Sized>(
    request: &Request,
    transport: &mut T,
    progress: &mut dyn FnMut(&Progress),
) -> Result<Run, LiveError> {
    // a read path never asks for a backup; a sink that refuses makes sure nothing is stored by accident
    let mut no_backup = |_: &Backup| Err("this operation stores no backup".to_owned());
    run_on_with_sink(request, transport, &mut no_backup, progress)
}

/// As [`run_on_with_progress`], with the caller's sink for the backup a write asks for (`Action::SaveBackup`). The sink
/// must store the backup durably before it returns: the machine sends its first write frame afterwards. A write
/// request runs only on a transport that does not reach a radio (the driver refuses the others).
pub fn run_on_with_sink<T: Transport + ?Sized>(
    request: &Request,
    transport: &mut T,
    save_backup: &mut dyn FnMut(&Backup) -> Result<(), String>,
    progress: &mut dyn FnMut(&Progress),
) -> Result<Run, LiveError> {
    let mut machine = request.machine()?;
    let mut capture = Capture::new();
    let end = drive_with_progress(
        machine.as_mut(),
        transport,
        save_backup,
        &mut capture,
        progress,
    )?;
    Ok(Run {
        radio: request.radio(),
        end,
        capture,
        meta: request.meta(),
    })
}

/// A transport with nothing behind it, for the dry run: every write fails, nothing ever arrives, and the clock only
/// moves when a read waits. A machine that only planned never touches it.
struct Offline {
    now: Duration,
}

impl Transport for Offline {
    fn write_all(&mut self, _: &[u8]) -> Result<(), TransportError> {
        Err(TransportError::Gone("offline (dry run)".to_owned()))
    }
    fn read(&mut self, _: &mut [u8], timeout: Duration) -> Result<usize, TransportError> {
        self.now += timeout;
        Ok(0)
    }
    fn set_baud(&mut self, _: u32) -> Result<(), TransportError> {
        Err(TransportError::Gone("offline (dry run)".to_owned()))
    }
    fn now(&self) -> Duration {
        self.now
    }
    fn close(&mut self) {}
    fn reaches_radio(&self) -> bool {
        false
    }
}

/// The dry run of a write: plan every frame, run each through the write-path gate, send nothing and open nothing.
/// `request.live` is ignored (the plan is always a dry run). An FT-3185 write without a backup plans against the target
/// itself in its place (the dry run never talks to the radio; the real backup is read in the live flow).
pub fn dry_run(request: &WriteRequest) -> Result<Run, LiveError> {
    let mut w = request.clone();
    w.live = false;
    if w.radio == Radio::Ft3185 && w.backup.is_none() {
        w.backup = Some(w.target.clone());
    }
    let mut offline = Offline {
        now: Duration::ZERO,
    };
    run_on(&Request::Write(w), &mut offline)
}

/// Open the port the caller named, with the settings of the radio's link description, and run `request` on it.
/// Nothing is picked: `port` is the explicit `--port`. A write request is refused before the port is opened.
pub fn run_on_port(request: &Request, port: &str) -> Result<Run, LiveError> {
    run_on_port_with_progress(request, port, &mut |_| {})
}

/// The second refusal, independent of the driver's: a write request reaches a real port only for a radio of
/// `jayt_core::protocol::LIVE_WRITE_RADIOS` (the one place). Checked before anything is opened.
fn refuse_write_on_port(request: &Request) -> Result<(), LiveError> {
    refuse_write_unless(request, |r| {
        jayt_core::protocol::live_writes_allowed(Some(r))
    })
}

/// The check of [`refuse_write_on_port`] with the policy as an argument, so the refusal stays tested while every radio
/// is enabled.
fn refuse_write_unless(
    request: &Request,
    allowed: impl Fn(Radio) -> bool,
) -> Result<(), LiveError> {
    match request {
        Request::Write(w) if !allowed(w.radio) => Err(LiveError::WritesNotEnabled),
        _ => Ok(()),
    }
}

/// As [`run_on_port`], reporting the progress of the sequence to `progress`. A write that asks to store a backup fails
/// here (no sink); use [`run_on_port_with_sink`].
pub fn run_on_port_with_progress(
    request: &Request,
    port: &str,
    progress: &mut dyn FnMut(&Progress),
) -> Result<Run, LiveError> {
    let mut no_backup = |_: &Backup| Err("this operation stores no backup".to_owned());
    run_on_port_with_sink(request, port, &mut no_backup, progress)
}

/// As [`run_on_port_with_progress`], with the sink that stores the backup an FTX-1 write hands over before its first
/// write frame. The write refusal of [`refuse_write_on_port`] comes before anything is opened.
pub fn run_on_port_with_sink(
    request: &Request,
    port: &str,
    save_backup: &mut dyn FnMut(&Backup) -> Result<(), String>,
    progress: &mut dyn FnMut(&Progress),
) -> Result<Run, LiveError> {
    refuse_write_on_port(request)?;
    request.validate()?;
    let link = Link::for_radio(request.radio())?;
    let mut transport = SerialTransport::open(port, &link, open_baud(&link, request.baud()))?;
    run_on_with_sink(request, &mut transport, save_backup, progress)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{ScriptedTransport, Step};

    fn read(radio: Radio) -> ReadRequest {
        ReadRequest {
            radio,
            baud: BaudMode::Default,
            plan: ReadPlan::Rt,
            ex_keys: vec![],
            opt_ins: BTreeSet::new(),
        }
    }

    #[test]
    fn baud_texts() {
        let link = Link::for_radio(Radio::Ftx1).unwrap();
        assert_eq!(parse_baud("auto", &link).unwrap(), BaudMode::Auto);
        assert_eq!(parse_baud("9600", &link).unwrap(), BaudMode::Fixed(9600));
        assert!(parse_baud("1234", &link).is_err());
        assert!(parse_baud("fast", &link).is_err());
        assert_eq!(open_baud(&link, BaudMode::Fixed(9600)), 9600);
        assert_eq!(open_baud(&link, BaudMode::Auto), link.default_baud);
        assert_eq!(open_baud(&link, BaudMode::Default), link.default_baud);
    }

    #[test]
    fn requests_are_validated_before_anything_opens() {
        let mut r = read(Radio::Ftx1);
        assert!(Request::Read(r.clone()).validate().is_ok());
        r.opt_ins.insert("cat_settings".into());
        r.opt_ins.insert("p105".into());
        assert!(Request::Read(r.clone()).validate().is_ok());
        for bad in ["link_change", "rt_extra", "nonsense"] {
            let mut r = read(Radio::Ftx1);
            r.opt_ins.insert(bad.into());
            let e = Request::Read(r).validate().unwrap_err();
            assert!(e.to_string().contains("read path"), "{bad}: {e}");
        }
        let mut c = read(Radio::Ft3185);
        assert!(Request::Read(c.clone()).validate().is_ok());
        c.baud = BaudMode::Auto;
        assert!(Request::Read(c.clone()).validate().is_err());
        let mut c = read(Radio::Ft3185);
        c.plan = ReadPlan::Adms;
        assert!(Request::Read(c).validate().is_err());
        let mut c = read(Radio::Ft3185);
        c.ex_keys.push("01-01-01".into());
        assert!(Request::Read(c).validate().is_err());
        let mut c = read(Radio::Ft3185);
        c.opt_ins.insert("p105".into());
        assert!(Request::Read(c).validate().is_err());
        assert!(Request::Identify {
            baud: BaudMode::Auto
        }
        .validate()
        .is_ok());
    }

    #[test]
    fn meta_describes_the_request() {
        let m = Request::Identify {
            baud: BaudMode::Fixed(9600),
        }
        .meta();
        assert_eq!((m.radio.as_str(), m.path.as_str()), ("ftx1", "read"));
        assert_eq!(m.args["identify_only"], true);
        assert_eq!(m.args["baud"], 9600);
        let mut r = read(Radio::Ftx1);
        r.opt_ins.insert("p105".into());
        r.plan = ReadPlan::Adms;
        r.ex_keys.push("01-01-01".into());
        let m = Request::Read(r).meta();
        assert_eq!(m.opt_ins, ["p105"]);
        assert_eq!(m.args["plan"], "adms");
        assert_eq!(m.args["p105"], true);
        assert_eq!(m.args["cat"], false);
        assert_eq!(m.args["baud"], "default");
        let m = Request::Read(read(Radio::Ft3185)).meta();
        assert_eq!(m.radio, "ft3185");
        assert_eq!(m.args, json!({}));
        for (p, n) in [(ReadPlan::None, "none"), (ReadPlan::Rt, "rt")] {
            assert_eq!(plan_name(p), n);
        }
        assert_eq!(baud_json(BaudMode::Auto), "auto");
    }

    #[test]
    fn a_radio_that_goes_away_fails_the_identify_and_keeps_the_capture() {
        let id = crate::hex::decode("49 44 3b").unwrap();
        // the machine drains first, then sends ID; the radio disconnects instead of answering
        let mut t = ScriptedTransport::new(vec![
            Step::Host {
                data: id,
                lost: false,
            },
            Step::Disconnect,
        ]);
        let run = run_on(
            &Request::Identify {
                baud: BaudMode::Default,
            },
            &mut t,
        )
        .unwrap();
        assert!(t.violations().is_empty(), "{:?}", t.violations());
        assert!(!run.completed());
        assert!(run.image().is_none());
        let o = run.outcome();
        assert_eq!(
            (o.status.as_str(), o.reason.as_deref()),
            ("aborted", Some("disconnect"))
        );
        let doc = run.capture_document();
        assert_eq!(doc["events"].as_array().unwrap().len(), 2);
        assert_eq!(doc["events"][1]["event"], "disconnect");
        assert!(t.is_closed());
    }

    #[test]
    fn a_lost_write_fails_the_read_too() {
        let mut t = ScriptedTransport::new(vec![Step::Host {
            data: b"ID;".to_vec(),
            lost: true,
        }]);
        let run = run_on(&Request::Read(read(Radio::Ftx1)), &mut t).unwrap();
        assert_eq!(run.outcome().reason.as_deref(), Some("disconnect"));
        assert!(run.capture.events()[0].lost);
    }

    #[test]
    fn a_clone_receive_that_hears_nothing_times_out() {
        let mut t = ScriptedTransport::new(vec![]);
        let run = run_on(&Request::Read(read(Radio::Ft3185)), &mut t).unwrap();
        let o = run.outcome();
        assert_eq!(
            (o.status.as_str(), o.reason.as_deref()),
            ("aborted", Some("timeout"))
        );
        // the wait for the first frame is 300 s of the virtual clock, and no real time passed
        assert!(t.now().as_secs() >= 300);
    }

    #[test]
    fn a_bad_request_never_reaches_the_machine() {
        let mut r = read(Radio::Ftx1);
        r.opt_ins.insert("link_change".into());
        let mut t = ScriptedTransport::new(vec![]);
        assert!(matches!(
            run_on(&Request::Read(r), &mut t),
            Err(LiveError::Request(_))
        ));
        assert!(t.violations().is_empty() && t.now().is_zero());
        let mut r = read(Radio::Ftx1);
        r.ex_keys.push("not-an-ex-key".into());
        assert!(matches!(
            run_on(&Request::Read(r), &mut t),
            Err(LiveError::Machine(_))
        ));
    }

    #[test]
    fn a_port_that_does_not_exist_is_a_transport_error() {
        let name = if cfg!(windows) {
            "COM9999"
        } else {
            "/dev/jayt-no-such-port"
        };
        let e = run_on_port(
            &Request::Identify {
                baud: BaudMode::Default,
            },
            name,
        )
        .unwrap_err();
        assert!(matches!(e, LiveError::Transport(_)), "{e}");
        let mut r = read(Radio::Ft3185);
        r.baud = BaudMode::Auto;
        let e = run_on_port(&Request::Read(r), name).unwrap_err();
        assert!(
            matches!(e, LiveError::Request(_)),
            "validated before opening: {e}"
        );
    }

    // ---- the write request ------------------------------------------------------------------------------------

    use jayt_core::protocol::frames::Ft3185Frames;

    fn ftx1_write() -> WriteRequest {
        WriteRequest {
            radio: Radio::Ftx1,
            target: vec![0; 129_011],
            live: false,
            backup_dir: BackupDir::Missing,
            all_blocks: false,
            opt_ins: BTreeSet::new(),
            ex_target: BTreeMap::new(),
            cat_target: vec![],
            backup: None,
            keys: KeyPlan::Seeded(7),
            backup_ve0: None,
            restart_limit: None,
        }
    }

    fn ft3185_image() -> Vec<u8> {
        let f = Ft3185Frames::load().unwrap();
        let mut image = vec![0u8; f.image_size];
        image[..f.model_code.len()].copy_from_slice(f.model_code.as_bytes());
        image
    }

    fn ft3185_write() -> WriteRequest {
        WriteRequest {
            radio: Radio::Ft3185,
            target: ft3185_image(),
            ..ftx1_write()
        }
    }

    /// A transport that must never be touched: any call but `reaches_radio` and `close` panics. It stands for a real
    /// port.
    struct RealPort;

    impl Transport for RealPort {
        fn write_all(&mut self, _: &[u8]) -> Result<(), TransportError> {
            panic!("a write reached the port")
        }
        fn read(&mut self, _: &mut [u8], _: Duration) -> Result<usize, TransportError> {
            panic!("the port was read")
        }
        fn set_baud(&mut self, _: u32) -> Result<(), TransportError> {
            panic!("the rate of the port was changed")
        }
        fn now(&self) -> Duration {
            panic!("the clock of the port was read")
        }
        fn close(&mut self) {}
        fn reaches_radio(&self) -> bool {
            true
        }
    }

    #[test]
    fn the_write_opt_ins_are_the_core_ones_and_validation_refuses_what_the_core_refuses() {
        use jayt_core::protocol::write_opt_ins;
        let ftx1: Vec<String> = write_opt_ins("ftx1").unwrap().into_iter().collect();
        assert_eq!(ftx1, ["cat_settings", "link_change", "rt_extra"]);
        assert!(write_opt_ins("ft3185").unwrap().is_empty());
        for radio in Radio::ALL {
            let allowed = write_opt_ins(radio.key()).unwrap();
            let mut keys: Vec<&str> = allowed.iter().map(String::as_str).collect();
            keys.extend(["p105", "nonsense", ""]);
            for key in keys {
                let mut w = match radio {
                    Radio::Ftx1 => ftx1_write(),
                    Radio::Ft3185 => ft3185_write(),
                };
                w.opt_ins.insert(key.to_owned());
                let refused_by_core = !allowed.contains(key);
                let e = w.validate();
                if refused_by_core {
                    let e = e.unwrap_err().to_string();
                    assert!(e.contains("write path"), "{radio:?} {key:?}: {e}");
                } else if radio == Radio::Ftx1 {
                    assert!(e.is_ok(), "{radio:?} {key:?}");
                }
            }
        }
    }

    #[test]
    fn write_requests_are_validated_before_anything_is_built() {
        assert!(Request::Write(ftx1_write()).validate().is_ok());
        assert!(Request::Write(ft3185_write()).validate().is_ok());
        for bad in ["p105", "nonsense"] {
            let mut w = ftx1_write();
            w.opt_ins.insert(bad.into());
            let e = Request::Write(w).validate().unwrap_err();
            assert!(e.to_string().contains("write path"), "{bad}: {e}");
        }
        for key in ["cat_settings", "link_change", "rt_extra"] {
            let mut w = ftx1_write();
            w.opt_ins.insert(key.into());
            assert!(w.validate().is_ok(), "{key}");
        }
        // CAT settings need their opt-in
        let mut w = ftx1_write();
        w.cat_target.push(b"KS030;".to_vec());
        assert!(w
            .validate()
            .unwrap_err()
            .to_string()
            .contains("cat_settings"));
        w.opt_ins.insert("cat_settings".into());
        assert!(w.validate().is_ok());
        // the FTX-1 reads its own backup
        let mut w = ftx1_write();
        w.backup = Some(vec![0]);
        assert!(w.validate().is_err());
        // the FT-3185 clone write takes none of the FTX-1 options
        let tweaks: [fn(&mut WriteRequest); 6] = [
            |w| {
                w.opt_ins.insert("rt_extra".into());
            },
            |w| {
                w.ex_target.insert("01-01-01".into(), "+05".into());
            },
            |w| w.cat_target.push(b"KS030;".to_vec()),
            |w| w.all_blocks = true,
            |w| w.backup_ve0 = Some("0110".into()),
            |w| w.restart_limit = Some(Duration::from_secs(1)),
        ];
        for tweak in tweaks {
            let mut w = ft3185_write();
            tweak(&mut w);
            assert!(w.validate().is_err());
        }
    }

    #[test]
    fn a_dry_run_plans_every_frame_and_sends_nothing() {
        let mut w = ftx1_write();
        w.live = true; // ignored: a dry run is always dry
        w.ex_target.insert("01-01-01".into(), "+05".into());
        let run = dry_run(&w).unwrap();
        assert!(run.completed());
        let o = run.outcome();
        assert_eq!(o.status, "dry_run");
        assert!(o.details["planned_blocks"].as_u64().unwrap() > 0);
        assert_eq!(o.details["planned_ex"], 1);
        assert_eq!(o.details["planned_cat"], 0);
        assert!(run.capture.events().is_empty(), "nothing was sent");
        assert_eq!(
            (run.meta.sequence.as_str(), run.meta.path.as_str()),
            ("jayt_write", "write")
        );
        assert_eq!(
            run.meta.args["live"], false,
            "the plan is a dry run whatever was asked"
        );

        // the FT-3185 plans against the target when it has no backup yet
        let run = dry_run(&ft3185_write()).unwrap();
        let o = run.outcome();
        assert_eq!(o.status, "dry_run");
        assert!(o.details["planned_frames"].as_u64().unwrap() > 0);
        assert!(run.capture.events().is_empty());
    }

    #[test]
    fn a_dry_run_shows_what_the_machine_refuses() {
        // a CAT link item without its opt-in
        let mut w = ftx1_write();
        w.ex_target.insert("03-01-05".into(), "1".into());
        let o = dry_run(&w).unwrap().outcome();
        assert_eq!(
            (o.status.as_str(), o.reason.as_deref()),
            ("refused", Some("link_change"))
        );
        w.opt_ins.insert("link_change".into());
        assert_eq!(dry_run(&w).unwrap().outcome().status, "dry_run");
        // a target of the wrong size, and an image of another model
        let mut w = ftx1_write();
        w.target.pop();
        let o = dry_run(&w).unwrap().outcome();
        assert_eq!(o.reason.as_deref(), Some("target_size"));
        let mut w = ft3185_write();
        w.target[0] ^= 0xFF;
        let o = dry_run(&w).unwrap().outcome();
        assert_eq!(o.reason.as_deref(), Some("wrong_model"));
        // a bad request never reaches the machine
        let mut w = ftx1_write();
        w.opt_ins.insert("p105".into());
        assert!(matches!(dry_run(&w), Err(LiveError::Request(_))));
    }

    #[test]
    fn only_the_live_write_radios_reach_a_real_port() {
        // no test opens a port: the entry's check is tested on its own, without the open behind it
        for w in [ftx1_write(), ft3185_write()] {
            assert!(refuse_write_on_port(&Request::Write(w)).is_ok());
        }
        // the refusal itself, with a policy that enables no radio (a radio not in LIVE_WRITE_RADIOS)
        for w in [ftx1_write(), ft3185_write()] {
            let e = refuse_write_unless(&Request::Write(w), |_| false).unwrap_err();
            assert!(matches!(e, LiveError::WritesNotEnabled), "{e}");
            assert!(e.to_string().contains("Before the first live write"), "{e}");
        }

        // the driver lets both radios' write machines through: each goes on to use the port, which this test port
        // forbids (it panics on any use), so the panic proves the refusal was passed and nothing else
        let mut ftx1 = ftx1_write();
        ftx1.live = true;
        ftx1.backup_dir = BackupDir::Given;
        let mut ft3185 = ft3185_write();
        ft3185.live = true;
        ft3185.backup = Some(ft3185_image());
        for w in [ftx1, ft3185] {
            let used = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut sink = |_: &Backup| Ok(());
                let _ = run_on_with_sink(&Request::Write(w), &mut RealPort, &mut sink, &mut |_| {});
            }))
            .unwrap_err();
            let why = used
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| used.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            assert!(
                why.contains("the port") || why.contains("of the port"),
                "{why}"
            );
        }
    }

    #[test]
    fn a_live_write_on_a_silent_simulated_radio_aborts_and_keeps_the_capture() {
        let mut w = ftx1_write();
        w.live = true;
        w.backup_dir = BackupDir::Given;
        let mut t = ScriptedTransport::new(vec![]);
        let mut stored = 0;
        let mut sink = |_: &Backup| {
            stored += 1;
            Ok(())
        };
        let run = run_on_with_sink(&Request::Write(w), &mut t, &mut sink, &mut |_| {}).unwrap();
        // the script holds no frame, so the first one the machine sends is a violation and counts as a lost write
        assert!(!run.completed());
        assert_eq!(run.outcome().status, "aborted");
        assert!(!t.violations().is_empty());
        assert_eq!(stored, 0, "no backup was asked for before the identity");
    }

    #[test]
    fn the_key_plans_are_deterministic() {
        let mut fixed = KeyPlan::Fixed(vec![5, 9]).source();
        assert_eq!((fixed(), fixed(), fixed(), fixed()), (5, 9, 1, 1));
        let (mut a, mut b) = (KeyPlan::Seeded(3).source(), KeyPlan::Seeded(3).source());
        let run: Vec<u8> = (0..64).map(|_| a()).collect();
        assert!(run.iter().all(|k| *k != 0));
        assert_eq!(run, (0..64).map(|_| b()).collect::<Vec<u8>>());
        let mut c = KeyPlan::Seeded(4).source();
        assert_ne!(run, (0..64).map(|_| c()).collect::<Vec<u8>>());
    }

    #[test]
    fn the_plan_ranges_are_merged_ordered_and_inside_the_image() {
        let w = ftx1_write();
        let ranges = w.planned_ranges().unwrap();
        assert!(!ranges.is_empty());
        assert!(ranges.iter().all(|&(a, b)| a < b && b <= 129_011));
        assert!(ranges.windows(2).all(|p| p[0].1 < p[1].0), "{ranges:?}");
        let ft = ft3185_write().planned_ranges().unwrap();
        assert!(!ft.is_empty());
        assert!(ft.windows(2).all(|p| p[0].1 < p[1].0), "{ft:?}");
        let mut bad = ftx1_write();
        bad.opt_ins.insert("p105".into());
        assert!(bad.planned_ranges().is_err());
    }

    #[test]
    fn a_write_request_describes_itself_in_the_capture() {
        let mut w = ftx1_write();
        w.opt_ins.insert("cat_settings".into());
        w.cat_target.push(b"KS030;".to_vec());
        w.backup_dir = BackupDir::Given;
        let m = Request::Write(w).meta();
        assert_eq!(m.opt_ins, ["cat_settings"]);
        assert_eq!(m.args["backup_dir"], true);
        assert_eq!(m.args["cat_target"], json!(["KS030;"]));
        assert_eq!(m.args["target_sha256"].as_str().unwrap().len(), 64);
        assert_eq!(Request::Write(ft3185_write()).meta().radio, "ft3185");
        assert_eq!(Request::Write(ftx1_write()).baud(), BaudMode::Default);
    }
}
