//! The timing, retry and plan facts of the state machines, read from the `sequences` of
//! `spec/dictionary/protocol_<radio>.json` (R5: the code carries no second copy of a number the spec has).
//!
//! A sequence is a tree of steps (`send`, `expect`, `drain`, `wait`, `repeat`, ...). The machines need a handful of
//! numbers from it (answer waits, drains, pauses, the restart limit, the retries of the backup read). They are found
//! by what the step says (its command, its reason, the `for_each` of the repeat that holds it), never by position; a
//! fact the spec does not state makes loading fail with [`Error::Spec`], so a machine never runs on a guess.
//!
//! The few facts the spec states only as prose (the baud candidates of the search, the unit range, the restart limit,
//! the idle gap of a block answer, the drain between retries, the region names of the default write plan, the offsets
//! of the accessory flags) are read out of that prose with a small pattern each; the tests pin them to the values the
//! sequences carry today.

use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::Duration;

use regex::{Regex, RegexBuilder};
use serde_json::Value;

use crate::error::{Error, Result};
use crate::spec::spec;

fn bad(what: impl Into<String>) -> Error {
    Error::Spec(format!("protocol sequences: {}", what.into()))
}

/// One step of a sequence, with the `for_each` texts of the repeats around it.
struct Step<'a> {
    kind: &'a str,
    body: &'a Value,
    /// The whole step object: `on_error` sits beside `expect`, not inside it.
    whole: &'a Value,
    ctx: String,
}

fn flatten<'a>(steps: &'a Value, ctx: &str, out: &mut Vec<Step<'a>>) {
    for step in steps.as_array().into_iter().flatten() {
        let Some(obj) = step.as_object() else {
            continue;
        };
        for (kind, body) in obj {
            if kind == "doc" {
                continue;
            }
            out.push(Step {
                kind,
                body,
                whole: step,
                ctx: ctx.to_owned(),
            });
            if kind == "repeat" {
                let inner = format!(
                    "{ctx} | {}",
                    body.get("for_each").and_then(Value::as_str).unwrap_or("")
                );
                flatten(&body["steps"], &inner, out);
            }
        }
    }
}

struct Seq<'a> {
    key: String,
    steps: Vec<Step<'a>>,
}

impl<'a> Seq<'a> {
    fn load(doc: &'a Value, key: &str) -> Result<Seq<'a>> {
        let seq = doc
            .get("sequences")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|s| s.get("key").and_then(Value::as_str) == Some(key))
            .ok_or_else(|| bad(format!("no sequence {key}")))?;
        let mut steps = Vec::new();
        flatten(&seq["steps"], "", &mut steps);
        Ok(Seq {
            key: key.to_owned(),
            steps,
        })
    }

    /// The `nth` step of `kind` whose command or reason is (or contains) `what` and that sits inside a repeat whose
    /// text contains `ctx`.
    fn find(&self, kind: &str, what: &str, ctx: &str, nth: usize) -> Result<&Value> {
        self.find_step(kind, what, ctx, nth).map(|s| s.body)
    }

    fn find_step(&self, kind: &str, what: &str, ctx: &str, nth: usize) -> Result<&Step<'a>> {
        self.steps
            .iter()
            .filter(|s| s.kind == kind && s.ctx.contains(ctx))
            .filter(|s| {
                s.body.get("command").and_then(Value::as_str) == Some(what)
                    || s.body
                        .get("reason")
                        .and_then(Value::as_str)
                        .is_some_and(|r| r.contains(what))
                    || (kind == "repeat"
                        && s.body
                            .get("for_each")
                            .and_then(Value::as_str)
                            .is_some_and(|r| r.contains(what)))
            })
            .nth(nth)
            .ok_or_else(|| {
                bad(format!(
                    "{}: no {kind} step {what:?} (inside {ctx:?}, #{nth})",
                    self.key
                ))
            })
    }

    fn seconds(&self, kind: &str, what: &str, ctx: &str, nth: usize) -> Result<Duration> {
        let body = self.find(kind, what, ctx, nth)?;
        let field = if kind == "expect" {
            "timeout_s"
        } else {
            "seconds"
        };
        secs(body, field).map_err(|_| bad(format!("{}: {kind} {what:?} has no {field}", self.key)))
    }

    fn expect(&self, command: &str, ctx: &str) -> Result<Duration> {
        self.seconds("expect", command, ctx, 0)
    }
}

fn secs(v: &Value, field: &str) -> Result<Duration> {
    v.get(field)
        .and_then(Value::as_f64)
        .filter(|s| s.is_finite() && *s >= 0.0)
        .map(Duration::from_secs_f64)
        .ok_or_else(|| bad(format!("{field} is not a number of seconds")))
}

fn rx(pattern: &str) -> Regex {
    Regex::new(pattern).expect("fixed pattern")
}

fn capture<'t>(re: &Regex, text: &'t str, what: &str) -> Result<regex::Captures<'t>> {
    re.captures(text)
        .ok_or_else(|| bad(format!("{what}: no match for /{re}/ in {text:?}")))
}

fn number(text: &str, what: &str) -> Result<f64> {
    text.parse::<f64>()
        .map_err(|_| bad(format!("{what}: {text:?} is not a number")))
}

// ---- FTX-1 ---------------------------------------------------------------------------------------------------------

/// Answer waits and pauses of the identity steps of one sequence.
#[derive(Debug, Clone)]
pub struct IdTiming {
    /// Drain before the first command (`ID;`).
    pub first_drain: Duration,
    pub id: Duration,
    pub ve: Duration,
    /// Drain before the system-information reads, and the two drains between those frames.
    pub before_info: Duration,
    pub between: Duration,
    pub a2: Duration,
    pub a1: Duration,
}

/// What the `jayt_read` sequence says.
#[derive(Debug, Clone)]
pub struct ReadParams {
    pub id: IdTiming,
    /// The test command of the baud search: drain before it, wait for its answer.
    pub baud_drain: Duration,
    pub baud_probe: Duration,
    /// The A0R answer wait (the line time of the frame is added) and the pause after each block.
    pub block: Duration,
    pub block_pause: Duration,
    /// The answer wait of an `EX` read and of the CAT reads.
    pub ex: Duration,
    pub cat: Duration,
    pub p105: Duration,
}

/// What the `jayt_write` sequence says.
#[derive(Debug, Clone)]
pub struct WriteParams {
    pub id: IdTiming,
    /// The backup read: A0R answer wait, retries, drain between attempts, pause after each block, EX answer wait.
    pub backup_block: Duration,
    pub backup_retries: u32,
    pub backup_retry_drain: Duration,
    pub backup_pause: Duration,
    pub backup_ex: Duration,
    /// The block writes: pause before each, acknowledgement wait (line time added), pause after the last
    /// acknowledgement, restart wait after `PS9;`.
    pub block_pause: Duration,
    pub ack: Duration,
    pub before_power: Duration,
    pub restart_wait: Duration,
    /// The restart probe: the limit, the drain before and the answer wait of each `VE0;`.
    pub restart_limit: Duration,
    pub probe_drain: Duration,
    pub probe: Duration,
    /// The read-back of the written blocks (line time added).
    pub readback: Duration,
    /// EX sets: drain after the set (the line time of the frame is added) and the answer wait of the read-back.
    pub ex_set_drain: Duration,
    pub ex_readback: Duration,
    /// CAT sets: pause before each set, drain after it.
    pub cat_pause: Duration,
    pub cat_drain: Duration,
}

/// A region the block write entry `W1` admits.
#[derive(Debug, Clone)]
pub struct Region {
    pub name: String,
    pub start: usize,
    pub end: usize,
    /// The opt-in that opens the region (`None`: open on the write path).
    pub opt_in: Option<String>,
}

/// A set form of the CAT settings entry `W4`: the command and the pattern the whole frame must match.
#[derive(Debug, Clone)]
pub struct SetForm {
    pub command: String,
    pub pattern: Regex,
}

/// Everything the FTX-1 machines take from the sequences and the link description.
#[derive(Debug, Clone)]
pub struct Ftx1Params {
    pub default_baud: u32,
    /// Bits on the wire per character (start, data, parity, stop): the line time of `n` bytes is `n * bits / baud`.
    pub char_bits: u32,
    pub baud_candidates: Vec<u32>,
    /// The units a `VE` request is sent for: `0..unit_count`.
    pub unit_count: u8,
    /// A block answer ends when no byte arrives for `max(idle_floor, idle_chars` character times`)`.
    pub idle_floor: Duration,
    pub idle_chars: u32,
    /// Offsets of the accessory flag bytes the VE4 and VE5 answers depend on.
    pub accessory: (usize, usize),
    /// Names of the regions of the default write plan, and the names the sequence lists as opt-in.
    pub default_regions: Vec<String>,
    pub optional_regions: Vec<String>,
    /// The unit whose `VE` answer decides the variant (`Optima` when it answers, `Field` when it says `?;`).
    pub variant_unit: u8,
    /// The key of the block reads of a read and of the backup.
    pub read_key: u8,
    /// The keys of the read entry `R5` (ascending) and of `R7` (listed order).
    pub ex_read_keys: Vec<String>,
    pub p105_keys: Vec<String>,
    /// The regions of the block write entry, in listed order.
    pub regions: Vec<Region>,
    /// EX keys that need an opt-in to be set: key -> opt-in.
    pub gated_keys: BTreeMap<String, String>,
    pub cat_forms: Vec<SetForm>,
    /// The opt-in that opens the CAT settings reads and set forms.
    pub cat_opt_in: String,
    /// The oldest `VE0` version the layout of the spec is known for.
    pub min_firmware: (u32, u32),
    /// Image ranges the read-back does not compare.
    pub ignore_readback: Vec<(usize, usize)>,
    pub read: ReadParams,
    pub write: WriteParams,
}

static FTX1: OnceLock<std::result::Result<Ftx1Params, String>> = OnceLock::new();

impl Ftx1Params {
    /// Reads the facts from the embedded dictionary (once).
    pub fn load() -> Result<&'static Ftx1Params> {
        FTX1.get_or_init(|| {
            Ftx1Params::from_document(&spec().map_err(|e| e.to_string())?.protocol_ftx1)
                .map_err(|e| e.to_string())
        })
        .as_ref()
        .map_err(|e| Error::Spec(e.clone()))
    }

    /// Reads the facts from a protocol document.
    pub fn from_document(doc: &Value) -> Result<Ftx1Params> {
        let read = Seq::load(doc, "jayt_read")?;
        let write = Seq::load(doc, "jayt_write")?;
        let serial = doc
            .pointer("/link/serial")
            .ok_or_else(|| bad("no link.serial"))?;
        let default_baud = serial
            .pointer("/baud/default")
            .and_then(Value::as_u64)
            .and_then(|b| u32::try_from(b).ok())
            .ok_or_else(|| bad("link.serial.baud.default"))?;
        let bits = |p: &str| serial.pointer(p).and_then(Value::as_u64);
        let char_bits = 1
            + bits("/data_bits").ok_or_else(|| bad("link.serial.data_bits"))?
            + u64::from(serial.get("parity").and_then(Value::as_str) != Some("none"))
            + bits("/stop_bits/default").ok_or_else(|| bad("link.serial.stop_bits.default"))?;

        let for_each = |seq: &Seq<'_>, what: &str| -> Result<String> {
            seq.find("repeat", what, "", 0)?
                .get("for_each")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| bad(format!("{}: repeat {what:?} has no for_each", seq.key)))
        };
        let candidates = for_each(&read, "baud candidate")?;
        let list = candidates
            .split('(')
            .next()
            .unwrap_or_default()
            .trim_start_matches("baud candidate");
        let baud_candidates: Vec<u32> = rx(r"\d+")
            .find_iter(list)
            .filter_map(|m| m.as_str().parse().ok())
            .collect();
        if baud_candidates.is_empty() {
            return Err(bad("the baud search names no candidate"));
        }
        let units = for_each(&read, "unit")?;
        let unit_end: u8 = capture(&rx(r"(\d+)\.\.(\d+)"), &units, "unit range")?[2]
            .parse()
            .map_err(|_| bad("unit range"))?;

        let block_check = read
            .find("expect", "A0R", "block of the plan", 0)?
            .get("checks")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find(|c| c.contains("character times"))
            .ok_or_else(|| bad("jayt_read: the A0R expect names no idle gap"))?;
        let idle = capture(
            &rx(r"max\(([0-9.]+) s, (\d+) character times\)"),
            block_check,
            "idle gap",
        )?;
        let accessory = read
            .steps
            .iter()
            .filter(|s| s.kind == "check")
            .filter_map(|s| s.body.get("rule").and_then(Value::as_str))
            .find_map(|r| {
                rx(r"0x([0-9A-Fa-f]+) and 0x([0-9A-Fa-f]+)")
                    .captures(r)
                    .map(|c| (c[1].to_owned(), c[2].to_owned()))
            })
            .and_then(|(a, b)| {
                Some((
                    usize::from_str_radix(&a, 16).ok()?,
                    usize::from_str_radix(&b, 16).ok()?,
                ))
            })
            .ok_or_else(|| bad("jayt_read: no accessory flag check"))?;

        let block_names = for_each(&write, "block of MEM-CH")?;
        let names = rx(r"^block of (.+?) \(opt-in: (.+?)\)");
        let c = capture(&names, &block_names, "default write regions")?;
        let split = |s: &str| -> Vec<String> {
            s.replace(" and ", ", ")
                .split(", ")
                .map(|n| n.trim().to_owned())
                .filter(|n| !n.is_empty())
                .collect()
        };
        let default_regions = split(&c[1]);
        let optional_regions = split(&c[2]);

        let restart = for_each(&write, "until a VE0 answer")?;
        let limit = number(
            &capture(&rx(r"at most ([0-9.]+) s"), &restart, "restart limit")?[1],
            "restart limit",
        )?;

        let retry = write.find_step("expect", "A0R", "full backup", 0)?.whole;
        let backup_retries = retry
            .pointer("/on_error/retries")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| bad("jayt_write: the backup read names no retries"))?;
        let retry_doc = retry
            .pointer("/on_error/doc")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let retry_drain = number(
            &capture(
                &rx(r"([0-9.]+) s drain between attempts"),
                retry_doc,
                "retry drain",
            )?[1],
            "retry drain",
        )?;

        let id_timing = |s: &Seq<'_>, first: Duration| -> Result<IdTiming> {
            Ok(IdTiming {
                first_drain: first,
                id: s.expect("ID", "")?,
                ve: s.seconds("expect", "VE", "unit", 0)?,
                before_info: s.seconds("drain", "before the system-information reads", "", 0)?,
                between: s.seconds("drain", "between frames", "", 0)?,
                a2: s.expect("A2", "")?,
                a1: s.expect("A1", "")?,
            })
        };
        let read_first = read.seconds("drain", "before the first command", "", 0)?;
        let read_id = id_timing(&read, read_first)?;
        // The write sequence lists no drain before `ID;`; the machines use the one of the read sequence there.
        let write_id = id_timing(&write, read_first)?;
        let ex = read.seconds("expect", "EX", "EX key", 0)?;

        let entry = |list: &str, id: &str| -> Result<&Value> {
            doc.get(list)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .find(|e| e.get("id").and_then(Value::as_str) == Some(id))
                .ok_or_else(|| bad(format!("no entry {id}")))
        };
        let strings = |v: &Value, ptr: &str| -> Result<Vec<String>> {
            v.pointer(ptr)
                .and_then(Value::as_array)
                .ok_or_else(|| bad(format!("{ptr} is not a list")))?
                .iter()
                .map(|k| {
                    k.as_str()
                        .map(str::to_owned)
                        .ok_or_else(|| bad(format!("{ptr}: not text")))
                })
                .collect()
        };
        let mut ex_read_keys = strings(entry("read_allowlist", "R5")?, "/match/keys")?;
        ex_read_keys.sort();
        let p105_keys = strings(entry("read_allowlist", "R7")?, "/match/keys")?;
        let w1 = entry("write_set", "W1")?;
        let regions = w1
            .pointer("/match/regions")
            .and_then(Value::as_array)
            .ok_or_else(|| bad("W1 regions"))?
            .iter()
            .map(|r| {
                let num = |k: &str| {
                    r.get(k)
                        .and_then(Value::as_u64)
                        .and_then(|n| usize::try_from(n).ok())
                };
                Some(Region {
                    name: r.get("name")?.as_str()?.to_owned(),
                    start: num("start")?,
                    end: num("end")?,
                    opt_in: r.get("opt_in").and_then(Value::as_str).map(str::to_owned),
                })
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| bad("W1 region"))?;
        let w3 = entry("write_set", "W3")?;
        let mut gated_keys = BTreeMap::new();
        for g in w3
            .pointer("/match/gated_keys")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let opt = g
                .get("opt_in")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("W3 gated_keys opt_in"))?;
            for k in strings(g, "/keys")? {
                gated_keys.insert(k, opt.to_owned());
            }
        }
        let w4 = entry("write_set", "W4")?;
        let cat_opt_in = w4
            .get("opt_in")
            .and_then(Value::as_str)
            .ok_or_else(|| bad("W4 has no opt_in"))?
            .to_owned();
        let cat_forms = w4
            .pointer("/match/forms")
            .and_then(Value::as_array)
            .ok_or_else(|| bad("W4 forms"))?
            .iter()
            .map(|f| {
                let command = f.get("command")?.as_str()?.to_owned();
                let pattern = RegexBuilder::new(&format!("^(?:{})$", f.get("pattern")?.as_str()?))
                    .dot_matches_new_line(true)
                    .build()
                    .ok()?;
                Some(SetForm { command, pattern })
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| bad("W4 form"))?;
        let firmware = doc
            .pointer("/gates/identity/firmware")
            .and_then(Value::as_str)
            .ok_or_else(|| bad("gates.identity.firmware"))?;
        let fw = capture(&rx(r"at least V(\d+)-(\d+)"), firmware, "minimum firmware")?;
        let min_firmware = (
            fw[1].parse().map_err(|_| bad("minimum firmware"))?,
            fw[2].parse().map_err(|_| bad("minimum firmware"))?,
        );
        let ignore_readback = doc
            .pointer("/gates/read_back/ignore")
            .and_then(Value::as_array)
            .ok_or_else(|| bad("gates.read_back.ignore"))?
            .iter()
            .map(|r| {
                let num = |k: &str| {
                    r.get(k)
                        .and_then(Value::as_u64)
                        .and_then(|n| usize::try_from(n).ok())
                };
                Some((num("start")?, num("end")?))
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| bad("read-back ignore range"))?;
        let variant_unit: u8 = {
            let doc_text = read
                .find_step("expect", "VE", "unit", 0)?
                .whole
                .get("doc")
                .and_then(Value::as_str)
                .unwrap_or_default();
            capture(
                &rx(r"VE(\d) answering decides the variant"),
                doc_text,
                "variant unit",
            )?[1]
                .parse()
                .map_err(|_| bad("variant unit"))?
        };
        let read_key = {
            let text = for_each(&write, "full backup")?;
            let c = capture(&rx(r"key 0x([0-9A-Fa-f]+)"), &text, "backup key")?;
            u8::from_str_radix(&c[1], 16).map_err(|_| bad("backup key"))?
        };

        Ok(Ftx1Params {
            variant_unit,
            read_key,
            ex_read_keys,
            p105_keys,
            regions,
            gated_keys,
            cat_forms,
            cat_opt_in,
            min_firmware,
            ignore_readback,
            default_baud,
            char_bits: u32::try_from(char_bits).map_err(|_| bad("char bits"))?,
            baud_candidates,
            unit_count: unit_end + 1,
            idle_floor: Duration::from_secs_f64(number(&idle[1], "idle gap")?),
            idle_chars: idle[2].parse().map_err(|_| bad("idle gap"))?,
            accessory,
            default_regions,
            optional_regions,
            read: ReadParams {
                id: read_id,
                baud_drain: read.seconds("drain", "before the test command", "", 0)?,
                baud_probe: read.seconds("expect", "VE", "baud candidate", 0)?,
                block: read.expect("A0R", "block of the plan")?,
                block_pause: read.seconds("wait", "between blocks", "", 0)?,
                ex,
                // The sequence lists the CAT settings reads (R6) without an expect step: they wait as an EX read does.
                cat: ex,
                p105: read.expect("EX", "P1 05")?,
            },
            write: WriteParams {
                id: write_id,
                backup_block: write.expect("A0R", "full backup")?,
                backup_retries,
                backup_retry_drain: Duration::from_secs_f64(retry_drain),
                backup_pause: write.seconds("wait", "between blocks", "full backup", 0)?,
                backup_ex: write.expect("EX", "backup of the settings")?,
                block_pause: write.seconds("wait", "before each block", "", 0)?,
                ack: write.expect("A0W", "")?,
                before_power: write.seconds("wait", "after the last acknowledgement", "", 0)?,
                restart_wait: write.seconds("wait", "restart", "", 0)?,
                restart_limit: Duration::from_secs_f64(limit),
                probe_drain: write.seconds("drain", "before the probe", "until a VE0", 0)?,
                probe: write.expect("VE", "until a VE0")?,
                readback: write.expect("A0R", "written block")?,
                ex_set_drain: write.seconds("drain", "plus the line time", "EX item", 0)?,
                ex_readback: write.expect("EX", "EX item")?,
                cat_pause: write.seconds("wait", "before each set", "CAT settings", 0)?,
                cat_drain: write.seconds("drain", "a short drain", "CAT settings", 0)?,
            },
        })
    }
}

// ---- FT-3185 -------------------------------------------------------------------------------------------------------

/// What the FT-3185 sequences say about waiting.
#[derive(Debug, Clone)]
pub struct Ft3185Params {
    /// The wait for the radio's start frame (no byte for this long ends the read or write).
    pub start: Duration,
    /// The wait for the next frame, and for each part of a frame.
    pub frame: Duration,
}

impl Ft3185Params {
    pub fn load() -> Result<Ft3185Params> {
        Ft3185Params::from_document(&spec()?.protocol_ft3185)
    }

    pub fn from_document(doc: &Value) -> Result<Ft3185Params> {
        let read = Seq::load(doc, "jayt_read")?;
        let write = Seq::load(doc, "jayt_write")?;
        let start = read.expect("START", "")?;
        let frame = read.expect("DATA", "")?;
        // Both sequences ask for the same waits; a spec that makes them differ needs a decision, not a guess.
        if write.expect("START", "")? != start || write.expect("REQUEST", "")? != frame {
            return Err(bad("the FT-3185 read and write sequences wait differently"));
        }
        Ok(Ft3185Params { start, frame })
    }
}
