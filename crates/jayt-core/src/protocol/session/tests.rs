//! Unit tier for the protocol state machines (SPEC R22): data-free, fast. A scripted fake radio answers the frames a
//! machine emits; the tests drive every branch of the identify, read, write and clone machines, the gate in front of every
//! frame, and the facts read from the sequences. The conformance transcripts (`tests/session.rs`) are the integration tier.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde_json::{json, Value};

use super::super::frames::{checksum, Ft3185Frames, Ftx1Frames};
use super::super::gate::{Gate, Path as GatePath, Refused};
use super::params::{Ft3185Params, Ftx1Params};
use super::*;
use crate::spec::spec;

// ---- the rig -------------------------------------------------------------------------------------------------------

enum End {
    Done(Box<Done>),
    Failed(Box<Failed>),
}

/// Plays the transport: records what the machine sends and asks for, and ticks the wait in force when told to.
struct Rig {
    m: Box<dyn Machine>,
    sent: Vec<Vec<u8>>,
    entries: Vec<String>,
    wait: Option<Duration>,
    end: Option<End>,
    bauds: Vec<u32>,
    backups: Vec<Backup>,
    progress: Vec<Progress>,
    /// Do not call `backup_saved` by itself.
    hold_backup: bool,
    /// Frames of `sent` the radio has been shown.
    shown: usize,
}

impl Rig {
    fn new(m: impl Machine + 'static) -> Rig {
        Rig {
            m: Box::new(m),
            sent: Vec::new(),
            entries: Vec::new(),
            wait: None,
            end: None,
            bauds: Vec::new(),
            backups: Vec::new(),
            progress: Vec::new(),
            hold_backup: false,
            shown: 0,
        }
    }

    fn apply(&mut self, actions: Vec<Action>) {
        if !actions.is_empty() {
            self.wait = None;
        }
        for a in actions {
            match a {
                Action::Send(s) => {
                    assert!(self.end.is_none(), "a frame after the end");
                    self.entries.push(s.entry().to_owned());
                    self.sent.push(s.into_frame());
                }
                Action::Wait(d) => self.wait = Some(d),
                Action::SetBaud(b) => self.bauds.push(b),
                Action::Progress(p) => self.progress.push(p),
                Action::SaveBackup(b) => {
                    self.backups.push(*b);
                    if !self.hold_backup {
                        let more = self.m.backup_saved();
                        self.apply(more);
                    }
                }
                Action::Done(d) => {
                    assert!(self.end.is_none(), "two endings");
                    self.end = Some(End::Done(d));
                }
                Action::Failed(f) => {
                    assert!(self.end.is_none(), "two endings");
                    self.end = Some(End::Failed(f));
                }
            }
        }
    }

    fn start(&mut self) {
        let a = self.m.start();
        self.apply(a);
    }

    fn feed(&mut self, bytes: &[u8]) {
        let a = self.m.feed(bytes);
        self.apply(a);
    }

    fn tick(&mut self, d: Duration) {
        let a = self.m.tick(d);
        self.apply(a);
    }

    /// Let the wait in force run out.
    fn timeout(&mut self) {
        let d = self.wait.expect("the machine is waiting");
        self.tick(d);
    }

    fn disconnect(&mut self) {
        let a = self.m.disconnected();
        self.apply(a);
    }

    fn done(&self) -> &Done {
        match &self.end {
            Some(End::Done(d)) => d,
            Some(End::Failed(f)) => panic!("failed: {}", f.failure),
            None => panic!("not ended"),
        }
    }

    fn failed(&self) -> &Failed {
        match &self.end {
            Some(End::Failed(f)) => f,
            Some(End::Done(d)) => panic!("done: {:?}", d.status),
            None => panic!("not ended"),
        }
    }

    /// `status:reason` of a failure.
    fn why(&self) -> String {
        let f = self.failed();
        format!("{}:{}", f.failure.status(), f.failure.reason())
    }

    fn count(&self, prefix: &[u8]) -> usize {
        self.sent.iter().filter(|f| f.starts_with(prefix)).count()
    }
}

trait Radio {
    fn respond(&mut self, frame: &[u8]) -> Vec<Vec<u8>>;
}

/// The host sends, the radio answers, and when neither moves the wait in force runs out.
fn pump(rig: &mut Rig, radio: &mut dyn Radio) {
    for _ in 0..200_000 {
        if rig.end.is_some() {
            return;
        }
        if rig.shown < rig.sent.len() {
            let frame = rig.sent[rig.shown].clone();
            rig.shown += 1;
            for chunk in radio.respond(&frame) {
                rig.feed(&chunk);
            }
        } else if rig.wait.is_none() {
            return; // stalled: the machine waits for the caller (backup_saved)
        } else {
            rig.timeout();
        }
    }
    panic!("the sequence does not end");
}

// ---- gates ---------------------------------------------------------------------------------------------------------

fn opts(keys: &[&str]) -> BTreeSet<String> {
    keys.iter().map(|k| (*k).to_owned()).collect()
}

fn gate(path: GatePath, keys: &[&str]) -> Gate {
    Gate::load("ftx1", path, &opts(keys), None).unwrap()
}

/// A gate whose dictionary lacks the entries `drop`.
fn narrowed(path: GatePath, keys: &[&str], drop: &[&str]) -> Gate {
    let s = spec().unwrap();
    let mut doc = s.protocol_ftx1.clone();
    for list in ["read_allowlist", "write_set"] {
        doc[list]
            .as_array_mut()
            .unwrap()
            .retain(|e| !drop.contains(&e["id"].as_str().unwrap()));
    }
    Gate::from_documents(&doc, Some(&s.menu_ftx1), path, &opts(keys), None).unwrap()
}

fn fx() -> Ftx1Frames {
    Ftx1Frames::load().unwrap()
}

fn p() -> &'static Ftx1Params {
    Ftx1Params::load().unwrap()
}

// ---- the fake FTX-1 ------------------------------------------------------------------------------------------------

type Tweak = Box<dyn FnMut(&[u8], &mut Vec<Vec<u8>>)>;

struct Fake {
    f: Ftx1Frames,
    image: Vec<u8>,
    id: Option<String>,
    ve: [Option<String>; 6],
    model: String,
    usage: u32,
    ex: BTreeMap<String, String>,
    cat: BTreeMap<String, String>,
    /// Requests ignored after `PS9;` (the restart).
    restart_ignores: usize,
    restarting: usize,
    ex_reject: BTreeSet<String>,
    /// Sets that are accepted but change nothing.
    ex_ignore: BTreeSet<String>,
    cat_reject: bool,
    store_writes: bool,
    ack: bool,
    /// After a block write: flip these bits (a radio-owned byte).
    flip: Option<(usize, u8)>,
    tweak: Option<Tweak>,
    log: Vec<Vec<u8>>,
}

impl Fake {
    fn new() -> Fake {
        let f = fx();
        let usage = f.usage;
        let image: Vec<u8> = (0..usage as usize).map(|i| (i * 7 % 251) as u8).collect();
        let ve = [
            Some("0113"),
            Some("0110"),
            Some("0106"),
            Some("0110"),
            None,
            None,
        ]
        .map(|v| v.map(str::to_owned));
        let ex = [
            ("01-01-01", "+00"),
            ("01-02-03", "+00"),
            ("04-02-05", "0"),
            ("05-01-01", "+000"),
            ("03-01-05", "0"),
        ]
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
        let cat = [
            ("DA;", "00101010"),
            ("KS;", "020"),
            ("SD;", "04"),
            ("KM1;", "CQ TEST"),
            ("SS06;", "00000"),
        ]
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
        Fake {
            model: f.model_code.clone(),
            id: Some(f.radio_id.clone()),
            f,
            image,
            ve,
            usage,
            ex,
            cat,
            restart_ignores: 0,
            restarting: 0,
            ex_reject: BTreeSet::new(),
            ex_ignore: BTreeSet::new(),
            cat_reject: false,
            store_writes: true,
            ack: true,
            flip: None,
            tweak: None,
            log: Vec::new(),
        }
    }

    fn block_data(&self, addr: usize, n: usize) -> Vec<u8> {
        (addr..addr + n)
            .map(|i| self.image.get(i).copied().unwrap_or(0xFF))
            .collect()
    }

    fn reply(&mut self, req: &[u8]) -> Vec<Vec<u8>> {
        let f = self.f.clone();
        if req == f.id_request {
            return self
                .id
                .iter()
                .map(|i| format!("ID{i};").into_bytes())
                .collect();
        }
        if req.len() == 4 && req.starts_with(b"VE") && req[3] == b';' {
            let n = usize::from(req[2] - b'0');
            return vec![match &self.ve[n] {
                Some(v) => f.ve_answer(req[2] - b'0', v),
                None => b"?;".to_vec(),
            }];
        }
        if req == f.a2_request {
            return vec![f.a2_answer(&self.model, 0, 0x30)];
        }
        if req == f.a1_request {
            return vec![f.a1_answer(self.usage, 0x30)];
        }
        if req.starts_with(b"A0R") {
            let b = f.parse_a0r_request(req).unwrap();
            let data = self.block_data(b.address as usize, usize::from(b.length));
            return vec![f.a0r_answer(b.address, b.length, &data, b.key, true)];
        }
        if req.starts_with(b"A0W") {
            let b = f.parse_a0w_request(req).unwrap();
            if self.store_writes {
                let a = b.address as usize;
                self.image[a..a + usize::from(b.length)]
                    .copy_from_slice(&b.data[..usize::from(b.length)]);
                if let Some((at, mask)) = self.flip {
                    self.image[at] ^= mask;
                }
            }
            return if self.ack {
                vec![f.a0w_ack(b.key)]
            } else {
                Vec::new()
            };
        }
        if req == f.power_frame {
            self.restarting = self.restart_ignores;
            return Vec::new();
        }
        if let Some((key, value)) = f.parse_ex(req) {
            if value.is_empty() {
                return vec![match self.ex.get(&key) {
                    Some(v) => f.ex_set(&key, v.as_bytes()).unwrap(),
                    None => b"?;".to_vec(),
                }];
            }
            if self.ex_reject.contains(&key) {
                return vec![b"?;".to_vec()];
            }
            if !self.ex_ignore.contains(&key) {
                self.ex.insert(key, String::from_utf8(value).unwrap());
            }
            return Vec::new();
        }
        if f.cat_reads.iter().any(|r| r == req) {
            let key = String::from_utf8(req.to_vec()).unwrap();
            return vec![match self.cat.get(&key) {
                Some(v) => [&req[..req.len() - 1], v.as_bytes(), b";"].concat(),
                None => [&req[..req.len() - 1], b";"].concat(),
            }];
        }
        if let Some(read) = f
            .cat_reads
            .iter()
            .filter(|r| req.starts_with(&r[..r.len() - 1]))
            .max_by_key(|r| r.len())
        {
            if self.cat_reject {
                return vec![b"?;".to_vec()];
            }
            let value = String::from_utf8(req[read.len() - 1..req.len() - 1].to_vec()).unwrap();
            self.cat
                .insert(String::from_utf8(read.clone()).unwrap(), value);
        }
        Vec::new()
    }
}

impl Radio for Fake {
    fn respond(&mut self, req: &[u8]) -> Vec<Vec<u8>> {
        self.log.push(req.to_vec());
        if self.restarting > 0 {
            self.restarting -= 1;
            return Vec::new();
        }
        let mut out = self.reply(req);
        if let Some(t) = &mut self.tweak {
            t(req, &mut out);
        }
        out
    }
}

fn read_rig(cfg: Ftx1ReadConfig, keys: &[&str]) -> Rig {
    Rig::new(Ftx1Read::new(gate(GatePath::Read, keys), cfg).unwrap())
}

fn read_cfg(plan: ReadPlan) -> Ftx1ReadConfig {
    Ftx1ReadConfig {
        plan,
        ..Ftx1ReadConfig::default()
    }
}

fn run_read(cfg: Ftx1ReadConfig, keys: &[&str], radio: &mut Fake) -> Rig {
    let mut rig = read_rig(cfg, keys);
    rig.start();
    pump(&mut rig, radio);
    rig
}

fn detail<'a>(rig: &'a Rig, key: &str) -> &'a Value {
    let d = match &rig.end {
        Some(End::Done(d)) => &d.details,
        Some(End::Failed(f)) => &f.details,
        None => panic!("not ended"),
    };
    d.get(key).unwrap_or(&Value::Null)
}

// ---- the facts read from the sequences -----------------------------------------------------------------------------

#[test]
fn the_sequences_give_timing_retries_and_plans() {
    let p = p();
    assert_eq!(p.default_baud, 38400);
    assert_eq!(p.char_bits, 10);
    assert_eq!(p.baud_candidates, [115_200, 38400, 19200, 9600, 4800]);
    assert_eq!(p.unit_count, 6);
    assert_eq!(p.variant_unit, 4);
    assert_eq!(p.read_key, 0x30);
    assert_eq!(
        (p.idle_floor, p.idle_chars),
        (Duration::from_millis(150), 30)
    );
    assert_eq!(p.accessory, (0x3CA3, 0x3CA4));
    assert_eq!(p.default_regions, ["MEM-CH", "MEM-CH INFO", "HOME"]);
    assert_eq!(p.optional_regions, ["PMG", "rt_extra"]);
    assert_eq!(p.min_firmware, (1, 10));
    assert_eq!(p.ignore_readback, [(8456, 8457)]);
    assert_eq!(p.cat_opt_in, "cat_settings");
    assert_eq!(p.ex_read_keys.len(), 402);
    assert_eq!(p.p105_keys.len(), 10);
    assert_eq!(
        p.gated_keys.get("03-01-05").map(String::as_str),
        Some("link_change")
    );
    assert_eq!(p.regions.len(), 6);
    let r = &p.read;
    let ms = Duration::from_millis;
    assert_eq!(
        (r.id.first_drain, r.id.id, r.id.ve),
        (ms(50), Duration::from_secs(1), Duration::from_secs(1))
    );
    assert_eq!(
        (r.baud_drain, r.baud_probe, r.block, r.block_pause),
        (ms(50), ms(300), Duration::from_secs(1), ms(10))
    );
    assert_eq!(
        (r.ex, r.cat, r.p105),
        (
            Duration::from_secs(1),
            Duration::from_secs(1),
            Duration::from_secs(1)
        )
    );
    let w = &p.write;
    assert_eq!(
        (w.id.id, w.id.a2, w.id.a1),
        (
            Duration::from_secs(2),
            Duration::from_secs(2),
            Duration::from_secs(2)
        )
    );
    assert_eq!(
        (w.backup_block, w.backup_retries, w.backup_retry_drain),
        (Duration::from_secs(2), 1, ms(300))
    );
    assert_eq!(
        (w.backup_pause, w.backup_ex, w.block_pause, w.ack),
        (
            ms(10),
            Duration::from_secs(1),
            ms(10),
            Duration::from_secs(2)
        )
    );
    assert_eq!(
        (w.before_power, w.restart_wait, w.restart_limit),
        (ms(150), Duration::from_secs(3), Duration::from_secs(60))
    );
    assert_eq!(
        (w.probe_drain, w.probe, w.readback),
        (ms(50), Duration::from_secs(1), Duration::from_secs(2))
    );
    assert_eq!(
        (w.ex_set_drain, w.ex_readback, w.cat_pause, w.cat_drain),
        (ms(30), Duration::from_secs(1), ms(50), ms(30))
    );
    let t = Ft3185Params::load().unwrap();
    assert_eq!(
        (t.start, t.frame),
        (Duration::from_secs(300), Duration::from_secs(5))
    );
}

#[test]
fn a_sequence_that_lacks_a_fact_does_not_load() {
    let s = spec().unwrap();
    let mut doc = s.protocol_ftx1.clone();
    doc["sequences"]
        .as_array_mut()
        .unwrap()
        .retain(|q| q["key"] != "jayt_write");
    assert!(Ftx1Params::from_document(&doc)
        .unwrap_err()
        .to_string()
        .contains("no sequence jayt_write"));
    let mut doc = s.protocol_ftx1.clone();
    doc["link"]["serial"]["baud"]["default"] = json!("fast");
    assert!(Ftx1Params::from_document(&doc).is_err());
    let mut doc = s.protocol_ft3185.clone();
    let steps = doc["sequences"][1]["steps"].as_array_mut().unwrap();
    let start = steps
        .iter_mut()
        .find(|s| s["expect"]["command"] == "START")
        .unwrap();
    start["expect"]["timeout_s"] = json!(7);
    assert!(Ft3185Params::from_document(&doc)
        .unwrap_err()
        .to_string()
        .contains("wait differently"));
}

#[test]
fn a_missing_or_malformed_sequence_fact_does_not_load() {
    let s = spec().unwrap();
    // each structured fact: removing it, or making it the wrong kind of value, fails loading (no prose fallback)
    for (path, wrong) in [
        ("/sequence_facts/baud_candidates", json!([])),
        ("/sequence_facts/baud_candidates", json!(["x"])),
        ("/sequence_facts/baud_candidates", json!("x")),
        ("/sequence_facts/ve_units/last", json!("x")),
        ("/sequence_facts/ve_units/last", json!(255)),
        ("/sequence_facts/ve_units/last", json!(1000)),
        ("/sequence_facts/block_idle_gap/seconds", json!(-1)),
        ("/sequence_facts/block_idle_gap/character_times", json!(-1)),
        (
            "/sequence_facts/block_idle_gap/character_times",
            json!(1u64 << 40),
        ),
        ("/sequence_facts/backup_retry_drain_s", json!("x")),
        ("/sequence_facts/restart_limit_s", json!("x")),
        ("/sequence_facts/accessory_flag_offsets", json!([1])),
        ("/sequence_facts/default_write_regions", json!("x")),
        ("/sequence_facts/default_write_regions", json!([1])),
        ("/sequence_facts/optional_write_regions", json!(null)),
        ("/sequence_facts/variant_unit", json!(300)),
        ("/sequence_facts/block_read_key", json!(256)),
        ("/gates/identity/min_firmware/major", json!("x")),
        ("/gates/identity/min_firmware/minor", json!(1u64 << 40)),
    ] {
        let mut doc = s.protocol_ftx1.clone();
        *doc.pointer_mut(path).unwrap() = wrong;
        assert!(Ftx1Params::from_document(&doc).is_err(), "{path}");
        let mut doc = s.protocol_ftx1.clone();
        let (parent, key) = path.rsplit_once('/').unwrap();
        doc.pointer_mut(parent)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove(key);
        assert!(Ftx1Params::from_document(&doc).is_err(), "{path} removed");
    }
    let mut doc = s.protocol_ftx1.clone();
    doc.as_object_mut().unwrap().remove("sequence_facts");
    assert!(Ftx1Params::from_document(&doc)
        .unwrap_err()
        .to_string()
        .contains("no sequence_facts"));
}

#[test]
fn keys_are_never_zero_and_repeatable() {
    let mut a = keys_from_seed(5);
    let mut b = keys_from_seed(5);
    let ka: Vec<u8> = (0..2000).map(|_| a()).collect();
    assert!(ka.iter().all(|&k| k != 0));
    assert_eq!(ka, (0..2000).map(|_| b()).collect::<Vec<u8>>());
    assert!(ka.iter().collect::<BTreeSet<_>>().len() > 100);
}

#[test]
fn outcome_names_match_the_transcript_schema() {
    let schema: Value = serde_json::from_str(include_str!(
        "../../../../../spec/schema/protocol_transcript.schema.json"
    ))
    .unwrap();
    let reasons: BTreeSet<&str> = schema["$defs"]["outcome"]["properties"]["reason"]["anyOf"][1]
        ["enum"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r.as_str().unwrap())
        .collect();
    let mut ours = BTreeSet::new();
    for a in [
        Abort::WrongRadio,
        Abort::NoAnswer,
        Abort::ModelMismatch,
        Abort::UsageMismatch,
        Abort::BadFrame,
        Abort::BlockTimeout,
        Abort::BlockShort,
        Abort::BlockBcc,
        Abort::BlockEcho,
        Abort::NoAck,
        Abort::RestartTimeout,
        Abort::ReadbackFailed,
        Abort::Disconnect,
        Abort::Timeout,
        Abort::Truncated,
        Abort::BadChecksum,
        Abort::BadAddress,
        Abort::UnexpectedFrame,
        Abort::RequestInGap,
        Abort::BadRequest,
        Abort::RadioInTransmitMode,
        Abort::Incomplete,
    ] {
        ours.insert(a.as_str());
        assert_eq!(Failure::Aborted(a).status(), "aborted");
    }
    for r in [
        Refuse::BackupDirMissing,
        Refuse::NoVe0,
        Refuse::ModelMismatch,
        Refuse::UsageMismatch,
        Refuse::FirmwareTooOld,
        Refuse::WrongRadio,
        Refuse::NoAnswer,
        Refuse::TargetSize,
        Refuse::LinkChange,
        Refuse::FirmwareMismatch,
        Refuse::NotAdmitted,
        Refuse::WrongModel,
        Refuse::NoBackup,
        Refuse::BackupModel,
    ] {
        ours.insert(r.as_str());
        let f = Failure::Refused {
            reason: r,
            gate: None,
        };
        assert_eq!(f.status(), "refused");
        assert_eq!(f.to_string(), format!("refused: {}", r.as_str()));
    }
    assert_eq!(ours, reasons);
    let g = Failure::Refused {
        reason: Refuse::NotAdmitted,
        gate: Some(Refused::NoEntry(GatePath::Read)),
    };
    assert!(g.to_string().contains("no read path entry"));
    assert_eq!(
        Failure::Aborted(Abort::NoAck).to_string(),
        "aborted: no_ack"
    );
    assert_eq!(Status::Completed.as_str(), "completed");
    assert_eq!(Status::DryRun.as_str(), "dry_run");
    assert_eq!(Status::WrittenDifferent.as_str(), "written_different");
}

// ---- common behaviour ----------------------------------------------------------------------------------------------

#[test]
fn machines_need_the_gate_of_their_path() {
    assert!(Ftx1Read::new(gate(GatePath::Write, &[]), Ftx1ReadConfig::default()).is_err());
    assert!(Ftx1Identify::new(gate(GatePath::Write, &[]), BaudMode::Default).is_err());
    assert!(Ft3185Read::new(
        Gate::load("ft3185", GatePath::Write, &BTreeSet::new(), None).unwrap()
    )
    .is_err());
    let target = vec![0; 6356];
    let cfg = Ft3185WriteConfig {
        target: target.clone(),
        live: false,
        backup: None,
    };
    assert!(Ft3185Write::new(
        Gate::load("ft3185", GatePath::Read, &BTreeSet::new(), None).unwrap(),
        cfg
    )
    .is_err());
    assert!(Ftx1Write::new(gate(GatePath::Read, &[]), write_cfg(vec![0; 129_011])).is_err());
}

#[test]
fn a_bad_ex_key_in_a_config_is_a_request_error() {
    let cfg = Ftx1ReadConfig {
        ex_keys: vec!["1-2-3".into()],
        ..Ftx1ReadConfig::default()
    };
    assert!(Ftx1Read::new(gate(GatePath::Read, &[]), cfg).is_err());
    let mut w = write_cfg(vec![0; 129_011]);
    w.ex_target.insert("nonsense".into(), "1".into());
    assert!(Ftx1Write::new(gate(GatePath::Write, &[]), w).is_err());
    let mut w = write_cfg(vec![0; 129_011]);
    w.ex_target.insert("01-01-01".into(), "\u{20ac}".into());
    assert!(Ftx1Write::new(gate(GatePath::Write, &[]), w).is_err());
}

#[test]
fn a_refused_frame_ends_the_sequence_and_is_never_emitted() {
    // a read gate without the ID entry: the ID request is the first frame
    let mut rig = Rig::new(
        Ftx1Identify::new(narrowed(GatePath::Read, &[], &["R1"]), BaudMode::Default).unwrap(),
    );
    rig.start();
    assert!(rig.end.is_none());
    rig.timeout(); // the drain before the first command
    assert!(rig.sent.is_empty(), "the refused ID request was emitted");
    let f = rig.failed();
    assert!(matches!(
        f.failure,
        Failure::Refused {
            reason: Refuse::NotAdmitted,
            gate: Some(Refused::NoEntry(GatePath::Read))
        }
    ));
    assert_eq!(rig.why(), "refused:not_admitted");
    // everything after the end is silent
    assert!(rig.m.feed(b"ID0840;").is_empty());
    assert!(rig.m.tick(Duration::from_secs(9)).is_empty());
    assert!(rig.m.disconnected().is_empty());
    assert!(rig.m.start().is_empty());
}

#[test]
fn every_emitted_frame_names_the_entry_that_admitted_it() {
    let mut rig = read_rig(read_cfg(ReadPlan::None), &[]);
    rig.start();
    pump(&mut rig, &mut Fake::new());
    assert_eq!(rig.entries[0], "R1");
    assert!(rig.entries[1..7].iter().all(|e| e == "R2"));
    assert_eq!(&rig.entries[7..9], ["R3", "R3"]);
    assert_eq!(rig.entries.len(), rig.sent.len());
}

#[test]
fn a_disconnect_ends_the_sequence() {
    let mut rig = read_rig(read_cfg(ReadPlan::Rt), &[]);
    rig.start();
    rig.disconnect();
    assert_eq!(rig.why(), "aborted:disconnect");
    assert!(rig.m.disconnected().is_empty());
}

// ---- identify ------------------------------------------------------------------------------------------------------

#[test]
fn identify_reports_the_radio() {
    let mut rig =
        Rig::new(Ftx1Identify::new(gate(GatePath::Read, &[]), BaudMode::Default).unwrap());
    rig.start();
    pump(&mut rig, &mut Fake::new());
    let d = rig.done();
    assert_eq!(d.status, Status::Completed);
    assert!(d.image.is_none());
    assert_eq!(rig.bauds, [38400]);
    assert_eq!(d.details.get("id"), Some(&json!("0840")));
    assert_eq!(
        d.details.get("ve"),
        Some(&json!({"0": "0113", "1": "0110", "2": "0106", "3": "0110", "4": null, "5": null}))
    );
    assert_eq!(d.details.get("variant"), Some(&json!("field")));
    assert_eq!(d.details.get("model"), Some(&json!("AH084M")));
    assert_eq!(d.details.get("usage"), Some(&json!(129_011)));
    assert_eq!(rig.sent[0], b"ID;");
    assert_eq!(rig.sent[1], b"VE0;");
}

#[test]
fn the_variant_follows_the_variant_unit() {
    let mut optima = Fake::new();
    optima.ve[4] = Some("0114".into());
    let rig = run_read(read_cfg(ReadPlan::None), &[], &mut optima);
    assert_eq!(detail(&rig, "variant"), "optima");
    let mut silent = Fake::new();
    silent.tweak = Some(Box::new(|req, out| {
        if req == b"VE4;" {
            out.clear();
        }
    }));
    let rig = run_read(read_cfg(ReadPlan::None), &[], &mut silent);
    assert_eq!(detail(&rig, "variant"), "unknown");
}

#[test]
fn a_fixed_baud_is_set_and_the_baud_search_stops_at_the_first_answer() {
    let cfg = Ftx1ReadConfig {
        baud: BaudMode::Fixed(9600),
        ..read_cfg(ReadPlan::None)
    };
    let mut rig = read_rig(cfg, &[]);
    rig.start();
    pump(&mut rig, &mut Fake::new());
    assert_eq!(rig.bauds, [9600]);
    // the radio answers VE0 only at 19200: 115200, 38400 and 19200 are tried
    struct Rated(Fake, std::rc::Rc<std::cell::Cell<u32>>);
    impl Radio for Rated {
        fn respond(&mut self, f: &[u8]) -> Vec<Vec<u8>> {
            if self.1.get() == 19200 {
                self.0.respond(f)
            } else {
                Vec::new()
            }
        }
    }
    let baud = std::rc::Rc::new(std::cell::Cell::new(0));
    let mut radio = Rated(Fake::new(), baud.clone());
    let cfg = Ftx1ReadConfig {
        baud: BaudMode::Auto,
        ..read_cfg(ReadPlan::None)
    };
    let mut rig = read_rig(cfg, &[]);
    rig.start();
    let mut handled = 0;
    let mut seen = 0;
    while rig.end.is_none() {
        // the transport applies SetBaud before the next frame
        while seen < rig.bauds.len() {
            baud.set(rig.bauds[seen]);
            seen += 1;
        }
        if handled < rig.sent.len() {
            let f = rig.sent[handled].clone();
            handled += 1;
            for c in radio.respond(&f) {
                rig.feed(&c);
            }
        } else {
            rig.timeout();
        }
    }
    assert_eq!(rig.bauds, [115_200, 38400, 19200]);
    assert_eq!(rig.done().details.get("baud"), Some(&json!(19200)));
    assert_eq!(rig.done().status, Status::Completed);
}

#[test]
fn the_baud_search_without_an_answer_aborts() {
    let mut radio = Fake::new();
    radio.tweak = Some(Box::new(|_, out| out.clear()));
    let rig = run_read(
        Ftx1ReadConfig {
            baud: BaudMode::Auto,
            ..read_cfg(ReadPlan::None)
        },
        &[],
        &mut radio,
    );
    assert_eq!(rig.why(), "aborted:no_answer");
    assert_eq!(rig.bauds, [115_200, 38400, 19200, 9600, 4800]);
    assert_eq!(rig.count(b"VE0;"), 5);
}

// ---- read ----------------------------------------------------------------------------------------------------------

#[test]
fn a_full_read_assembles_the_image() {
    let mut radio = Fake::new();
    radio.ve[4] = Some("0114".into());
    radio.image[0x3CA3] = 1; // an SPA-1 is attached
    let cfg = Ftx1ReadConfig {
        ex_keys: vec!["01-01-01".into(), "01-03-37".into()],
        ..read_cfg(ReadPlan::Rt)
    };
    let rig = run_read(cfg, &[], &mut radio);
    let d = rig.done();
    assert_eq!(d.image.as_deref(), Some(&radio.image[..]));
    assert_eq!(rig.count(b"A0R"), 126);
    assert_eq!(d.details.get("covered"), Some(&json!([[0, 129_011]])));
    assert_eq!(d.details.get("variant_agrees"), Some(&json!(true)));
    assert_eq!(
        d.details.get("ex"),
        Some(&json!({"01-01-01": "+00", "01-03-37": null}))
    );
    assert!(d.details.get("cat").is_none() && d.details.get("p105").is_none());
}

#[test]
fn the_variant_check_notices_a_disagreeing_flag() {
    let mut radio = Fake::new();
    radio.ve[4] = Some("0114".into()); // VE4 answers, the flag byte says no accessory
    radio.image[0x3CA3] = 0;
    let rig = run_read(read_cfg(ReadPlan::Rt), &[], &mut radio);
    assert_eq!(detail(&rig, "variant_agrees"), false);
}

#[test]
fn the_adms_plan_reads_only_the_default_regions() {
    let mut radio = Fake::new();
    let rig = run_read(read_cfg(ReadPlan::Adms), &[], &mut radio);
    let d = rig.done();
    assert_eq!(rig.count(b"A0R"), 102);
    assert_eq!(
        d.details.get("covered"),
        Some(&json!([[8313, 10877], [28886, 129_011]]))
    );
    assert!(
        d.details.get("variant_agrees").is_none(),
        "the accessory flags were not read"
    );
    let image = d.image.as_ref().unwrap();
    assert_eq!(&image[8313..10877], &radio.image[8313..10877]);
    assert!(image[..8313].iter().all(|&b| b == 0));
}

#[test]
fn no_plan_reads_no_image() {
    let rig = run_read(read_cfg(ReadPlan::None), &[], &mut Fake::new());
    assert!(rig.done().image.is_none());
    assert_eq!(rig.count(b"A0R"), 0);
    assert_eq!(rig.done().details.get("covered"), Some(&json!([])));
    assert_eq!(rig.done().details.get("ex"), Some(&json!({})));
}

#[test]
fn cat_and_p105_reads_need_their_opt_ins() {
    let cfg = Ftx1ReadConfig {
        cat: true,
        p105: true,
        ..read_cfg(ReadPlan::None)
    };
    let rig = run_read(cfg.clone(), &["cat_settings", "p105"], &mut Fake::new());
    let d = rig.done();
    assert_eq!(d.details.get("cat").unwrap().as_object().unwrap().len(), 22);
    assert_eq!(d.details.get("cat").unwrap()["KS;"], "020");
    assert_eq!(d.details.get("cat").unwrap()["KM2;"], "");
    assert_eq!(
        d.details.get("p105").unwrap().as_object().unwrap().len(),
        10
    );
    assert_eq!(d.details.get("p105").unwrap()["05-01-01"], "+000");
    assert_eq!(d.details.get("p105").unwrap()["05-01-02"], Value::Null);
    // without the p105 opt-in the first P1 05 read is refused: ex and cat are recorded, p105 is not
    let rig = run_read(cfg.clone(), &["cat_settings"], &mut Fake::new());
    assert_eq!(rig.why(), "refused:not_admitted");
    assert!(
        rig.failed().details.get("cat").is_some() && rig.failed().details.get("p105").is_none()
    );
    assert_eq!(rig.count(b"EX05"), 0);
    // without cat_settings the first CAT read is refused
    let rig = run_read(cfg, &["p105"], &mut Fake::new());
    assert_eq!(rig.why(), "refused:not_admitted");
    assert!(rig.failed().details.get("cat").is_none());
}

#[test]
fn p105_alone_after_ex() {
    let cfg = Ftx1ReadConfig {
        p105: true,
        ex_keys: vec!["01-01-01".into()],
        ..read_cfg(ReadPlan::None)
    };
    let rig = run_read(cfg, &["p105"], &mut Fake::new());
    assert_eq!(
        rig.done().details.get("ex"),
        Some(&json!({"01-01-01": "+00"}))
    );
    assert!(rig.done().details.get("p105").is_some());
}

#[test]
fn identity_mismatches_abort_a_read() {
    let mut r = Fake::new();
    r.id = Some("0841".into());
    assert_eq!(
        run_read(read_cfg(ReadPlan::Rt), &[], &mut r).why(),
        "aborted:wrong_radio"
    );
    assert_eq!(r.log.len(), 1, "nothing follows a wrong ID");
    let mut r = Fake::new();
    r.model = "AH085X".into();
    assert_eq!(
        run_read(read_cfg(ReadPlan::Rt), &[], &mut r).why(),
        "aborted:model_mismatch"
    );
    let mut r = Fake::new();
    r.usage = 129_012;
    assert_eq!(
        run_read(read_cfg(ReadPlan::Rt), &[], &mut r).why(),
        "aborted:usage_mismatch"
    );
    let mut r = Fake::new();
    r.tweak = Some(Box::new(|req, out| {
        if req.starts_with(b"A2") {
            out.clear();
        }
    }));
    assert_eq!(
        run_read(read_cfg(ReadPlan::Rt), &[], &mut r).why(),
        "aborted:no_answer"
    );
    let mut r = Fake::new();
    r.tweak = Some(Box::new(|req, out| {
        if req.starts_with(b"A1") {
            out.clear();
        }
    }));
    assert_eq!(
        run_read(read_cfg(ReadPlan::Rt), &[], &mut r).why(),
        "aborted:no_answer"
    );
    // a missing ID answer is not an abort
    let mut r = Fake::new();
    r.id = None;
    let rig = run_read(read_cfg(ReadPlan::None), &[], &mut r);
    assert_eq!(rig.done().details.get("id"), Some(&Value::Null));
}

fn block_fault(nth: usize, f: fn(&mut Vec<Vec<u8>>)) -> Fake {
    let mut r = Fake::new();
    let mut n = 0;
    r.tweak = Some(Box::new(move |req, out| {
        if req.starts_with(b"A0R") {
            n += 1;
            if n == nth {
                f(out);
            }
        }
    }));
    r
}

#[test]
fn block_answers_are_checked() {
    type Fault = fn(&mut Vec<Vec<u8>>);
    let cases: [(Fault, &str); 7] = [
        (|o| o.clear(), "aborted:block_timeout"),
        // a good frame cut to half: idle runs out with half a frame
        (|o| o[0].truncate(500), "aborted:block_short"),
        // wrong BCC at full length
        (
            |o| {
                let n = o[0].len();
                o[0][n - 2] ^= 1;
            },
            "aborted:block_bcc",
        ),
        // wrong BCC at another length
        (
            |o| {
                o[0].truncate(600);
                let n = o[0].len();
                o[0][n - 2] ^= 1;
            },
            "aborted:block_short",
        ),
        // another command
        (|o| o[0][0] = b'B', "aborted:block_short"),
        // an answer to another address
        (
            |o| {
                let f = fx();
                let data = vec![0; 1024];
                o[0] = f.a0r_answer(4096, 1024, &data, 0x30, true);
            },
            "aborted:block_echo",
        ),
        // a valid but oddly long answer
        (
            |o| {
                let f = fx();
                o[0] = f.a0r_answer(2048, 100, &[1; 100], 0x30, false);
            },
            "aborted:block_echo",
        ),
    ];
    for (i, (fault, want)) in cases.into_iter().enumerate() {
        let mut radio = block_fault(3, fault);
        let rig = run_read(read_cfg(ReadPlan::Rt), &[], &mut radio);
        assert!(
            matches!(rig.end, Some(End::Failed(_))),
            "case {i} ended normally"
        );
        assert_eq!(rig.why(), want, "case {i}");
    }
}

#[test]
fn a_block_answer_may_arrive_in_pieces() {
    let mut radio = Fake::new();
    radio.tweak = Some(Box::new(|req, out| {
        if req.starts_with(b"A0R") && out.len() == 1 {
            let whole = out.remove(0);
            for chunk in whole.chunks(256) {
                out.push(chunk.to_vec());
            }
        }
    }));
    let rig = run_read(read_cfg(ReadPlan::Rt), &[], &mut radio);
    assert_eq!(rig.done().image.as_deref(), Some(&radio.image[..]));
}

#[test]
fn a_block_answer_that_stalls_waits_for_the_idle_gap() {
    let mut rig = read_rig(read_cfg(ReadPlan::Rt), &[]);
    rig.start();
    let mut radio = Fake::new();
    let mut handled = 0;
    // run until the first block request is out
    while rig.count(b"A0R") == 0 {
        if handled < rig.sent.len() {
            let f = rig.sent[handled].clone();
            handled += 1;
            for c in radio.respond(&f) {
                rig.feed(&c);
            }
        } else {
            rig.timeout();
        }
    }
    let wait_first = rig.wait.unwrap();
    // 1.0 s plus the line time of the answer at 38400 baud
    assert!(
        wait_first > Duration::from_millis(1269) && wait_first < Duration::from_millis(1271),
        "{wait_first:?}"
    );
    let req = rig.sent.last().unwrap().clone();
    let answer = radio.respond(&req).remove(0);
    rig.feed(&answer[..100]);
    assert_eq!(
        rig.wait,
        Some(Duration::from_millis(150)),
        "after the first byte the idle gap rules"
    );
    rig.feed(&answer[100..200]);
    assert_eq!(
        rig.wait,
        Some(Duration::from_millis(150)),
        "every byte restarts the gap"
    );
    rig.timeout();
    assert_eq!(rig.why(), "aborted:block_short");
}

#[test]
fn ascii_answers_are_matched_by_prefix_and_strays_are_skipped() {
    let cfg = Ftx1ReadConfig {
        ex_keys: vec![
            "01-01-01".into(),
            "01-02-03".into(),
            "04-02-05".into(),
            "01-03-37".into(),
        ],
        ..read_cfg(ReadPlan::None)
    };
    let mut radio = Fake::new();
    let mut n = 0;
    radio.tweak = Some(Box::new(move |req, out| {
        if req.starts_with(b"EX") {
            n += 1;
            match n {
                // a stray answer ahead of the right one
                1 => out.insert(0, b"ID0840;".to_vec()),
                // the answer comes late: nothing now, it is delivered after the next request
                2 => out.clear(),
                _ => {}
            }
        }
    }));
    let rig = run_read(cfg, &[], &mut radio);
    assert_eq!(
        rig.done().details.get("ex"),
        Some(&json!({"01-01-01": "+00", "01-02-03": null, "04-02-05": "0", "01-03-37": null}))
    );
}

#[test]
fn a_partial_ascii_frame_is_dropped_when_the_wait_ends() {
    let cfg = Ftx1ReadConfig {
        ex_keys: vec!["01-01-01".into(), "01-02-03".into()],
        ..read_cfg(ReadPlan::None)
    };
    let mut radio = Fake::new();
    let mut n = 0;
    radio.tweak = Some(Box::new(move |req, out| {
        if req.starts_with(b"EX") {
            n += 1;
            if n == 1 {
                out[0].truncate(8); // no terminator
            }
        }
    }));
    let rig = run_read(cfg, &[], &mut radio);
    assert_eq!(
        rig.done().details.get("ex"),
        Some(&json!({"01-01-01": null, "01-02-03": "+00"}))
    );
}

// ---- write: refusals before anything is sent -----------------------------------------------------------------------

fn write_cfg(target: Vec<u8>) -> Ftx1WriteConfig {
    Ftx1WriteConfig {
        target,
        live: true,
        backup_dir: BackupDir::Given,
        force: false,
        pmg: false,
        opt_ins: BTreeSet::new(),
        ex_target: BTreeMap::new(),
        cat_target: Vec::new(),
        backup_ve0: None,
        restart_wait: None,
        restart_limit: None,
        keys: keys_from_seed(11),
    }
}

fn target_of(radio: &Fake) -> Vec<u8> {
    let mut t = radio.image.clone();
    t[28886 + 5] ^= 0xFF; // MEM-CH, first block
    t[10432 + 10] ^= 0x55; // HOME
    t
}

fn write_rig(cfg: Ftx1WriteConfig, keys: &[&str]) -> Rig {
    let keys: Vec<&str> = keys.to_vec();
    Rig::new(Ftx1Write::new(gate(GatePath::Write, &keys), cfg).unwrap())
}

fn run_write(cfg: Ftx1WriteConfig, keys: &[&str], radio: &mut Fake) -> Rig {
    let mut rig = write_rig(cfg, keys);
    rig.start();
    pump(&mut rig, radio);
    rig
}

fn no_frame_sent(rig: &Rig) {
    assert!(
        rig.sent.is_empty(),
        "frames were sent: {:?}",
        rig.sent.len()
    );
}

#[test]
fn a_dry_run_plans_gates_and_sends_nothing() {
    let radio = Fake::new();
    let mut cfg = write_cfg(target_of(&radio));
    cfg.live = false;
    cfg.backup_dir = BackupDir::Missing;
    cfg.ex_target.insert("01-01-01".into(), "+05".into());
    let rig = run_write(cfg, &[], &mut Fake::new());
    no_frame_sent(&rig);
    assert!(rig.bauds.is_empty());
    let d = rig.done();
    assert_eq!(d.status, Status::DryRun);
    assert_eq!(d.details.get("planned_blocks"), Some(&json!(102)));
    assert_eq!(d.details.get("planned_ex"), Some(&json!(1)));
    assert_eq!(d.details.get("planned_cat"), Some(&json!(0)));
}

#[test]
fn the_plan_follows_the_regions_and_opt_ins() {
    let radio = Fake::new();
    let plan = |pmg: bool, keys: &[&str]| {
        let mut cfg = write_cfg(radio.image.clone());
        cfg.live = false;
        cfg.pmg = pmg;
        cfg.opt_ins = opts(keys);
        let rig = run_write(cfg, keys, &mut Fake::new());
        rig.done()
            .details
            .get("planned_blocks")
            .unwrap()
            .as_u64()
            .unwrap()
    };
    assert_eq!(plan(false, &[]), 102);
    assert_eq!(plan(true, &[]), 103); // PMG: 10877..11325 is one block
    assert_eq!(plan(false, &["rt_extra"]), 104); // band-stack tail and QMB head, one block each
    assert_eq!(plan(true, &["rt_extra"]), 105);
}

#[test]
fn refusals_come_before_the_first_frame() {
    let radio = Fake::new();
    let good = target_of(&radio);
    // a target of the wrong size
    let rig = run_write(write_cfg(vec![0; 100]), &[], &mut Fake::new());
    assert_eq!(rig.why(), "refused:target_size");
    no_frame_sent(&rig);
    // no backup directory
    let mut cfg = write_cfg(good.clone());
    cfg.backup_dir = BackupDir::Missing;
    let rig = run_write(cfg, &[], &mut Fake::new());
    assert_eq!(rig.why(), "refused:backup_dir_missing");
    no_frame_sent(&rig);
    assert!(rig.bauds.is_empty());
    // a link item without the opt-in
    let mut cfg = write_cfg(good.clone());
    cfg.ex_target.insert("03-01-05".into(), "1".into());
    let rig = run_write(cfg, &[], &mut Fake::new());
    assert_eq!(rig.why(), "refused:link_change");
    no_frame_sent(&rig);
    // an EX key the write set does not list
    let mut cfg = write_cfg(good.clone());
    cfg.ex_target.insert("09-09-09".into(), "1".into());
    let rig = run_write(cfg, &[], &mut Fake::new());
    assert_eq!(rig.why(), "refused:not_admitted");
    assert!(matches!(
        rig.failed().failure,
        Failure::Refused { gate: Some(_), .. }
    ));
    // a CAT set without the cat_settings opt-in, and one no form matches
    let mut cfg = write_cfg(good.clone());
    cfg.cat_target.push(b"KS030;".to_vec());
    assert_eq!(
        run_write(cfg, &[], &mut Fake::new()).why(),
        "refused:not_admitted"
    );
    let mut cfg = write_cfg(good.clone());
    cfg.opt_ins = opts(&["cat_settings"]);
    cfg.cat_target.push(b"KS999;".to_vec());
    let rig = run_write(cfg, &["cat_settings"], &mut Fake::new());
    assert_eq!(rig.why(), "refused:not_admitted");
    no_frame_sent(&rig);
}

#[test]
fn a_gate_that_lacks_an_entry_of_the_write_refuses_before_any_block() {
    let radio = Fake::new();
    for drop in ["W1", "W2"] {
        let g = narrowed(GatePath::Write, &[], &[drop]);
        let mut rig = Rig::new(Ftx1Write::new(g, write_cfg(target_of(&radio))).unwrap());
        rig.start();
        pump(&mut rig, &mut Fake::new());
        assert_eq!(rig.why(), "refused:not_admitted", "{drop}");
        no_frame_sent(&rig);
    }
    // an EX set the gate lacks
    let g = narrowed(GatePath::Write, &[], &["W3"]);
    let mut cfg = write_cfg(target_of(&radio));
    cfg.ex_target.insert("01-01-01".into(), "+05".into());
    let mut rig = Rig::new(Ftx1Write::new(g, cfg).unwrap());
    rig.start();
    assert_eq!(rig.why(), "refused:not_admitted");
    no_frame_sent(&rig);
}

#[test]
fn the_identity_is_checked_before_the_backup() {
    let radio = Fake::new();
    type Setup = Box<dyn Fn(&mut Fake)>;
    let cases: Vec<(Setup, &str)> = vec![
        (
            Box::new(|r| r.id = Some("0841".into())),
            "refused:wrong_radio",
        ),
        (Box::new(|r| r.ve[0] = None), "refused:no_ve0"),
        (
            Box::new(|r| r.model = "AH085X".into()),
            "refused:model_mismatch",
        ),
        (Box::new(|r| r.usage = 1), "refused:usage_mismatch"),
        (
            Box::new(|r| r.ve[0] = Some("0108".into())),
            "refused:firmware_too_old",
        ),
        (
            Box::new(|r| r.ve[0] = Some("01x3".into())),
            "refused:firmware_too_old",
        ),
        (
            Box::new(|r| r.ve[0] = Some("013".into())),
            "refused:firmware_too_old",
        ),
        (
            Box::new(|r| {
                r.tweak = Some(Box::new(|req, out| {
                    if req.starts_with(b"A2") {
                        out.clear();
                    }
                }))
            }),
            "refused:no_answer",
        ),
    ];
    for (i, (setup, why)) in cases.iter().enumerate() {
        let mut fake = Fake::new();
        setup(&mut fake);
        let rig = run_write(write_cfg(target_of(&radio)), &[], &mut fake);
        assert_eq!(rig.why(), *why, "case {i}");
        assert_eq!(
            rig.count(b"A0R") + rig.count(b"A0W") + rig.count(b"PS9"),
            0,
            "case {i}"
        );
        assert!(rig.backups.is_empty());
    }
    // the backup of an earlier session must come from the firmware that is there now
    let mut cfg = write_cfg(target_of(&radio));
    cfg.backup_ve0 = Some("0110".into());
    assert_eq!(
        run_write(cfg, &[], &mut Fake::new()).why(),
        "refused:firmware_mismatch"
    );
    let mut cfg = write_cfg(target_of(&radio));
    cfg.backup_ve0 = Some("0113".into());
    let rig = run_write(cfg, &[], &mut Fake::new());
    assert!(rig.end.is_some() && rig.backups.len() == 1);
}

// ---- write: the backup, the blocks, the restart, the read-back -------------------------------------------------------

#[test]
fn a_write_changes_only_the_blocks_that_differ() {
    let mut radio = Fake::new();
    let original = radio.image.clone();
    let target = target_of(&radio);
    let rig = run_write(write_cfg(target.clone()), &[], &mut radio);
    let d = rig.done();
    assert_eq!(d.status, Status::Completed, "{:?}", d.details);
    assert_eq!(rig.bauds, [38400]);
    assert_eq!(radio.image, target);
    // the backup is the radio as it was
    assert_eq!(rig.backups.len(), 1);
    assert_eq!(rig.backups[0].image, original);
    assert_eq!(rig.backups[0].identity.get("model"), Some(&json!("AH084M")));
    assert_eq!(rig.backups[0].ex.len(), 402);
    assert_eq!(rig.backups[0].ex["01-01-01"].as_deref(), Some("+00"));
    assert!(!rig.backups[0].ex.contains_key("09-09-09"));
    assert!(rig.backups[0].cat.is_empty());
    // two blocks written (MEM-CH head, HOME head), PS9 once and after the last acknowledgement
    assert_eq!(rig.count(b"A0W"), 2);
    assert_eq!(rig.count(b"PS9"), 1);
    assert_eq!(d.details.get("blocks_written"), Some(&json!(2)));
    assert_eq!(d.details.get("readback_differences"), Some(&json!(0)));
    assert_eq!(d.details.get("rejected"), Some(&json!([])));
    assert_eq!(d.details.get("setting_mismatches"), Some(&json!([])));
    // 126 backup blocks, then the 2 read back
    assert_eq!(rig.count(b"A0R"), 128);
    // the order: backup reads, writes, PS9, probe, read-back
    let first_write = rig.sent.iter().position(|f| f.starts_with(b"A0W")).unwrap();
    let power = rig.sent.iter().position(|f| f == b"PS9;").unwrap();
    assert!(first_write > 0 && power > first_write);
    assert!(
        rig.sent[..first_write]
            .iter()
            .filter(|f| f.starts_with(b"A0R"))
            .count()
            == 126
    );
    assert!(rig.entries[first_write] == "W1" && rig.entries[power] == "W2");
}

#[test]
fn nothing_is_written_before_the_backup_is_stored() {
    let mut radio = Fake::new();
    let target = target_of(&radio);
    let mut rig = write_rig(write_cfg(target), &[]);
    rig.hold_backup = true;
    rig.start();
    pump(&mut rig, &mut radio);
    assert_eq!(rig.backups.len(), 1);
    assert!(rig.end.is_none());
    assert_eq!(rig.count(b"A0W") + rig.count(b"PS9"), 0);
    // input and time change nothing while the backup is not stored
    rig.feed(b"VE0;");
    rig.tick(Duration::from_secs(100));
    assert_eq!(rig.count(b"A0W") + rig.count(b"PS9"), 0);
    assert!(rig.end.is_none());
    // storing it starts the writes; telling it twice is harmless
    let a = rig.m.backup_saved();
    rig.apply(a);
    assert!(rig.count(b"A0W") == 0 && rig.wait.is_some());
    assert!(rig
        .m
        .backup_saved()
        .iter()
        .all(|a| matches!(a, Action::Wait(_))));
    pump(&mut rig, &mut radio);
    assert_eq!(rig.done().status, Status::Completed);
    assert_eq!(rig.backups.len(), 1);
}

#[test]
fn a_disconnect_while_the_backup_waits_ends_the_write() {
    let mut radio = Fake::new();
    let mut rig = write_rig(write_cfg(target_of(&radio)), &[]);
    rig.hold_backup = true;
    rig.start();
    pump(&mut rig, &mut radio);
    rig.disconnect();
    assert_eq!(rig.why(), "aborted:disconnect");
    assert_eq!(rig.count(b"A0W"), 0);
}

#[test]
fn an_unchanged_target_writes_nothing_and_force_writes_everything() {
    let mut radio = Fake::new();
    let rig = run_write(write_cfg(radio.image.clone()), &[], &mut radio);
    assert_eq!(rig.done().status, Status::Completed);
    assert_eq!(rig.count(b"A0W") + rig.count(b"PS9"), 0);
    assert_eq!(rig.done().details.get("blocks_written"), Some(&json!(0)));
    assert_eq!(
        rig.done().details.get("readback_differences"),
        Some(&json!(0))
    );
    let mut cfg = write_cfg(radio.image.clone());
    cfg.force = true;
    let rig = run_write(cfg, &[], &mut radio);
    assert_eq!(rig.count(b"A0W"), 102);
    assert_eq!(rig.count(b"PS9"), 1);
    assert_eq!(rig.done().status, Status::Completed);
}

#[test]
fn the_opt_in_regions_are_written_only_with_their_opt_ins() {
    let mut radio = Fake::new();
    let mut target = radio.image.clone();
    target[8290] ^= 1; // band-stack tail
    target[11330] ^= 1; // QMB head
    target[10900] ^= 1; // PMG
    let rig = run_write(write_cfg(target.clone()), &[], &mut radio);
    assert_eq!(rig.count(b"A0W"), 0);
    let mut cfg = write_cfg(target.clone());
    cfg.opt_ins = opts(&["rt_extra"]);
    cfg.pmg = true;
    let rig = run_write(cfg, &["rt_extra"], &mut radio);
    assert_eq!(rig.count(b"A0W"), 3);
    assert_eq!(radio.image, target);
    assert_eq!(rig.done().status, Status::Completed);
}

#[test]
fn the_backup_read_retries_a_block_once() {
    let mut radio = Fake::new();
    let mut n = 0;
    radio.tweak = Some(Box::new(move |req, out| {
        if req.starts_with(b"A0R") {
            n += 1;
            if n == 4 {
                out.clear(); // the fourth request gets no answer; the retry does
            }
        }
    }));
    let target = target_of(&radio);
    let rig = run_write(write_cfg(target), &[], &mut radio);
    assert_eq!(rig.done().status, Status::Completed);
    assert_eq!(rig.backups[0].image.len(), 129_011);
    // the retry sends the same request again
    let a0r: Vec<&Vec<u8>> = rig.sent.iter().filter(|f| f.starts_with(b"A0R")).collect();
    assert_eq!(a0r[3], a0r[4]);
}

#[test]
fn a_backup_block_that_fails_twice_ends_the_write_before_any_write() {
    let mut radio = Fake::new();
    let mut n = 0;
    radio.tweak = Some(Box::new(move |req, out| {
        if req.starts_with(b"A0R") {
            n += 1;
            if n == 4 || n == 5 {
                out.clear();
            }
        }
    }));
    let target = target_of(&radio);
    let rig = run_write(write_cfg(target), &[], &mut radio);
    assert_eq!(rig.why(), "aborted:block_timeout");
    assert_eq!(rig.count(b"A0W"), 0);
    assert!(rig.backups.is_empty());
}

#[test]
fn a_missing_acknowledgement_stops_the_write_without_power() {
    let mut radio = Fake::new();
    radio.ack = false;
    let target = target_of(&radio);
    let rig = run_write(write_cfg(target.clone()), &[], &mut radio);
    assert_eq!(rig.why(), "aborted:no_ack");
    assert_eq!(rig.count(b"A0W"), 1);
    assert_eq!(rig.count(b"PS9"), 0);
    // an acknowledgement that is not one
    let mut radio = Fake::new();
    radio.tweak = Some(Box::new(|req, out| {
        if req.starts_with(b"A0W") {
            out[0][3] ^= 1;
        }
    }));
    let rig = run_write(write_cfg(target), &[], &mut radio);
    assert_eq!(rig.why(), "aborted:no_ack");
    assert_eq!(rig.count(b"PS9"), 0);
}

#[test]
fn the_restart_is_probed_until_the_radio_answers() {
    let mut radio = Fake::new();
    radio.restart_ignores = 3;
    let target = target_of(&radio);
    let rig = run_write(write_cfg(target), &[], &mut radio);
    assert_eq!(rig.done().status, Status::Completed);
    // three probes without an answer, the fourth is answered; PS9 was sent once
    assert_eq!(
        rig.sent.iter().filter(|f| f.as_slice() == b"VE0;").count(),
        1 + 4
    );
}

#[test]
fn a_stray_error_after_the_restart_costs_one_probe() {
    let mut radio = Fake::new();
    let mut probes = 0;
    radio.restart_ignores = 0;
    radio.tweak = Some(Box::new(move |req, out| {
        if req == b"VE0;" && out.len() == 1 && probes < 2 {
            probes += 1;
            if probes == 2 {
                out.insert(0, b"?;".to_vec()); // right after the restart: `?;` and then the answer
            }
        }
    }));
    let target = target_of(&radio);
    let rig = run_write(write_cfg(target), &[], &mut radio);
    assert_eq!(rig.done().status, Status::Completed);
}

#[test]
fn a_radio_that_never_comes_back_ends_the_write() {
    let mut radio = Fake::new();
    radio.restart_ignores = usize::MAX;
    let target = target_of(&radio);
    let mut cfg = write_cfg(target.clone());
    cfg.restart_limit = Some(Duration::from_secs(5));
    cfg.restart_wait = Some(Duration::from_secs(1));
    let rig = run_write(cfg, &[], &mut radio);
    assert_eq!(rig.why(), "aborted:restart_timeout");
    assert_eq!(rig.count(b"PS9"), 1);
    // each probe takes the drain (0.05 s) and the answer wait (1 s): 5 s allows five probes
    assert_eq!(
        rig.sent.iter().filter(|f| f.as_slice() == b"VE0;").count(),
        1 + 5
    );
    // with the sequence's own numbers the limit is a minute
    let mut radio = Fake::new();
    radio.restart_ignores = usize::MAX;
    let rig = run_write(write_cfg(target), &[], &mut radio);
    assert_eq!(rig.why(), "aborted:restart_timeout");
    assert_eq!(
        rig.sent.iter().filter(|f| f.as_slice() == b"VE0;").count(),
        1 + 58
    );
}

#[test]
fn the_readback_compares_what_was_written_but_for_the_radio_owned_byte() {
    // the radio flips the EMG used bit in the block it was told to write: ignored
    let mut radio = Fake::new();
    let mut target = radio.image.clone();
    target[8313] ^= 1;
    radio.flip = Some((8456, 4));
    let rig = run_write(write_cfg(target.clone()), &[], &mut radio);
    assert_eq!(rig.done().status, Status::Completed);
    assert_eq!(
        rig.done().details.get("readback_differences"),
        Some(&json!(0))
    );
    // another byte differs: counted, the write is `written_different`
    let mut radio = Fake::new();
    radio.flip = Some((8457, 1));
    let rig = run_write(write_cfg(target), &[], &mut radio);
    assert_eq!(rig.done().status, Status::WrittenDifferent);
    assert_eq!(
        rig.done().details.get("readback_differences"),
        Some(&json!(1))
    );
    // a radio that acknowledges and keeps nothing
    let mut radio = Fake::new();
    radio.store_writes = false;
    let target = target_of(&radio);
    let rig = run_write(write_cfg(target), &[], &mut radio);
    assert_eq!(rig.done().status, Status::WrittenDifferent);
    assert!(
        rig.done()
            .details
            .get("readback_differences")
            .unwrap()
            .as_u64()
            .unwrap()
            > 0
    );
}

#[test]
fn a_readback_that_fails_ends_the_write() {
    let mut radio = Fake::new();
    let mut seen_power = false;
    radio.tweak = Some(Box::new(move |req, out| {
        if req == b"PS9;" {
            seen_power = true;
        }
        if seen_power && req.starts_with(b"A0R") {
            out.clear();
        }
    }));
    let target = target_of(&radio);
    let rig = run_write(write_cfg(target), &[], &mut radio);
    assert_eq!(rig.why(), "aborted:readback_failed");
}

// ---- write: EX and CAT settings --------------------------------------------------------------------------------------

fn settings_cfg(radio: &Fake) -> Ftx1WriteConfig {
    let mut cfg = write_cfg(radio.image.clone());
    cfg.ex_target.insert("01-01-01".into(), "+05".into()); // differs
    cfg.ex_target.insert("04-02-05".into(), "0".into()); // same as the backup
    cfg.ex_target.insert("01-02-03".into(), "+01".into());
    cfg
}

#[test]
fn ex_items_are_set_in_key_order_and_read_back() {
    let mut radio = Fake::new();
    let rig = run_write(settings_cfg(&radio), &[], &mut radio);
    let d = rig.done();
    assert_eq!(d.status, Status::Completed, "{:?}", d.details);
    let sets: Vec<&Vec<u8>> = rig
        .sent
        .iter()
        .filter(|f| f.starts_with(b"EX") && f.len() > 9)
        .collect();
    assert_eq!(sets, [&b"EX010101+05;".to_vec(), &b"EX010203+01;".to_vec()]);
    assert_eq!(radio.ex["01-01-01"], "+05");
    // each set is followed by its read-back
    let i = rig.sent.iter().position(|f| f == b"EX010101+05;").unwrap();
    assert_eq!(rig.sent[i + 1], b"EX010101;");
    assert_eq!(rig.entries[i], "W3");
    assert_eq!(d.details.get("rejected"), Some(&json!([])));
}

#[test]
fn ex_sets_that_are_rejected_or_do_not_stick_are_reported() {
    let mut radio = Fake::new();
    radio.ex_reject.insert("01-01-01".into());
    radio.ex_ignore.insert("01-02-03".into());
    let rig = run_write(settings_cfg(&radio), &[], &mut radio);
    let d = rig.done();
    assert_eq!(d.status, Status::WrittenDifferent);
    assert_eq!(d.details.get("rejected"), Some(&json!(["01-01-01"])));
    assert_eq!(
        d.details.get("setting_mismatches"),
        Some(&json!(["01-02-03"]))
    );
    // the rejected item is not read back
    assert_eq!(
        rig.sent
            .iter()
            .filter(|f| f.as_slice() == b"EX010101;")
            .count(),
        1,
        "only the backup read"
    );
}

#[test]
fn link_items_are_set_with_their_opt_in_and_never_read_back() {
    let mut radio = Fake::new();
    let mut cfg = write_cfg(radio.image.clone());
    cfg.opt_ins = opts(&["link_change"]);
    cfg.ex_target.insert("03-01-05".into(), "1".into());
    cfg.ex_target.insert("01-01-01".into(), "+05".into());
    let rig = run_write(cfg, &["link_change"], &mut radio);
    assert_eq!(rig.done().status, Status::Completed);
    let sets: Vec<&Vec<u8>> = rig
        .sent
        .iter()
        .filter(|f| f.starts_with(b"EX") && f.len() > 9)
        .collect();
    assert_eq!(
        sets,
        [
            &b"EX010101+05;".to_vec(),
            &b"EX030105"
                .iter()
                .chain(b"1;")
                .copied()
                .collect::<Vec<u8>>()
        ],
        "link items last"
    );
    assert_eq!(
        rig.sent
            .iter()
            .filter(|f| f.as_slice() == b"EX030105;")
            .count(),
        1,
        "the backup read only"
    );
}

#[test]
fn trailing_space_and_nul_do_not_count_as_a_change() {
    let mut radio = Fake::new();
    radio.ex.insert("01-01-01".into(), "AB \0".into());
    let mut cfg = write_cfg(radio.image.clone());
    cfg.ex_target.insert("01-01-01".into(), "AB".into());
    let rig = run_write(cfg, &[], &mut radio);
    assert_eq!(rig.count(b"EX010101AB"), 0, "same value, nothing set");
}

#[test]
fn cat_settings_are_set_and_read_back_with_their_opt_in() {
    let mut radio = Fake::new();
    let mut cfg = write_cfg(radio.image.clone());
    cfg.opt_ins = opts(&["cat_settings"]);
    cfg.cat_target = vec![
        b"KS030;".to_vec(),
        b"SD04;".to_vec(),
        b"SS06A0000;".to_vec(),
        b"KM1HELLO;".to_vec(),
    ];
    let rig = run_write(cfg, &["cat_settings"], &mut radio);
    let d = rig.done();
    assert_eq!(d.status, Status::Completed, "{:?}", d.details);
    assert_eq!(rig.backups[0].cat.len(), 22);
    assert_eq!(rig.backups[0].cat["KS;"].as_deref(), Some("020"));
    // SD04 equals the backup: not sent
    assert_eq!(rig.count(b"SD04"), 0);
    assert_eq!(radio.cat["KS;"], "030");
    assert_eq!(radio.cat["SS06;"], "A0000");
    assert_eq!(radio.cat["KM1;"], "HELLO");
    let i = rig.sent.iter().position(|f| f == b"KS030;").unwrap();
    assert_eq!(rig.sent[i + 1], b"KS;");
    assert_eq!(rig.entries[i], "W4");
}

#[test]
fn cat_sets_that_are_rejected_or_differ_are_reported() {
    let mut radio = Fake::new();
    radio.cat_reject = true;
    let cfg_for = |radio: &Fake| {
        let mut cfg = write_cfg(radio.image.clone());
        cfg.opt_ins = opts(&["cat_settings"]);
        cfg.cat_target = vec![b"KS030;".to_vec()];
        cfg
    };
    let rig = run_write(cfg_for(&radio), &["cat_settings"], &mut radio);
    assert_eq!(rig.done().status, Status::Completed);
    assert_eq!(rig.done().details.get("rejected"), Some(&json!(["KS030;"])));
    // accepted but the read-back says something else
    let mut radio = Fake::new();
    radio.tweak = Some(Box::new(|req, out| {
        if req == b"KS;" && out.len() == 1 && out[0] == b"KS030;" {
            out[0] = b"KS031;".to_vec();
        }
    }));
    let rig = run_write(cfg_for(&radio), &["cat_settings"], &mut radio);
    assert_eq!(rig.done().status, Status::WrittenDifferent);
    assert_eq!(
        rig.done().details.get("setting_mismatches"),
        Some(&json!(["KS030;"]))
    );
}

// ---- FT-3185 -------------------------------------------------------------------------------------------------------

fn ft() -> Ft3185Frames {
    Ft3185Frames::load().unwrap()
}

fn ft_image() -> Vec<u8> {
    let f = ft();
    let mut image: Vec<u8> = (0..f.image_size).map(|i| (i % 253) as u8 | 1).collect();
    image[..6].copy_from_slice(f.model_code.as_bytes());
    image
}

fn ft_gate(path: GatePath, target: Option<&[u8]>) -> Gate {
    Gate::load("ft3185", path, &BTreeSet::new(), target).unwrap()
}

/// The frames of a radio-driven read of `image`: 32-byte units over the transferable ranges.
fn ft_read_frames(image: &[u8]) -> Vec<Vec<u8>> {
    let f = ft();
    let mut out = vec![f.start.clone()];
    out.push(f.radio_data(0, &image[..16]));
    let mut a = 48;
    while a < f.image_size {
        let n = 32.min(f.image_size - a);
        out.push(f.radio_data(a as u16, &image[a..a + n]));
        a += n;
    }
    out.push(f.end.clone());
    out
}

/// A clone radio: sends the next frame after each acknowledgement or answer.
struct Clone3185 {
    frames: std::collections::VecDeque<Vec<u8>>,
}

impl Radio for Clone3185 {
    fn respond(&mut self, _frame: &[u8]) -> Vec<Vec<u8>> {
        self.frames.pop_front().into_iter().collect()
    }
}

fn run_ft_read(frames: Vec<Vec<u8>>) -> Rig {
    let mut rig = Rig::new(Ft3185Read::new(ft_gate(GatePath::Read, None)).unwrap());
    rig.start();
    let mut radio = Clone3185 {
        frames: frames.into(),
    };
    if let Some(c) = radio.frames.pop_front() {
        rig.feed(&c);
    }
    pump(&mut rig, &mut radio);
    rig
}

#[test]
fn a_clone_read_acknowledges_every_frame_and_returns_the_image() {
    let image = ft_image();
    let rig = run_ft_read(ft_read_frames(&image));
    let d = rig.done();
    assert_eq!(d.status, Status::Completed);
    let got = d.image.as_ref().unwrap();
    assert_eq!(&got[..16], &image[..16]);
    assert_eq!(&got[16..48], &[0; 32][..], "the gap is never transferred");
    assert_eq!(&got[48..], &image[48..]);
    assert_eq!(d.details.get("data_frames"), Some(&json!(199)));
    assert_eq!(d.details.get("discarded"), Some(&json!(0)));
    // start, 199 data frames and the end are each acknowledged, and nothing else is sent
    assert_eq!(rig.sent.len(), 201);
    assert!(rig.sent.iter().all(|f| f == &ft().ack));
    assert!(rig.entries.iter().all(|e| e == "R1"));
}

#[test]
fn a_repeated_start_frame_before_the_first_data_frame_is_acknowledged_again() {
    // seen on the radio: it sometimes ignores the first acknowledgement and sends its start frame again
    let image = ft_image();
    let frames = ft_read_frames(&image);
    let repeated = [vec![frames[0].clone(), frames[0].clone()], frames.clone()].concat();
    let rig = run_ft_read(repeated);
    let d = rig.done();
    assert_eq!(d.status, Status::Completed);
    assert_eq!(&d.image.as_ref().unwrap()[48..], &image[48..]);
    assert_eq!(d.details.get("start_repeats"), Some(&json!(2)));
    // every start frame, each data frame and the end are acknowledged, with the read allowlist's ACK only
    assert_eq!(rig.sent.len(), 203);
    assert!(rig.sent.iter().all(|f| f == &ft().ack));
    // until the first data frame the wait is the start wait
    let mut rig = Rig::new(Ft3185Read::new(ft_gate(GatePath::Read, None)).unwrap());
    rig.start();
    rig.feed(&ft().start);
    assert_eq!(rig.wait, Some(Duration::from_secs(300)));
    // after the first data frame a start frame is unexpected
    let mut late = frames.clone();
    late.insert(3, ft().start);
    assert_eq!(run_ft_read(late).why(), "aborted:unexpected_frame");
}

#[test]
fn bytes_before_the_start_frame_are_discarded_and_counted() {
    let mut frames = ft_read_frames(&ft_image());
    let mut start = vec![0x00, 0x11, 0x22];
    start.extend(frames.remove(0));
    let rig = run_ft_read([vec![start], frames].concat());
    assert_eq!(rig.done().details.get("discarded"), Some(&json!(3)));
}

#[test]
fn a_clone_read_stops_without_acknowledging_a_bad_frame() {
    let image = ft_image();
    let f = ft();
    let frames = ft_read_frames(&image);
    let mutate = |at: usize, g: &dyn Fn(&mut Vec<u8>)| {
        let mut v = frames.clone();
        g(&mut v[at]);
        run_ft_read(v)
    };
    let acks = |rig: &Rig| rig.sent.len();
    // wrong start frame
    let rig = mutate(0, &|s| s[2] = 9);
    assert_eq!(rig.why(), "aborted:bad_frame");
    assert_eq!(acks(&rig), 0);
    // bad checksum
    let rig = mutate(4, &|d| {
        let n = d.len();
        d[n - 1] ^= 1;
    });
    assert_eq!(rig.why(), "aborted:bad_checksum");
    assert_eq!(acks(&rig), 4);
    // a length byte that cannot be a frame
    let rig = mutate(4, &|d| d.splice(1.., [3u8]).for_each(drop));
    assert_eq!(rig.why(), "aborted:bad_frame");
    // an address beyond the image
    let rig = mutate(4, &|d| *d = ft().radio_data(6350, &[1; 32]));
    assert_eq!(rig.why(), "aborted:bad_address");
    // a request where data is due: a read never answers one
    let rig = mutate(4, &|d| *d = ft().request(0, 16));
    assert_eq!(rig.why(), "aborted:unexpected_frame");
    assert_eq!(acks(&rig), 4);
    // a wrong end frame
    let last = frames.len() - 1;
    let rig = mutate(last, &|e| e[2] = 0);
    assert_eq!(rig.why(), "aborted:bad_frame");
    // an end before the image is complete
    let mut short = frames.clone();
    short.truncate(6);
    short.push(f.end.clone());
    let rig = run_ft_read(short);
    assert_eq!(rig.why(), "aborted:incomplete");
    assert_eq!(
        rig.sent.last().unwrap(),
        &f.ack,
        "the end frame was acknowledged before the check"
    );
}

#[test]
fn a_clone_read_times_out_and_notices_truncated_frames() {
    // no start frame at all
    let mut rig = Rig::new(Ft3185Read::new(ft_gate(GatePath::Read, None)).unwrap());
    rig.start();
    assert_eq!(rig.wait, Some(Duration::from_secs(300)));
    rig.timeout();
    assert_eq!(rig.why(), "aborted:timeout");
    // the line goes quiet between frames
    let frames = ft_read_frames(&ft_image());
    let rig = run_ft_read(frames[..3].to_vec());
    assert_eq!(rig.why(), "aborted:timeout");
    // the line goes quiet inside a frame: start, length byte, body, end
    let cut = |index: usize, keep: usize| {
        let mut v: Vec<Vec<u8>> = frames[..index].to_vec();
        v.push(frames[index][..keep].to_vec());
        run_ft_read(v)
    };
    assert_eq!(cut(0, 2).why(), "aborted:truncated");
    assert_eq!(cut(2, 1).why(), "aborted:truncated");
    assert_eq!(cut(2, 2).why(), "aborted:truncated");
    assert_eq!(cut(2, 10).why(), "aborted:truncated");
    assert_eq!(cut(frames.len() - 1, 2).why(), "aborted:truncated");
}

/// The radio side of a clone write: start, then a request per unit, then the end.
fn ft_requests(units: &[(usize, u8)]) -> Vec<Vec<u8>> {
    let f = ft();
    let mut v: Vec<Vec<u8>> = units.iter().map(|&(a, n)| f.request(a as u16, n)).collect();
    v.push(f.end.clone());
    v
}

fn ft_write_cfg(live: bool) -> Ft3185WriteConfig {
    Ft3185WriteConfig {
        target: ft_image(),
        live,
        backup: Some(ft_image()),
    }
}

fn run_ft_write(cfg: Ft3185WriteConfig, radio_frames: Vec<Vec<u8>>) -> Rig {
    let g = ft_gate(GatePath::Write, Some(&cfg.target));
    let mut rig = Rig::new(Ft3185Write::new(g, cfg).unwrap());
    rig.start();
    let mut radio = Clone3185 {
        frames: [vec![ft().start], radio_frames].concat().into(),
    };
    if let Some(c) = radio.frames.pop_front() {
        rig.feed(&c);
    }
    pump(&mut rig, &mut radio);
    rig
}

#[test]
fn a_clone_write_answers_each_request_with_the_target_bytes() {
    let cfg = ft_write_cfg(true);
    let target = cfg.target.clone();
    let rig = run_ft_write(cfg, ft_requests(&[(0, 16), (48, 32), (80, 20), (6340, 16)]));
    let d = rig.done();
    assert_eq!(d.status, Status::Completed);
    assert_eq!(d.details.get("requests"), Some(&json!(4)));
    assert!(d.details.get("discarded").is_none());
    let f = ft();
    assert_eq!(rig.sent[0], f.ack);
    assert_eq!(rig.sent[1], f.host_data(0, &target[..16]));
    assert_eq!(rig.sent[2], f.host_data(48, &target[48..80]));
    assert_eq!(rig.sent[3], f.host_data(80, &target[80..100]));
    assert_eq!(rig.sent[4], f.host_data(6340, &target[6340..6356]));
    assert_eq!(rig.sent[5], f.ack);
    assert_eq!(&rig.entries[1..5], ["W2"; 4]);
    // the write path admits the acknowledgement by the first entry that fits: the read list's
    assert_eq!(rig.entries[0], "R1");
}

#[test]
fn a_repeated_start_frame_before_the_first_request_is_acknowledged_again() {
    let f = ft();
    let cfg = ft_write_cfg(true);
    let target = cfg.target.clone();
    let reqs = ft_requests(&[(0, 16), (48, 32)]);
    let radio = [vec![f.start.clone(), f.start.clone()], reqs.clone()].concat();
    let rig = run_ft_write(cfg, radio);
    let d = rig.done();
    assert_eq!(d.status, Status::Completed);
    assert_eq!(d.details.get("requests"), Some(&json!(2)));
    assert_eq!(d.details.get("start_repeats"), Some(&json!(2)));
    // three acknowledgements of start frames, two data answers, the end acknowledgement
    assert_eq!(rig.sent.len(), 6);
    assert_eq!(rig.sent[3], f.host_data(0, &target[..16]));
    // until the first request the wait is the start wait
    let cfg = ft_write_cfg(true);
    let g = ft_gate(GatePath::Write, Some(&cfg.target));
    let mut rig = Rig::new(Ft3185Write::new(g, cfg).unwrap());
    rig.start();
    rig.feed(&f.start);
    assert_eq!(rig.wait, Some(Duration::from_secs(300)));
    // after the first request a start frame is unexpected
    let mut late = reqs;
    late.insert(1, f.start.clone());
    assert_eq!(
        run_ft_write(ft_write_cfg(true), late).why(),
        "aborted:unexpected_frame"
    );
    // no start repeat: the key is absent
    let rig = run_ft_write(ft_write_cfg(true), ft_requests(&[(0, 16)]));
    assert!(rig.done().details.get("start_repeats").is_none());
}

#[test]
fn a_clone_write_answers_nothing_it_should_not() {
    let f = ft();
    let case = |reqs: Vec<Vec<u8>>| run_ft_write(ft_write_cfg(true), reqs);
    let end = f.end.clone();
    // a request touching the gap
    let rig = case(vec![f.request(16, 16), end.clone()]);
    assert_eq!(rig.why(), "aborted:request_in_gap");
    assert_eq!(rig.sent.len(), 1, "only the start was acknowledged");
    let rig = case(vec![f.request(40, 16), end.clone()]);
    assert_eq!(rig.why(), "aborted:request_in_gap");
    // data where a request is due
    let rig = case(vec![f.radio_data(0, &[1; 16])]);
    assert_eq!(rig.why(), "aborted:radio_in_transmit_mode");
    assert_eq!(rig.sent.len(), 1);
    // an opcode that is neither
    let rig = case(vec![vec![0x99]]);
    assert_eq!(rig.why(), "aborted:unexpected_frame");
    // a request with a bad checksum or length byte
    let mut bad = f.request(48, 16);
    bad[5] ^= 1;
    assert_eq!(case(vec![bad]).why(), "aborted:bad_request");
    let mut bad = f.request(48, 16);
    bad[1] = 5;
    assert_eq!(case(vec![bad]).why(), "aborted:bad_request");
    // a request for no bytes, too many bytes, or bytes beyond the image
    assert_eq!(case(vec![f.request(48, 0)]).why(), "aborted:bad_address");
    assert_eq!(case(vec![f.request(48, 65)]).why(), "aborted:bad_address");
    assert_eq!(case(vec![f.request(6350, 20)]).why(), "aborted:bad_address");
    // a wrong end frame, a start that is not one
    let mut bad_end = f.end.clone();
    bad_end[2] = 0;
    assert_eq!(case(vec![bad_end]).why(), "aborted:bad_frame");
    let mut rig = Rig::new(
        Ft3185Write::new(
            ft_gate(GatePath::Write, Some(&ft_image())),
            ft_write_cfg(true),
        )
        .unwrap(),
    );
    rig.start();
    rig.feed(&[0x53, 3, 0, 0x99]);
    assert_eq!(rig.why(), "aborted:bad_frame");
    // garbage before the start frame is counted and discarded
    let mut rig = Rig::new(
        Ft3185Write::new(
            ft_gate(GatePath::Write, Some(&ft_image())),
            ft_write_cfg(true),
        )
        .unwrap(),
    );
    rig.start();
    rig.feed(&[1, 2]);
    rig.feed(&f.start);
    rig.feed(&f.end);
    assert_eq!(rig.done().status, Status::Completed);
    // silence
    let mut rig = Rig::new(
        Ft3185Write::new(
            ft_gate(GatePath::Write, Some(&ft_image())),
            ft_write_cfg(true),
        )
        .unwrap(),
    );
    rig.start();
    rig.timeout();
    assert_eq!(rig.why(), "aborted:timeout");
    let rig = case(vec![]);
    assert_eq!(rig.why(), "aborted:timeout");
    // truncated: a request, an end, a start
    let req = f.request(48, 16);
    let mut rig = Rig::new(
        Ft3185Write::new(
            ft_gate(GatePath::Write, Some(&ft_image())),
            ft_write_cfg(true),
        )
        .unwrap(),
    );
    rig.start();
    rig.feed(&f.start);
    rig.feed(&req[..3]);
    rig.timeout();
    assert_eq!(rig.why(), "aborted:truncated");
    let mut rig = Rig::new(
        Ft3185Write::new(
            ft_gate(GatePath::Write, Some(&ft_image())),
            ft_write_cfg(true),
        )
        .unwrap(),
    );
    rig.start();
    rig.feed(&f.start[..2]);
    rig.timeout();
    assert_eq!(rig.why(), "aborted:truncated");
    let mut rig = Rig::new(
        Ft3185Write::new(
            ft_gate(GatePath::Write, Some(&ft_image())),
            ft_write_cfg(true),
        )
        .unwrap(),
    );
    rig.start();
    rig.feed(&f.start);
    rig.feed(&end[..2]);
    rig.timeout();
    assert_eq!(rig.why(), "aborted:truncated");
    // the radio goes away
    let mut rig = Rig::new(
        Ft3185Write::new(
            ft_gate(GatePath::Write, Some(&ft_image())),
            ft_write_cfg(true),
        )
        .unwrap(),
    );
    rig.start();
    rig.disconnect();
    assert_eq!(rig.why(), "aborted:disconnect");
}

#[test]
fn a_clone_write_is_refused_for_the_wrong_target_or_backup() {
    let f = ft();
    let refuse = |cfg: Ft3185WriteConfig| {
        let g = ft_gate(GatePath::Write, Some(&cfg.target));
        let mut rig = Rig::new(Ft3185Write::new(g, cfg).unwrap());
        rig.start();
        assert!(rig.sent.is_empty());
        rig.why()
    };
    let mut cfg = ft_write_cfg(true);
    cfg.target.truncate(100);
    assert_eq!(refuse(cfg), "refused:target_size");
    let mut cfg = ft_write_cfg(true);
    cfg.target[0] = b'X';
    assert_eq!(refuse(cfg), "refused:wrong_model");
    let mut cfg = ft_write_cfg(true);
    cfg.backup = None;
    assert_eq!(refuse(cfg), "refused:no_backup");
    let mut cfg = ft_write_cfg(true);
    cfg.backup.as_mut().unwrap()[1] = b'Z';
    assert_eq!(refuse(cfg), "refused:backup_model");
    let mut cfg = ft_write_cfg(true);
    cfg.backup.as_mut().unwrap().push(0);
    assert_eq!(refuse(cfg), "refused:backup_model");
    let _ = f;
}

#[test]
fn a_clone_dry_run_gates_every_frame_and_sends_nothing() {
    let mut rig = Rig::new(
        Ft3185Write::new(
            ft_gate(GatePath::Write, Some(&ft_image())),
            ft_write_cfg(false),
        )
        .unwrap(),
    );
    rig.start();
    assert!(rig.sent.is_empty());
    let d = rig.done();
    assert_eq!(d.status, Status::DryRun);
    // 16 bytes, then 6308 bytes in units of 64
    assert_eq!(d.details.get("planned_frames"), Some(&json!(1 + 99)));
    // a gate built for another target refuses the plan
    let mut other = ft_image();
    other[100] ^= 1;
    let mut rig = Rig::new(
        Ft3185Write::new(ft_gate(GatePath::Write, Some(&other)), ft_write_cfg(false)).unwrap(),
    );
    rig.start();
    assert_eq!(rig.why(), "refused:not_admitted");
    assert!(rig.sent.is_empty());
}

#[test]
fn a_clone_write_whose_frame_the_gate_refuses_sends_nothing_more() {
    // the gate was built for a different target: the first host data frame is refused, the session ends
    let mut other = ft_image();
    other[0x30] ^= 1;
    let mut rig = Rig::new(
        Ft3185Write::new(ft_gate(GatePath::Write, Some(&other)), ft_write_cfg(true)).unwrap(),
    );
    rig.start();
    let mut radio = Clone3185 {
        frames: ft_requests(&[(48, 16)]).into(),
    };
    rig.feed(&ft().start);
    pump(&mut rig, &mut radio);
    assert_eq!(rig.why(), "refused:not_admitted");
    assert_eq!(
        rig.sent.len(),
        1,
        "the acknowledgement of the start frame only"
    );
}

#[test]
fn a_clone_machine_treats_checksum_and_framing_helpers_alike() {
    let f = ft();
    let frame = f.radio_data(5, &[1, 2, 3]);
    assert_eq!(*frame.last().unwrap(), checksum(&frame[..frame.len() - 1]));
}

// ---- progress ---------------------------------------------------------------------------------------------------------

/// The progress reports of one phase, checked to be monotonic; returns (first, last).
fn phase_progress(rig: &Rig, phase: &str) -> (Progress, Progress) {
    let list: Vec<Progress> = rig
        .progress
        .iter()
        .filter(|p| p.phase == phase)
        .copied()
        .collect();
    assert!(!list.is_empty(), "no progress in the phase {phase}");
    for w in list.windows(2) {
        assert!(w[0].done <= w[1].done, "{phase}: {w:?}");
        assert_eq!(w[0].total, w[1].total, "{phase}: the total changes");
        assert_eq!(w[0].unit, w[1].unit);
    }
    assert!(list.iter().all(|p| p.done <= p.total), "{phase}");
    (list[0], *list.last().unwrap())
}

fn assert_reaches_total(rig: &Rig, phase: &str, unit: &str) -> Progress {
    let (_, last) = phase_progress(rig, phase);
    assert_eq!(last.done, last.total, "{phase} ends at its total");
    assert_eq!(last.unit, unit);
    last
}

#[test]
fn a_read_reports_identify_blocks_and_settings() {
    let cfg = Ftx1ReadConfig {
        ex_keys: vec!["01-01-01".into(), "01-03-37".into()],
        cat: true,
        p105: true,
        ..read_cfg(ReadPlan::Rt)
    };
    let rig = run_read(cfg, &["cat_settings", "p105"], &mut Fake::new());
    assert_eq!(rig.done().status, Status::Completed);
    let id = assert_reaches_total(&rig, "identify", "steps");
    assert_eq!(id.total, 1);
    assert_eq!(assert_reaches_total(&rig, "read", "blocks").total, 126);
    // EX, CAT and P1 05 reads are three runs of the one phase: each ends at its own total
    let totals: Vec<usize> = rig
        .progress
        .iter()
        .filter(|p| p.phase == "settings" && p.done == p.total)
        .map(|p| p.total)
        .collect();
    assert_eq!(totals, [2, 22, 10]);
    // identify first, then the blocks, then the settings
    let order: Vec<&str> = rig.progress.iter().map(|p| p.phase).collect();
    let first = |ph| order.iter().position(|&x| x == ph).unwrap();
    assert!(first("identify") < first("read") && first("read") < first("settings"));
}

#[test]
fn a_read_without_a_plan_has_no_block_progress() {
    let rig = run_read(read_cfg(ReadPlan::None), &[], &mut Fake::new());
    assert!(rig.progress.iter().all(|p| p.phase != "read"));
}

#[test]
fn a_write_reports_backup_write_readback_and_settings() {
    let mut radio = Fake::new();
    let mut cfg = settings_cfg(&radio);
    cfg.target[8313] ^= 1;
    let rig = run_write(cfg, &[], &mut radio);
    assert_eq!(rig.done().status, Status::Completed);
    assert_reaches_total(&rig, "identify", "steps");
    assert_eq!(assert_reaches_total(&rig, "backup", "blocks").total, 126);
    assert_reaches_total(&rig, "backup_settings", "reads");
    let written = rig
        .done()
        .details
        .get("blocks_written")
        .unwrap()
        .as_u64()
        .unwrap() as usize;
    assert!(written > 0);
    assert_eq!(assert_reaches_total(&rig, "write", "blocks").total, written);
    assert_eq!(
        assert_reaches_total(&rig, "readback", "blocks").total,
        written
    );
    let (first, last) = phase_progress(&rig, "write_settings");
    assert_eq!((first.done, last.done, last.total), (0, 3, 3));
    // the order of the phases
    let order: Vec<&str> = rig.progress.iter().map(|p| p.phase).collect();
    let pos = |ph| order.iter().position(|&x| x == ph).unwrap();
    assert!(pos("identify") < pos("backup") && pos("backup") < pos("write"));
    assert!(pos("write") < pos("readback") && pos("readback") < pos("write_settings"));
}

#[test]
fn an_unchanged_write_with_cat_settings_reports_the_cat_backup() {
    let mut radio = Fake::new();
    let mut cfg = write_cfg(radio.image.clone());
    cfg.opt_ins = opts(&["cat_settings"]);
    let rig = run_write(cfg, &["cat_settings"], &mut radio);
    assert_eq!(rig.done().status, Status::Completed);
    assert!(rig.progress.iter().all(|p| p.phase != "write"));
    let totals: Vec<usize> = rig
        .progress
        .iter()
        .filter(|p| p.phase == "backup_settings" && p.done == p.total)
        .map(|p| p.total)
        .collect();
    assert_eq!(totals.len(), 2);
    assert_eq!(totals[1], 22);
}

#[test]
fn a_dry_run_reports_nothing_that_did_not_happen() {
    let mut cfg = write_cfg(target_of(&Fake::new()));
    cfg.live = false;
    let rig = run_write(cfg, &[], &mut Fake::new());
    assert_eq!(rig.done().status, Status::DryRun);
    assert!(rig.progress.is_empty());
}

#[test]
fn the_clone_machines_report_bytes() {
    let image = ft_image();
    let rig = run_ft_read(ft_read_frames(&image));
    assert_eq!(rig.done().status, Status::Completed);
    let last = assert_reaches_total(&rig, "clone", "bytes");
    assert!(last.total < 6356, "the image without its gap");
    assert_eq!(rig.progress.len(), 199, "one report per data frame");
    let rig = run_ft_write(
        ft_write_cfg(true),
        ft_requests(&[(0, 16), (48, 32), (80, 20), (6340, 16)]),
    );
    let (first, last) = phase_progress(&rig, "clone");
    assert_eq!((first.done, last.done, last.unit), (16, 84, "bytes"));
    assert_eq!(rig.progress.len(), 4);
}

#[test]
fn the_plan_can_be_asked_for_before_anything_is_sent() {
    // FTX-1: every block of the plan lies inside the memory usage
    let w = Ftx1Write::new(gate(GatePath::Write, &[]), write_cfg(vec![0; 129_011])).unwrap();
    let blocks = w.planned_blocks();
    assert!(!blocks.is_empty());
    assert!(blocks
        .iter()
        .all(|&(a, n)| n > 0 && a as usize + usize::from(n) <= 129_011));
    // FT-3185: the transferable ranges are ordered, non-empty and inside the image
    let image = ft_image();
    let w = Ft3185Write::new(ft_gate(GatePath::Write, Some(&image)), ft_write_cfg(false)).unwrap();
    let ranges = w.planned_ranges();
    assert!(!ranges.is_empty());
    assert!(ranges.iter().all(|&(a, b)| a < b && b <= image.len()));
    assert!(ranges.windows(2).all(|w| w[0].1 <= w[1].0));
}
