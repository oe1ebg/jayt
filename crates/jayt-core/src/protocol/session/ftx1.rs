//! The FTX-1 machines: identify, full image read, write (`jayt_read` and `jayt_write` of `protocol_ftx1.json`).
//!
//! Each machine follows its sequence step by step; where the sequence is silent the reference host
//! (`tools/protocol_host.py`, which produced `conformance/protocol/`) decided and the transcripts pin the result:
//!
//! * an ASCII answer is awaited by prefix; a frame with another prefix is skipped (resync), `?;` ends the wait with an
//!   error, the end of the wait leaves the value unset;
//! * a block answer is collected until it is complete or the line is idle for `max(0.15 s, 30 character times)`;
//! * a read never retries; the backup read of a write retries a block once after a drain;
//! * the write sends nothing before the identity checks passed and the caller stored the backup.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde_json::{json, Map, Value};

use super::super::frames::{parse_keyed, Ftx1Frames};
use super::super::gate::{Gate, Path};
use super::io::{run, Ascii, Core, Flow, Resp};
use super::params::{Ftx1Params, IdTiming};
use super::{Abort, Action, Backup, KeySource, Machine, Refuse, Status};
use crate::error::{Error, Result};

/// The unit that is the main unit of the radio (`VE0;`, the restart probe).
const MAIN_UNIT: u8 = 0;

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

fn to_latin1(text: &str) -> Option<Vec<u8>> {
    text.chars()
        .map(|c| u8::try_from(u32::from(c)).ok())
        .collect()
}

fn request(msg: impl Into<String>) -> Error {
    Error::Request(msg.into())
}

fn idle(p: &Ftx1Params, c: &Core) -> Duration {
    p.idle_floor
        .max(c.line_time(usize::try_from(p.idle_chars).unwrap_or(usize::MAX)))
}

// ---- configuration ---------------------------------------------------------------------------------------------------

/// How the serial rate is chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaudMode {
    /// The default rate of the link description.
    Default,
    Fixed(u32),
    /// The baud search over the candidates of the read sequence.
    Auto,
}

/// Which blocks a read fetches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadPlan {
    /// The whole image in blocks of the maximum length (126 requests).
    Rt,
    /// Only the regions the ADMS-19 reads (the default write regions).
    Adms,
    /// No image: identity and the optional reads only.
    None,
}

/// What a read does.
#[derive(Debug, Clone)]
pub struct Ftx1ReadConfig {
    pub baud: BaudMode,
    pub plan: ReadPlan,
    /// EX keys to read (`PP-QQ-RR`), after the image.
    pub ex_keys: Vec<String>,
    /// The CAT settings reads (the gate needs the `cat_settings` opt-in).
    pub cat: bool,
    /// The P1 05 reads (the gate needs the `p105` opt-in).
    pub p105: bool,
}

impl Default for Ftx1ReadConfig {
    fn default() -> Self {
        Ftx1ReadConfig {
            baud: BaudMode::Default,
            plan: ReadPlan::Rt,
            ex_keys: Vec::new(),
            cat: false,
            p105: false,
        }
    }
}

/// Whether the caller names a directory for the backup of a write (any location the user chooses, a repository
/// included). The machine refuses a live write while it is [`BackupDir::Missing`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackupDir {
    Missing,
    Given,
}

/// What a write does.
pub struct Ftx1WriteConfig {
    /// The image to write, `memory_usage` bytes.
    pub target: Vec<u8>,
    /// Without it the write plans and gates every frame and sends nothing (dry run).
    pub live: bool,
    pub backup_dir: BackupDir,
    /// Write every planned block, also those the backup says the radio already holds.
    pub force: bool,
    /// Include the PMG region.
    pub pmg: bool,
    /// The opt-ins the gate was built with (they decide which regions are planned and which EX keys are admitted).
    pub opt_ins: BTreeSet<String>,
    /// EX items to set (`PP-QQ-RR` -> value).
    pub ex_target: BTreeMap<String, String>,
    /// CAT settings set frames (`KS030;`), with the `cat_settings` opt-in.
    pub cat_target: Vec<Vec<u8>>,
    /// The `VE0` version of a backup made in an earlier session; the radio must still report it.
    pub backup_ve0: Option<String>,
    /// Override of the restart wait and the restart probe limit (the sequence's values by default).
    pub restart_wait: Option<Duration>,
    pub restart_limit: Option<Duration>,
    /// The keys of the block writes and of the read-back reads.
    pub keys: KeySource,
}

// ---- identity --------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IdSt {
    BaudDrain(usize),
    BaudProbe(usize),
    FirstDrain,
    Id,
    Ve(u8),
    InfoDrain,
    A2,
    Between1,
    A1,
    Between2,
}

/// The identity steps: optional baud search, `ID;`, `VE0;`..`VE5;`, A2, A1.
struct Ident {
    st: IdSt,
    mode: BaudMode,
    t: IdTiming,
    /// A radio that is not an FTX-1 refuses (write) instead of aborting (read).
    refuse_wrong: bool,
    ve: Map<String, Value>,
    variant_kind: Ascii,
    baud_probe: Duration,
    baud_drain: Duration,
}

/// What a step of a sub-flow did.
enum Step {
    Pending,
    Complete,
}

impl Ident {
    fn new(mode: BaudMode, t: IdTiming, p: &Ftx1Params, refuse_wrong: bool) -> Ident {
        Ident {
            st: IdSt::FirstDrain,
            mode,
            t,
            refuse_wrong,
            ve: Map::new(),
            variant_kind: Ascii::None,
            baud_probe: p.read.baud_probe,
            baud_drain: p.read.baud_drain,
        }
    }

    fn begin(&mut self, c: &mut Core, p: &Ftx1Params) -> Option<()> {
        match self.mode {
            BaudMode::Auto => {
                c.set_baud(p.baud_candidates[0]);
                c.drain(self.baud_drain);
                self.st = IdSt::BaudDrain(0);
            }
            BaudMode::Fixed(b) => {
                c.set_baud(b);
                self.first_drain(c);
            }
            BaudMode::Default => {
                c.set_baud(p.default_baud);
                self.first_drain(c);
            }
        }
        Some(())
    }

    fn first_drain(&mut self, c: &mut Core) {
        c.drain(self.t.first_drain);
        self.st = IdSt::FirstDrain;
    }

    fn wrong_radio(&self, c: &mut Core) -> Option<Step> {
        if self.refuse_wrong {
            c.refuse(Refuse::WrongRadio);
        } else {
            c.abort(Abort::WrongRadio);
        }
        None
    }

    fn ask_unit(&mut self, c: &mut Core, f: &Ftx1Frames, unit: u8) -> Option<Step> {
        c.send(f.ve_request(unit))?;
        c.ascii(format!("VE{unit}").as_bytes(), self.t.ve);
        self.st = IdSt::Ve(unit);
        Some(Step::Pending)
    }

    /// `None`: the sequence ended (the core holds the ending).
    fn on(&mut self, c: &mut Core, f: &Ftx1Frames, p: &Ftx1Params, resp: Resp) -> Option<Step> {
        match (self.st, resp) {
            (IdSt::BaudDrain(i), Resp::Drained(_)) => {
                c.send(f.ve_request(MAIN_UNIT))?;
                c.ascii(b"VE0", self.baud_probe);
                self.st = IdSt::BaudProbe(i);
            }
            (IdSt::BaudProbe(i), Resp::Ascii(a)) => {
                if matches!(a, Ascii::Got(_)) {
                    c.details.set("baud", c.baud);
                    self.first_drain(c);
                } else if let Some(next) = p.baud_candidates.get(i + 1) {
                    c.set_baud(*next);
                    c.drain(self.baud_drain);
                    self.st = IdSt::BaudDrain(i + 1);
                } else {
                    c.abort(Abort::NoAnswer);
                    return None;
                }
            }
            (IdSt::FirstDrain, Resp::Drained(_)) => {
                c.send(f.id_request.clone())?;
                c.ascii(b"ID", self.t.id);
                self.st = IdSt::Id;
            }
            (IdSt::Id, Resp::Ascii(a)) => {
                match &a {
                    Ascii::Got(frame) => {
                        c.details.set("id", latin1(&frame[2..frame.len() - 1]));
                        if *frame != f.id_answer() {
                            return self.wrong_radio(c);
                        }
                    }
                    _ => c.details.set("id", Value::Null),
                }
                return self.ask_unit(c, f, 0);
            }
            (IdSt::Ve(unit), Resp::Ascii(a)) => {
                let version = match &a {
                    Ascii::Got(frame) => json!(latin1(&frame[3..frame.len() - 1])),
                    _ => Value::Null,
                };
                self.ve.insert(unit.to_string(), version);
                c.details.set("ve", Value::Object(self.ve.clone()));
                if unit == p.variant_unit {
                    self.variant_kind = a;
                }
                if unit + 1 < p.unit_count {
                    return self.ask_unit(c, f, unit + 1);
                }
                c.details.set(
                    "variant",
                    match self.variant_kind {
                        Ascii::Got(_) => "optima",
                        Ascii::Error => "field",
                        Ascii::None => "unknown",
                    },
                );
                c.drain(self.t.before_info);
                self.st = IdSt::InfoDrain;
            }
            (IdSt::InfoDrain, Resp::Drained(_)) => {
                c.send(f.a2_request.clone())?;
                c.upto(f.a2_answer_size, self.t.a2, idle(p, c));
                self.st = IdSt::A2;
            }
            (IdSt::A2, Resp::Upto(buf)) => {
                let model = f.parse_a2(&buf).map(|(m, _)| m);
                c.details
                    .set("model", model.map_or(Value::Null, Value::from));
                c.drain(self.t.between);
                self.st = IdSt::Between1;
            }
            (IdSt::Between1, Resp::Drained(_)) => {
                c.send(f.a1_request.clone())?;
                c.upto(f.a1_answer_size, self.t.a1, idle(p, c));
                self.st = IdSt::A1;
            }
            (IdSt::A1, Resp::Upto(buf)) => {
                let usage = f.parse_a1(&buf);
                c.details
                    .set("usage", usage.map_or(Value::Null, Value::from));
                c.drain(self.t.between);
                self.st = IdSt::Between2;
            }
            (IdSt::Between2, Resp::Drained(_)) => return Some(Step::Complete),
            _ => {}
        }
        Some(Step::Pending)
    }
}

/// Model and usage the radio gave, against the spec's: the checks that follow the identity steps.
fn identity_mismatch(c: &Core, f: &Ftx1Frames) -> Option<Abort> {
    let model = c.details.get("model").and_then(Value::as_str);
    let usage = c.details.get("usage").and_then(Value::as_u64);
    let (Some(model), Some(usage)) = (model, usage) else {
        return Some(Abort::NoAnswer);
    };
    if model != f.model_code {
        return Some(Abort::ModelMismatch);
    }
    if usage != u64::from(f.usage) {
        return Some(Abort::UsageMismatch);
    }
    None
}

// ---- block reads -----------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BSt {
    Answer,
    RetryDrain,
    Pause,
}

enum BStep {
    Pending,
    Done,
    Failed(Abort),
    /// The core ended the sequence (a refused frame).
    Ended,
}

/// A run of block reads: send, collect the answer, check it, pause or retry.
struct Blocks {
    plan: Vec<(u32, u16)>,
    i: usize,
    attempt: u32,
    retries: u32,
    timeout: Duration,
    retry_drain: Duration,
    pause: Option<Duration>,
    /// `None`: a fresh key from the key source for every block.
    fixed_key: Option<u8>,
    cur_key: u8,
    st: BSt,
    pieces: Vec<Vec<u8>>,
    /// The phase named in the progress reports.
    phase: &'static str,
}

impl Blocks {
    /// Name the phase of the progress reports (default `read`).
    fn phased(mut self, phase: &'static str) -> Blocks {
        self.phase = phase;
        self
    }

    fn new(plan: Vec<(u32, u16)>, timeout: Duration, fixed_key: Option<u8>) -> Blocks {
        Blocks {
            plan,
            i: 0,
            attempt: 0,
            retries: 0,
            timeout,
            retry_drain: Duration::ZERO,
            pause: None,
            fixed_key,
            cur_key: 0,
            st: BSt::Answer,
            pieces: Vec::new(),
            phase: "read",
        }
    }

    fn next(
        &mut self,
        c: &mut Core,
        f: &Ftx1Frames,
        p: &Ftx1Params,
        keys: &mut KeySource,
    ) -> BStep {
        let Some(&(addr, n)) = self.plan.get(self.i) else {
            return BStep::Done;
        };
        self.cur_key = match self.fixed_key {
            Some(k) => k,
            None => keys().max(1),
        };
        self.send(c, f, p, addr, n)
    }

    fn send(&mut self, c: &mut Core, f: &Ftx1Frames, p: &Ftx1Params, addr: u32, n: u16) -> BStep {
        if c.send(f.a0r_request(addr, n, self.cur_key)).is_none() {
            return BStep::Ended;
        }
        let first = self.timeout + c.line_time(f.read_answer_size);
        c.upto(f.read_answer_size, first, idle(p, c));
        self.st = BSt::Answer;
        BStep::Pending
    }

    fn on(
        &mut self,
        c: &mut Core,
        f: &Ftx1Frames,
        p: &Ftx1Params,
        keys: &mut KeySource,
        resp: Resp,
    ) -> BStep {
        match (self.st, resp) {
            (BSt::Answer, Resp::Upto(buf)) => {
                let (addr, n) = self.plan[self.i];
                match parse_block(f, &buf, addr, n) {
                    Ok(data) => {
                        self.pieces.push(data);
                        self.i += 1;
                        self.attempt = 0;
                        c.progress(self.phase, "blocks", self.i, self.plan.len());
                        if let Some(d) = self.pause {
                            c.sleep(d);
                            self.st = BSt::Pause;
                            BStep::Pending
                        } else {
                            self.next(c, f, p, keys)
                        }
                    }
                    Err(_) if self.attempt < self.retries => {
                        self.attempt += 1;
                        c.drain(self.retry_drain);
                        self.st = BSt::RetryDrain;
                        BStep::Pending
                    }
                    Err(why) => BStep::Failed(why),
                }
            }
            (BSt::RetryDrain, Resp::Drained(_)) => {
                let (addr, n) = self.plan[self.i];
                self.send(c, f, p, addr, n)
            }
            (BSt::Pause, Resp::Slept) => self.next(c, f, p, keys),
            _ => BStep::Pending,
        }
    }
}

/// A block read answer checked the way the reference host does: the data of the request, or the reason it is no answer.
fn parse_block(
    f: &Ftx1Frames,
    buf: &[u8],
    addr: u32,
    n: u16,
) -> std::result::Result<Vec<u8>, Abort> {
    if buf.is_empty() {
        return Err(Abort::BlockTimeout);
    }
    let overhead = f.read_answer_size - f.block;
    let keyed = if buf.len() >= overhead {
        parse_keyed(buf, &f.a0r)
    } else {
        None
    };
    let Some(k) = keyed else {
        return Err(Abort::BlockShort);
    };
    if !k.valid {
        return Err(if buf.len() == f.read_answer_size {
            Abort::BlockBcc
        } else {
            Abort::BlockShort
        });
    }
    let be = |b: &[u8]| b.iter().fold(0u32, |a, &x| (a << 8) | u32::from(x));
    if k.plain.len() < 5 || be(&k.plain[..3]) != addr || be(&k.plain[3..5]) != u32::from(n) {
        return Err(Abort::BlockEcho);
    }
    let n = usize::from(n);
    if buf.len() != f.read_answer_size && buf.len() != n + overhead {
        return Err(Abort::BlockShort);
    }
    Ok(k.plain[5..5 + n].to_vec())
}

fn chunks(start: usize, end: usize, size: usize) -> Vec<(u32, u16)> {
    (start..end)
        .step_by(size)
        .filter_map(|a| {
            Some((
                u32::try_from(a).ok()?,
                u16::try_from(size.min(end - a)).ok()?,
            ))
        })
        .collect()
}

fn merge_ranges(mut ranges: Vec<(usize, usize)>) -> Vec<(usize, usize)> {
    ranges.sort_unstable();
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (a, b) in ranges {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ if b > a => out.push((a, b)),
            _ => {}
        }
    }
    out
}

/// The `rt` plan: the whole image in blocks, 126 of them.
fn rt_plan(f: &Ftx1Frames) -> Vec<(u32, u16)> {
    chunks(0, f.end_limit.div_ceil(f.block) * f.block, f.block)
}

/// The blocks of the default write regions (what the ADMS-19 reads and writes).
fn region_plan(p: &Ftx1Params, f: &Ftx1Frames, names: &[&str]) -> Vec<(u32, u16)> {
    names
        .iter()
        .filter_map(|n| p.regions.iter().find(|r| r.name == *n))
        .flat_map(|r| chunks(r.start, r.end, f.block))
        .collect()
}

// ---- ASCII queries ---------------------------------------------------------------------------------------------------

/// A run of `send a frame, wait for the answer with this prefix` steps.
struct Queries {
    items: Vec<(String, Vec<u8>, Vec<u8>)>,
    i: usize,
    timeout: Duration,
    got: Vec<(String, Option<String>)>,
    phase: &'static str,
}

impl Queries {
    /// Name the phase of the progress reports.
    fn phased(mut self, phase: &'static str) -> Queries {
        self.phase = phase;
        self
    }

    fn new(items: Vec<(String, Vec<u8>)>, timeout: Duration) -> Queries {
        Queries {
            items: items
                .into_iter()
                .map(|(k, frame)| {
                    let prefix = frame[..frame.len() - 1].to_vec();
                    (k, frame, prefix)
                })
                .collect(),
            i: 0,
            timeout,
            got: Vec::new(),
            phase: "settings",
        }
    }

    /// Send the next frame. `Some(true)`: waiting for its answer; `Some(false)`: all asked; `None`: ended.
    fn next(&mut self, c: &mut Core) -> Option<bool> {
        let Some((_, frame, prefix)) = self.items.get(self.i) else {
            return Some(false);
        };
        c.send(frame.clone())?;
        c.ascii(&prefix.clone(), self.timeout);
        Some(true)
    }

    fn answer(&mut self, c: &mut Core, a: Ascii) {
        let (key, _, prefix) = &self.items[self.i];
        let value = match a {
            Ascii::Got(frame) => Some(latin1(&frame[prefix.len()..frame.len() - 1])),
            _ => None,
        };
        self.got.push((key.clone(), value));
        self.i += 1;
        c.progress(self.phase, "reads", self.i, self.items.len());
    }

    fn into_value(self) -> Value {
        Value::Object(
            self.got
                .into_iter()
                .map(|(k, v)| (k, v.map_or(Value::Null, Value::from)))
                .collect(),
        )
    }
}

// ---- identify --------------------------------------------------------------------------------------------------------

/// FTX-1 identify: the optional baud search, `ID;`, `VE0;`..`VE5;`, A2 and A1; no model check.
pub struct Ftx1Identify {
    c: Core,
    f: Ftx1Frames,
    p: &'static Ftx1Params,
    ident: Ident,
    started: bool,
}

impl Ftx1Identify {
    /// `gate` must be a read-path gate.
    pub fn new(gate: Gate, baud: BaudMode) -> Result<Ftx1Identify> {
        let (c, f, p) = parts(gate, Path::Read)?;
        let ident = Ident::new(baud, p.read.id.clone(), p, false);
        Ok(Ftx1Identify {
            c,
            f,
            p,
            ident,
            started: false,
        })
    }
}

fn parts(gate: Gate, want: Path) -> Result<(Core, Ftx1Frames, &'static Ftx1Params)> {
    if gate.path() != want {
        return Err(request(format!(
            "this machine needs a {want} path gate, got {}",
            gate.path()
        )));
    }
    let f = Ftx1Frames::load()?;
    let p = Ftx1Params::load()?;
    let c = Core::new(gate, f.error_answer.clone(), p.default_baud, p.char_bits);
    Ok((c, f, p))
}

impl Flow for Ftx1Identify {
    fn core(&mut self) -> &mut Core {
        &mut self.c
    }

    fn on(&mut self, resp: Resp) -> Option<()> {
        if !self.started {
            self.started = true;
            return self.ident.begin(&mut self.c, self.p);
        }
        match self.ident.on(&mut self.c, &self.f, self.p, resp)? {
            Step::Pending => Some(()),
            Step::Complete => self.c.finish(Status::Completed, None),
        }
    }
}

machine!(Ftx1Identify);

// ---- read ------------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RSt {
    Init,
    Ident,
    Blocks,
    Ex,
    Cat,
    P105,
}

/// FTX-1 read: identity, the image blocks of the plan, EX reads, optional CAT settings and P1 05 reads.
pub struct Ftx1Read {
    c: Core,
    f: Ftx1Frames,
    p: &'static Ftx1Params,
    cfg: Ftx1ReadConfig,
    st: RSt,
    ident: Ident,
    blocks: Blocks,
    plan: Vec<(u32, u16)>,
    queries: Queries,
    image: Vec<u8>,
    keys: KeySource,
}

impl Ftx1Read {
    /// `gate` must be a read-path gate with the opt-ins the config needs (`cat_settings`, `p105`).
    pub fn new(gate: Gate, cfg: Ftx1ReadConfig) -> Result<Ftx1Read> {
        let (c, f, p) = parts(gate, Path::Read)?;
        for k in &cfg.ex_keys {
            f.ex_read(k)
                .ok_or_else(|| request(format!("{k:?} is not an EX key (PP-QQ-RR)")))?;
        }
        let plan = match cfg.plan {
            ReadPlan::Rt => rt_plan(&f),
            ReadPlan::Adms => region_plan(
                p,
                &f,
                &p.default_regions
                    .iter()
                    .map(String::as_str)
                    .collect::<Vec<_>>(),
            ),
            ReadPlan::None => Vec::new(),
        };
        let mut blocks = Blocks::new(plan.clone(), p.read.block, Some(p.read_key));
        blocks.pause = Some(p.read.block_pause);
        let ident = Ident::new(cfg.baud, p.read.id.clone(), p, false);
        Ok(Ftx1Read {
            c,
            f,
            p,
            cfg,
            st: RSt::Init,
            ident,
            blocks,
            plan,
            queries: Queries::new(Vec::new(), Duration::ZERO),
            image: Vec::new(),
            keys: Box::new(|| 0),
        })
    }

    fn after_ident(&mut self) -> Option<()> {
        self.c.progress("identify", "steps", 1, 1);
        if let Some(why) = identity_mismatch(&self.c, &self.f) {
            return self.c.abort(why);
        }
        self.image = vec![0; usize::try_from(self.f.usage).unwrap_or(0)];
        self.st = RSt::Blocks;
        self.block_step(None)
    }

    fn block_step(&mut self, resp: Option<Resp>) -> Option<()> {
        let step = match resp {
            None => self
                .blocks
                .next(&mut self.c, &self.f, self.p, &mut self.keys),
            Some(r) => self
                .blocks
                .on(&mut self.c, &self.f, self.p, &mut self.keys, r),
        };
        match step {
            BStep::Pending => Some(()),
            BStep::Failed(why) => self.c.abort(why),
            BStep::Ended => None,
            BStep::Done => self.after_blocks(),
        }
    }

    fn after_blocks(&mut self) -> Option<()> {
        let usage = self.image.len();
        let mut covered = Vec::new();
        for (&(addr, n), data) in self.plan.iter().zip(&self.blocks.pieces) {
            let addr = addr as usize;
            let take = usize::from(n).min(usage.saturating_sub(addr));
            self.image[addr..addr + take].copy_from_slice(&data[..take]);
            covered.push((addr, addr + take));
        }
        let covered = merge_ranges(covered);
        let (spa, fc) = self.p.accessory;
        let holds = |o: usize| covered.iter().any(|&(a, b)| a <= o && o < b);
        if self.cfg.plan != ReadPlan::None && self.image.len() > fc && holds(spa) && holds(fc) {
            let optima = self.c.details.get("variant").and_then(Value::as_str) == Some("optima");
            self.c
                .details
                .set("variant_agrees", optima == (self.image[spa] != 0));
        }
        self.c.details.set(
            "covered",
            covered
                .iter()
                .map(|&(a, b)| json!([a, b]))
                .collect::<Vec<_>>(),
        );
        self.phase(RSt::Ex)
    }

    /// Start a query phase: EX reads, CAT settings reads or P1 05 reads.
    fn phase(&mut self, st: RSt) -> Option<()> {
        let (items, timeout): (Vec<(String, Vec<u8>)>, Duration) = match st {
            RSt::Cat => (
                self.f
                    .cat_reads
                    .iter()
                    .map(|r| (latin1(r), r.clone()))
                    .collect(),
                self.p.read.cat,
            ),
            RSt::P105 => (
                self.p
                    .p105_keys
                    .iter()
                    .filter_map(|k| Some((k.clone(), self.f.ex_read(k)?)))
                    .collect(),
                self.p.read.p105,
            ),
            _ => (
                self.cfg
                    .ex_keys
                    .iter()
                    .filter_map(|k| Some((k.clone(), self.f.ex_read(k)?)))
                    .collect(),
                self.p.read.ex,
            ),
        };
        self.queries = Queries::new(items, timeout);
        self.st = st;
        self.ask()
    }

    /// Send the next query of the phase; at its end store the phase's values and start the next phase.
    fn ask(&mut self) -> Option<()> {
        if self.queries.next(&mut self.c)? {
            return Some(());
        }
        let value = std::mem::replace(&mut self.queries, Queries::new(Vec::new(), Duration::ZERO))
            .into_value();
        match self.st {
            RSt::Ex => {
                self.c.details.set("ex", value);
                if self.cfg.cat {
                    return self.phase(RSt::Cat);
                }
            }
            RSt::Cat => self.c.details.set("cat", value),
            _ => {
                self.c.details.set("p105", value);
                return self.finish();
            }
        }
        if self.cfg.p105 {
            return self.phase(RSt::P105);
        }
        self.finish()
    }

    fn finish(&mut self) -> Option<()> {
        let image = (self.cfg.plan != ReadPlan::None).then(|| std::mem::take(&mut self.image));
        self.c.finish(Status::Completed, image)
    }
}

impl Flow for Ftx1Read {
    fn core(&mut self) -> &mut Core {
        &mut self.c
    }

    fn on(&mut self, resp: Resp) -> Option<()> {
        match self.st {
            RSt::Init => {
                self.st = RSt::Ident;
                self.c.progress("identify", "steps", 0, 1);
                self.ident.begin(&mut self.c, self.p)
            }
            RSt::Ident => match self.ident.on(&mut self.c, &self.f, self.p, resp)? {
                Step::Pending => Some(()),
                Step::Complete => self.after_ident(),
            },
            RSt::Blocks => self.block_step(Some(resp)),
            RSt::Ex | RSt::Cat | RSt::P105 => {
                if let Resp::Ascii(a) = resp {
                    self.queries.answer(&mut self.c, a);
                }
                self.ask()
            }
        }
    }
}

machine!(Ftx1Read);

// ---- write -----------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WSt {
    Init,
    Ident,
    BackupBlocks,
    BackupEx,
    BackupCat,
    AwaitSave,
    BlockPause(usize),
    Ack(usize),
    BeforePower,
    RestartWait,
    ProbeDrain,
    Probe,
    Readback,
    ExDrain,
    ExRead,
    CatPause,
    CatDrain,
    CatRead,
}

/// An EX item to set.
struct ExSet {
    key: String,
    frame: Vec<u8>,
    want: String,
}

/// A CAT settings value to set.
struct CatSet {
    text: String,
    frame: Vec<u8>,
    /// The command of the form that matches (`KS`, `SS06`, `KM1`).
    command: String,
}

/// FTX-1 write (`jayt_write`): plan and gate every frame; for a live write identify, check the radio, read and hand
/// over the full backup, write the blocks that differ, `PS9;`, wait for the restart, read the blocks back and compare,
/// then set and read back the EX and CAT items that differ.
pub struct Ftx1Write {
    c: Core,
    f: Ftx1Frames,
    p: &'static Ftx1Params,
    cfg: Ftx1WriteConfig,
    st: WSt,
    ident: Ident,
    /// Every block of the plan (what the gate was asked about) and those that are written.
    blocks: Vec<(u32, u16)>,
    todo: Vec<(u32, u16)>,
    ex_sets: Vec<ExSet>,
    cat_sets: Vec<CatSet>,
    backup_blocks: Blocks,
    readback: Blocks,
    queries: Queries,
    backup_ex: Vec<(String, Option<String>)>,
    backup_cat: Vec<(String, Option<String>)>,
    backup: Option<Backup>,
    probe_start: Duration,
    set_i: usize,
    diffs: usize,
    rejected: Vec<String>,
    mismatched: Vec<String>,
}

impl Ftx1Write {
    /// `gate` must be a write-path gate built with `cfg.opt_ins` (and, for a gate that needs them, nothing else: the
    /// write opens no opt-in by itself).
    pub fn new(gate: Gate, cfg: Ftx1WriteConfig) -> Result<Ftx1Write> {
        let (c, f, p) = parts(gate, Path::Write)?;
        let usage = usize::try_from(f.usage).map_err(|_| request("memory usage"))?;
        // regions: the default ones, the optional ones without an opt-in key when asked for, the opt-in ones when open
        let mut names: Vec<&str> = p.default_regions.iter().map(String::as_str).collect();
        for r in &p.regions {
            let listed = p.optional_regions.contains(&r.name);
            match &r.opt_in {
                None if listed && cfg.pmg => names.push(&r.name),
                Some(o) if cfg.opt_ins.contains(o) => names.push(&r.name),
                _ => {}
            }
        }
        let blocks = region_plan(p, &f, &names);
        if blocks
            .iter()
            .any(|&(a, n)| a as usize + usize::from(n) > usage)
        {
            return Err(Error::Spec(
                "protocol_ftx1.json: a write region reaches beyond the memory usage".into(),
            ));
        }
        let mut ex: Vec<(&String, &String)> = cfg.ex_target.iter().collect();
        ex.sort_by_key(|(k, _)| (p.gated_keys.contains_key(*k), (*k).clone()));
        let ex_sets = ex
            .into_iter()
            .map(|(k, v)| {
                let value =
                    to_latin1(v).ok_or_else(|| request(format!("value of {k}: not Latin-1")))?;
                let frame = f
                    .ex_set(k, &value)
                    .ok_or_else(|| request(format!("{k:?} is not an EX key (PP-QQ-RR)")))?;
                Ok(ExSet {
                    key: k.clone(),
                    frame,
                    want: v.clone(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let cat_sets = cfg
            .cat_target
            .iter()
            .map(|frame| {
                let text = latin1(frame);
                // a frame no form matches is refused by the gate at the planning step
                let command = p
                    .cat_forms
                    .iter()
                    .find(|form| form.pattern.is_match(&text))
                    .map(|form| form.command.clone())
                    .unwrap_or_default();
                CatSet {
                    text,
                    frame: frame.clone(),
                    command,
                }
            })
            .collect();
        let ident = Ident::new(BaudMode::Default, p.write.id.clone(), p, true);
        let mut backup_blocks =
            Blocks::new(rt_plan(&f), p.write.backup_block, Some(p.read_key)).phased("backup");
        backup_blocks.retries = p.write.backup_retries;
        backup_blocks.retry_drain = p.write.backup_retry_drain;
        backup_blocks.pause = Some(p.write.backup_pause);
        Ok(Ftx1Write {
            c,
            f,
            p,
            cfg,
            st: WSt::Init,
            ident,
            blocks,
            todo: Vec::new(),
            ex_sets,
            cat_sets,
            backup_blocks,
            readback: Blocks::new(Vec::new(), p.write.readback, None),
            queries: Queries::new(Vec::new(), Duration::ZERO),
            backup_ex: Vec::new(),
            backup_cat: Vec::new(),
            backup: None,
            probe_start: Duration::ZERO,
            set_i: 0,
            diffs: 0,
            rejected: Vec::new(),
            mismatched: Vec::new(),
        })
    }
}

impl Ftx1Write {
    /// Every block `(address, length)` of the plan, the blocks the gate was asked about before anything is sent. Which of
    /// them a live write sends depends on the backup it reads (those that differ, unless `force`).
    pub fn planned_blocks(&self) -> &[(u32, u16)] {
        &self.blocks
    }

    fn restart_wait(&self) -> Duration {
        self.cfg.restart_wait.unwrap_or(self.p.write.restart_wait)
    }

    fn restart_limit(&self) -> Duration {
        self.cfg.restart_limit.unwrap_or(self.p.write.restart_limit)
    }

    fn slice(&self, a: u32, n: u16) -> &[u8] {
        let a = a as usize;
        &self.cfg.target[a..a + usize::from(n)]
    }

    /// The plan: every set frame and every block frame goes through the gate before anything is sent. A dry run ends
    /// here.
    fn plan(&mut self) -> Option<()> {
        let usage = usize::try_from(self.f.usage).unwrap_or(0);
        if self.cfg.target.len() != usage {
            return self.c.refuse(Refuse::TargetSize);
        }
        for s in &self.ex_sets {
            if let Err(refused) = self.c.check(&s.frame) {
                let needs_opt_in = self
                    .p
                    .gated_keys
                    .get(&s.key)
                    .is_some_and(|o| !self.cfg.opt_ins.contains(o));
                return if needs_opt_in {
                    self.c.refuse(Refuse::LinkChange)
                } else {
                    self.c.refuse_gate(refused)
                };
            }
        }
        for s in &self.cat_sets {
            if let Err(refused) = self.c.check(&s.frame) {
                return self.c.refuse_gate(refused);
            }
        }
        for &(a, n) in &self.blocks {
            let frame = self.f.a0w_request(a, self.slice(a, n), 1);
            if let Err(refused) = self.c.check(&frame) {
                return self.c.refuse_gate(refused);
            }
        }
        // the power command ends the write: a gate that would refuse it refuses the write before any block goes out
        if let Err(refused) = self.c.check(&self.f.power_frame) {
            return self.c.refuse_gate(refused);
        }
        if !self.cfg.live {
            self.c.details.set("planned_blocks", self.blocks.len());
            self.c.details.set("planned_ex", self.ex_sets.len());
            self.c.details.set("planned_cat", self.cat_sets.len());
            return self.c.finish(Status::DryRun, None);
        }
        match self.cfg.backup_dir {
            BackupDir::Missing => return self.c.refuse(Refuse::BackupDirMissing),
            BackupDir::Given => {}
        }
        self.c.progress("identify", "steps", 0, 1);
        self.st = WSt::Ident;
        self.ident.begin(&mut self.c, self.p)
    }

    /// The checks between the identity and the first frame of the backup.
    fn identity_gate(&mut self) -> Option<()> {
        let d = &self.c.details;
        if let Some(id) = d.get("id").and_then(Value::as_str) {
            if id != self.f.radio_id {
                return self.c.refuse(Refuse::WrongRadio);
            }
        }
        let Some(version) = d
            .get("ve")
            .and_then(|v| v.get("0"))
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            return self.c.refuse(Refuse::NoVe0);
        };
        if let Some(why) = identity_mismatch(&self.c, &self.f) {
            return self.c.refuse(match why {
                Abort::ModelMismatch => Refuse::ModelMismatch,
                Abort::UsageMismatch => Refuse::UsageMismatch,
                _ => Refuse::NoAnswer,
            });
        }
        let parsed = (version.len() == 4 && version.is_ascii())
            .then(|| {
                Some((
                    version[..2].parse::<u32>().ok()?,
                    version[2..].parse::<u32>().ok()?,
                ))
            })
            .flatten();
        if parsed.is_none_or(|v| v < self.p.min_firmware) {
            return self.c.refuse(Refuse::FirmwareTooOld);
        }
        if self.cfg.backup_ve0.as_deref().is_some_and(|b| b != version) {
            return self.c.refuse(Refuse::FirmwareMismatch);
        }
        self.st = WSt::BackupBlocks;
        self.backup_step(None)
    }

    fn backup_step(&mut self, resp: Option<Resp>) -> Option<()> {
        // the backup read uses the fixed key of the read sequence; its key source is never asked
        let mut unused: KeySource = Box::new(|| 0);
        let step = match resp {
            None => self
                .backup_blocks
                .next(&mut self.c, &self.f, self.p, &mut unused),
            Some(r) => self
                .backup_blocks
                .on(&mut self.c, &self.f, self.p, &mut unused, r),
        };
        match step {
            BStep::Pending => Some(()),
            BStep::Failed(why) => self.c.abort(why),
            BStep::Ended => None,
            BStep::Done => {
                let items = self
                    .p
                    .ex_read_keys
                    .iter()
                    .filter_map(|k| Some((k.clone(), self.f.ex_read(k)?)))
                    .collect();
                self.queries =
                    Queries::new(items, self.p.write.backup_ex).phased("backup_settings");
                self.st = WSt::BackupEx;
                self.backup_ask()
            }
        }
    }

    fn backup_ask(&mut self) -> Option<()> {
        if self.queries.next(&mut self.c)? {
            return Some(());
        }
        let done = std::mem::replace(&mut self.queries, Queries::new(Vec::new(), Duration::ZERO));
        if self.st == WSt::BackupEx {
            self.backup_ex = done.got;
            if self.cfg.opt_ins.contains(&self.p.cat_opt_in) {
                let items = self
                    .f
                    .cat_reads
                    .iter()
                    .map(|r| (latin1(r), r.clone()))
                    .collect();
                self.queries =
                    Queries::new(items, self.p.write.backup_ex).phased("backup_settings");
                self.st = WSt::BackupCat;
                return self.backup_ask();
            }
        } else {
            self.backup_cat = done.got;
        }
        self.hand_over_backup()
    }

    /// The backup is read: hand it to the caller; nothing is written before `backup_saved`.
    fn hand_over_backup(&mut self) -> Option<()> {
        let usage = usize::try_from(self.f.usage).unwrap_or(0);
        let mut image: Vec<u8> = self.backup_blocks.pieces.concat();
        image.truncate(usage);
        let backup = Backup {
            image,
            ex: std::mem::take(&mut self.backup_ex).into_iter().collect(),
            cat: std::mem::take(&mut self.backup_cat).into_iter().collect(),
            identity: self.c.details.clone(),
        };
        self.c.push(Action::SaveBackup(Box::new(backup.clone())));
        self.backup = Some(backup);
        self.st = WSt::AwaitSave;
        Some(())
    }

    /// The backup is stored: choose the blocks and start writing.
    fn after_save(&mut self) -> Option<()> {
        // whatever arrived while the caller stored the backup is stale
        self.c.rx.clear();
        let backup = self.backup.as_ref()?;
        let todo: Vec<(u32, u16)> = self
            .blocks
            .iter()
            .copied()
            .filter(|&(a, n)| {
                let (lo, hi) = (a as usize, a as usize + usize::from(n));
                self.cfg.force || self.cfg.target[lo..hi] != backup.image[lo..hi]
            })
            .collect();
        self.c.details.set("blocks_written", todo.len());
        self.todo = todo;
        if self.todo.is_empty() {
            self.c.details.set("readback_differences", 0);
            self.diffs = 0;
            return self.settings_next();
        }
        self.c.sleep(self.p.write.block_pause);
        self.st = WSt::BlockPause(0);
        Some(())
    }

    fn probe_loop(&mut self) -> Option<()> {
        if self.c.clock.saturating_sub(self.probe_start) >= self.restart_limit() {
            return self.c.abort(Abort::RestartTimeout);
        }
        self.c.drain(self.p.write.probe_drain);
        self.st = WSt::ProbeDrain;
        Some(())
    }

    fn readback_step(&mut self, resp: Option<Resp>) -> Option<()> {
        let step = match resp {
            None => self
                .readback
                .next(&mut self.c, &self.f, self.p, &mut self.cfg.keys),
            Some(r) => self
                .readback
                .on(&mut self.c, &self.f, self.p, &mut self.cfg.keys, r),
        };
        match step {
            BStep::Pending => Some(()),
            BStep::Failed(_) => self.c.abort(Abort::ReadbackFailed),
            BStep::Ended => None,
            BStep::Done => {
                let mut diffs = 0;
                for (&(a, n), got) in self.todo.iter().zip(&self.readback.pieces) {
                    for (i, &byte) in got.iter().enumerate().take(usize::from(n)) {
                        let at = a as usize + i;
                        let ignored = self
                            .p
                            .ignore_readback
                            .iter()
                            .any(|&(lo, hi)| lo <= at && at < hi);
                        if byte != self.cfg.target[at] && !ignored {
                            diffs += 1;
                        }
                    }
                }
                self.diffs = diffs;
                self.c.details.set("readback_differences", diffs);
                self.settings_next()
            }
        }
    }

    /// Whether the backup already holds `want` for the EX item `key` (trailing NUL and space ignored).
    fn ex_unchanged(&self, key: &str, want: &str) -> bool {
        let trim = |s: &str| s.trim_end_matches(['\0', ' ']).to_owned();
        self.backup
            .as_ref()
            .and_then(|b| b.ex.get(key))
            .and_then(Option::as_ref)
            .is_some_and(|v| trim(v) == trim(want))
    }

    fn settings_progress(&mut self) {
        let total = self.ex_sets.len() + self.cat_sets.len();
        if total > 0 {
            self.c
                .progress("write_settings", "items", self.set_i, total);
        }
    }

    fn settings_next(&mut self) -> Option<()> {
        loop {
            self.settings_progress();
            if let Some(s) = self.ex_sets.get(self.set_i) {
                if self.ex_unchanged(&s.key, &s.want) {
                    self.set_i += 1;
                    continue;
                }
                let frame = s.frame.clone();
                let drain = self.p.write.ex_set_drain + self.c.line_time(frame.len());
                self.c.send(frame)?;
                self.c.drain(drain);
                self.st = WSt::ExDrain;
                return Some(());
            }
            let Some(s) = self.cat_sets.get(self.set_i - self.ex_sets.len()) else {
                return self.conclude();
            };
            let params = &s.text[s.command.len()..s.text.len() - 1];
            let unchanged = self
                .backup
                .as_ref()
                .and_then(|b| b.cat.get(&format!("{};", s.command)))
                .and_then(Option::as_ref)
                .is_some_and(|v| v == params);
            if unchanged {
                self.set_i += 1;
                continue;
            }
            self.c.sleep(self.p.write.cat_pause);
            self.st = WSt::CatPause;
            return Some(());
        }
    }

    fn next_setting(&mut self) -> Option<()> {
        self.set_i += 1;
        self.settings_next()
    }

    fn conclude(&mut self) -> Option<()> {
        let differs = self.diffs > 0 || !self.mismatched.is_empty();
        self.c.details.set("rejected", self.rejected.clone());
        self.c
            .details
            .set("setting_mismatches", self.mismatched.clone());
        self.c.finish(
            if differs {
                Status::WrittenDifferent
            } else {
                Status::Completed
            },
            None,
        )
    }
}

impl Flow for Ftx1Write {
    fn core(&mut self) -> &mut Core {
        &mut self.c
    }

    fn on(&mut self, resp: Resp) -> Option<()> {
        match (self.st, resp) {
            (WSt::Init, _) => self.plan(),
            (WSt::Ident, r) => match self.ident.on(&mut self.c, &self.f, self.p, r)? {
                Step::Pending => Some(()),
                Step::Complete => {
                    self.c.progress("identify", "steps", 1, 1);
                    self.identity_gate()
                }
            },
            (WSt::BackupBlocks, r) => self.backup_step(Some(r)),
            (WSt::BackupEx | WSt::BackupCat, Resp::Ascii(a)) => {
                self.queries.answer(&mut self.c, a);
                self.backup_ask()
            }
            (WSt::AwaitSave, _) => self.after_save(),
            (WSt::BlockPause(i), Resp::Slept) => {
                let (a, n) = self.todo[i];
                let key = (self.cfg.keys)().max(1);
                let frame = self.f.a0w_request(a, self.slice(a, n), key);
                self.c.send(frame)?;
                let first = self.p.write.ack + self.c.line_time(self.f.ack_size);
                let gap = idle(self.p, &self.c);
                self.c.upto(self.f.ack_size, first, gap);
                self.st = WSt::Ack(i);
                Some(())
            }
            (WSt::Ack(i), Resp::Upto(buf)) => {
                if self.f.parse_a0w_ack(&buf).is_none() {
                    return self.c.abort(Abort::NoAck);
                }
                self.c.progress("write", "blocks", i + 1, self.todo.len());
                if i + 1 < self.todo.len() {
                    self.c.sleep(self.p.write.block_pause);
                    self.st = WSt::BlockPause(i + 1);
                } else {
                    self.c.sleep(self.p.write.before_power);
                    self.st = WSt::BeforePower;
                }
                Some(())
            }
            (WSt::BeforePower, Resp::Slept) => {
                self.c.send(self.f.power_frame.clone())?;
                self.c.sleep(self.restart_wait());
                self.st = WSt::RestartWait;
                Some(())
            }
            (WSt::RestartWait, Resp::Slept) => {
                self.probe_start = self.c.clock;
                self.probe_loop()
            }
            (WSt::ProbeDrain, Resp::Drained(_)) => {
                self.c.send(self.f.ve_request(MAIN_UNIT))?;
                self.c.ascii(b"VE0", self.p.write.probe);
                self.st = WSt::Probe;
                Some(())
            }
            (WSt::Probe, Resp::Ascii(a)) => {
                if matches!(a, Ascii::Got(_)) {
                    self.readback = Blocks::new(self.todo.clone(), self.p.write.readback, None)
                        .phased("readback");
                    self.st = WSt::Readback;
                    self.readback_step(None)
                } else {
                    self.probe_loop()
                }
            }
            (WSt::Readback, r) => self.readback_step(Some(r)),
            (WSt::ExDrain, Resp::Drained(bytes)) => {
                let s = &self.ex_sets[self.set_i];
                if bytes.contains(&b'?') {
                    self.rejected.push(s.key.clone());
                    return self.next_setting();
                }
                if self.p.gated_keys.contains_key(&s.key) {
                    return self.next_setting();
                }
                let read = self.f.ex_read(&s.key)?;
                let prefix = read[..read.len() - 1].to_vec();
                self.c.send(read)?;
                self.c.ascii(&prefix, self.p.write.ex_readback);
                self.st = WSt::ExRead;
                Some(())
            }
            (WSt::ExRead, Resp::Ascii(a)) => {
                let s = &self.ex_sets[self.set_i];
                let trim = |v: &str| v.trim_end_matches(['\0', ' ']).to_owned();
                let prefix_len = s.frame.len() - s.want.chars().count() - 1;
                let ok = match &a {
                    Ascii::Got(frame) => {
                        trim(&latin1(&frame[prefix_len..frame.len() - 1])) == trim(&s.want)
                    }
                    _ => false,
                };
                if !ok {
                    self.mismatched.push(s.key.clone());
                }
                self.next_setting()
            }
            (WSt::CatPause, Resp::Slept) => {
                let s = &self.cat_sets[self.set_i - self.ex_sets.len()];
                let frame = s.frame.clone();
                self.c.send(frame)?;
                self.c.drain(self.p.write.cat_drain);
                self.st = WSt::CatDrain;
                Some(())
            }
            (WSt::CatDrain, Resp::Drained(bytes)) => {
                let s = &self.cat_sets[self.set_i - self.ex_sets.len()];
                if bytes.contains(&b'?') {
                    self.rejected.push(s.text.clone());
                    return self.next_setting();
                }
                let read = self.f.cat_frame(&s.command, b"");
                self.c.send(read)?;
                self.c.ascii(s.command.as_bytes(), self.p.write.ex_readback);
                self.st = WSt::CatRead;
                Some(())
            }
            (WSt::CatRead, Resp::Ascii(a)) => {
                let s = &self.cat_sets[self.set_i - self.ex_sets.len()];
                let params = &s.text[s.command.len()..s.text.len() - 1];
                let ok = match &a {
                    Ascii::Got(frame) => latin1(&frame[s.command.len()..frame.len() - 1]) == params,
                    _ => false,
                };
                if !ok {
                    self.mismatched.push(s.text.clone());
                }
                self.next_setting()
            }
            _ => Some(()),
        }
    }
}

machine!(
    Ftx1Write,
    fn backup_saved(&mut self) -> Vec<Action> {
        let first = (self.st == WSt::AwaitSave).then_some(Resp::Start);
        run(self, first)
    }
);
