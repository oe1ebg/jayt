//! The protocol machines as the language bindings see them (ADR 0015): the core's sans-IO machines behind one object
//! type, their actions as plain records. The read constructors load a read-path gate from the embedded spec, the write
//! constructors ([`Machine::ftx1_write`], [`Machine::ft3185_write`]) a write-path gate with the opt-ins the caller names
//! (a key the write path does not know, or one that stays closed on it, is refused). Nothing in this file can make a
//! `Send` record: they all come out of a core machine, which has run the frame through its gate. A write machine is a
//! dry run unless the caller says `live`.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Duration;

use crate::link::{Link, Radio};
use crate::protocol::gate::{read_opt_ins, write_opt_ins, Gate, Path, NEVER_ON_WRITE};
use crate::protocol::session::{
    keys_from_seed, Action, BackupDir, BaudMode, Failure, Ft3185Read, Ft3185Write,
    Ft3185WriteConfig, Ftx1Identify, Ftx1Read, Ftx1ReadConfig, Ftx1Write, Ftx1WriteConfig,
    KeySource, Machine as CoreMachine, ReadPlan,
};
use serde_json::{json, Value};

use super::{ApiError, ApiResult};

/// What a machine asks its caller to do, as plain data (ADR 0015).
#[derive(Debug, Clone, PartialEq)]
pub enum Record {
    /// Write these bytes; `entry` is the dictionary entry that admitted the frame.
    Send { frame: Vec<u8>, entry: String },
    /// From now on wait up to `seconds` for input; if nothing completes the wait, call `tick` with that time.
    Wait { seconds: f64 },
    /// Change the serial rate before anything else is sent.
    SetBaud { baud: u32 },
    /// Store this backup, then call `backup_saved` (only the FTX-1 write machine asks for one).
    SaveBackup {
        image: Vec<u8>,
        ex: Value,
        cat: Value,
        identity: Value,
    },
    Progress {
        phase: String,
        unit: String,
        done: usize,
        total: usize,
    },
    /// The sequence ran to its end.
    Done {
        status: String,
        image: Option<Vec<u8>>,
        details: Value,
    },
    /// The sequence stopped: `status` is `aborted` or `refused`, `gate` says why the gate refused a frame.
    Failed {
        status: String,
        reason: String,
        gate: Option<String>,
        message: String,
        details: Value,
    },
}

/// The serial rate a sequence starts with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BaudArg {
    /// The default rate of the link description.
    #[default]
    Default,
    /// The baud search of the sequence.
    Auto,
    /// One of the rates the radio offers.
    Fixed(u32),
}

/// The options of the FTX-1 read.
#[derive(Debug, Clone, Default)]
pub struct ReadOptions {
    pub baud: BaudArg,
    /// `rt` (default), `adms` or `none`.
    pub plan: Option<String>,
    pub ex_keys: Vec<String>,
    pub opt_ins: Vec<String>,
    /// Do the CAT settings reads; default: whether the opt-in `cat_settings` is open. A caller may ask for a read its
    /// opt-ins do not open: the gate then ends the sequence `refused`.
    pub cat: Option<bool>,
    /// Do the P1 05 reads; default: whether the opt-in `p105` is open.
    pub p105: Option<bool>,
}

/// The options of the FTX-1 write (`Ftx1Write`). A write is a dry run unless `live` is set.
#[derive(Debug, Clone, Default)]
pub struct Ftx1WriteOptions {
    /// The image to write (`memory_usage` bytes; the machine refuses another size).
    pub target: Vec<u8>,
    /// Without it the write plans and gates every frame and sends nothing.
    pub live: bool,
    /// The caller has a directory for the backup the machine hands over (`save_backup`); a live write is refused
    /// without one.
    pub backup_dir_given: bool,
    /// Write every planned block, also those the backup says the radio already holds.
    pub all_blocks: bool,
    /// Include the PMG region.
    pub pmg: bool,
    /// Opt-ins of the write path by key.
    pub opt_ins: Vec<String>,
    /// EX items to set (`PP-QQ-RR` -> value).
    pub ex_target: BTreeMap<String, String>,
    /// CAT settings set frames (`KS030;`), with the opt-in `cat_settings`.
    pub cat_target: Vec<String>,
    /// The `VE0` version of a backup made in an earlier session.
    pub backup_ve0: Option<String>,
    /// Seconds to wait after `PS9;` before the restart probe, and the longest the probe may last.
    pub restart_wait: Option<f64>,
    pub restart_limit: Option<f64>,
    /// The keys (1..=255) of the first block frames, in order; later frames take theirs from `key_seed`.
    pub keys: Vec<i64>,
    /// The seed of the key generator (default 1).
    pub key_seed: Option<u64>,
}

/// The options of the FT-3185 write (`Ft3185Write`). A write is a dry run unless `live` is set.
#[derive(Debug, Clone, Default)]
pub struct Ft3185WriteOptions {
    /// The clone image to write (`image_size` bytes with the model code of the radio).
    pub target: Vec<u8>,
    /// Without it the write plans and gates the host data frames and sends nothing.
    pub live: bool,
    /// The backup image read from the same radio immediately before; a write without one is refused.
    pub backup: Option<Vec<u8>>,
}

/// A protocol machine of the read or the write path.
pub struct Machine {
    inner: Box<dyn CoreMachine>,
    radio: &'static str,
    open_baud: u32,
}

fn seconds(d: Duration) -> f64 {
    d.as_secs_f64()
}

fn record(action: Action) -> Record {
    match action {
        Action::Send(s) => Record::Send {
            entry: s.entry().to_owned(),
            frame: s.into_frame(),
        },
        Action::Wait(d) => Record::Wait {
            seconds: seconds(d),
        },
        Action::SetBaud(baud) => Record::SetBaud { baud },
        Action::SaveBackup(b) => Record::SaveBackup {
            image: b.image,
            ex: json!(b.ex),
            cat: json!(b.cat),
            identity: b.identity.to_value(),
        },
        Action::Progress(p) => Record::Progress {
            phase: p.phase.to_owned(),
            unit: p.unit.to_owned(),
            done: p.done,
            total: p.total,
        },
        Action::Done(d) => Record::Done {
            status: d.status.as_str().to_owned(),
            image: d.image,
            details: d.details.to_value(),
        },
        Action::Failed(f) => Record::Failed {
            status: f.failure.status().to_owned(),
            reason: f.failure.reason().to_owned(),
            gate: match &f.failure {
                Failure::Refused { gate: Some(g), .. } => Some(g.to_string()),
                _ => None,
            },
            message: f.failure.to_string(),
            details: f.details.to_value(),
        },
    }
}

fn records(actions: Vec<Action>) -> Vec<Record> {
    actions.into_iter().map(record).collect()
}

/// The rate to open the port at, after the rate was checked against the rates the radio offers.
fn open_baud(radio: Radio, baud: BaudArg) -> ApiResult<u32> {
    let link = Link::for_radio(radio)?;
    match baud {
        BaudArg::Default | BaudArg::Auto => Ok(link.default_baud),
        BaudArg::Fixed(n) => Ok(link.check_baud(n)?),
    }
}

fn mode(baud: BaudArg) -> BaudMode {
    match baud {
        BaudArg::Default => BaudMode::Default,
        BaudArg::Auto => BaudMode::Auto,
        BaudArg::Fixed(n) => BaudMode::Fixed(n),
    }
}

fn read_gate(radio: &str, opt_ins: &BTreeSet<String>) -> ApiResult<Gate> {
    Ok(Gate::load(radio, Path::Read, opt_ins, None)?)
}

/// The opt-ins of a write: each one must be a key of the write path (the keys the `write_set` of the dictionary names,
/// less the ones that stay closed on it).
fn write_opts(radio: &str, keys: &[String]) -> ApiResult<BTreeSet<String>> {
    let allowed = write_opt_ins(radio)?;
    if let Some(k) = keys.iter().find(|k| !allowed.contains(*k)) {
        let why = if NEVER_ON_WRITE.contains(&k.as_str()) {
            "stays closed on"
        } else {
            "does not belong to"
        };
        return Err(ApiError::request(format!(
            "opt-in {k:?} {why} the write path ({})",
            allowed.iter().cloned().collect::<Vec<_>>().join(", ")
        )));
    }
    Ok(keys.iter().cloned().collect())
}

fn duration(name: &str, v: Option<f64>) -> ApiResult<Option<Duration>> {
    v.map(|s| {
        Duration::try_from_secs_f64(s).map_err(|_| {
            ApiError::request(format!("{name} needs a number of seconds >= 0, not {s}"))
        })
    })
    .transpose()
}

/// The keys of the block frames: the listed ones first, then the seeded generator.
fn key_source(keys: &[i64], seed: Option<u64>) -> ApiResult<KeySource> {
    let mut listed = VecDeque::new();
    for &k in keys {
        match u8::try_from(k) {
            Ok(b) if b != 0 => listed.push_back(b),
            _ => {
                return Err(ApiError::request(format!(
                    "a block key is a number from 1 to 255, not {k}"
                )))
            }
        }
    }
    let mut generated = keys_from_seed(seed.unwrap_or(1));
    Ok(Box::new(move || {
        listed.pop_front().unwrap_or_else(&mut *generated)
    }))
}

fn write_gate(radio: &str, opt_ins: &BTreeSet<String>, target: Option<&[u8]>) -> ApiResult<Gate> {
    Ok(Gate::load(radio, Path::Write, opt_ins, target)?)
}

impl Machine {
    /// FTX-1 identity: the optional baud search, `ID;`, `VE0;`..`VE5;`, A2 and A1.
    pub fn ftx1_identify(baud: BaudArg) -> ApiResult<Machine> {
        let open = open_baud(Radio::Ftx1, baud)?;
        let gate = read_gate("ftx1", &BTreeSet::new())?;
        Ok(Machine {
            inner: Box::new(Ftx1Identify::new(gate, mode(baud))?),
            radio: "ftx1",
            open_baud: open,
        })
    }

    /// FTX-1 read: identity, the image blocks of the plan, EX reads and the optional reads the opt-ins open.
    pub fn ftx1_read(options: &ReadOptions) -> ApiResult<Machine> {
        // (the opt-ins of the read path are the ones the read_allowlist of the dictionary names)
        let read = read_opt_ins("ftx1")?;
        if let Some(k) = options.opt_ins.iter().find(|k| !read.contains(*k)) {
            return Err(ApiError::request(format!(
                "opt-in {k:?} does not belong to the read path ({})",
                read.iter().cloned().collect::<Vec<_>>().join(", ")
            )));
        }
        let plan = match options.plan.as_deref().unwrap_or("rt") {
            "rt" => ReadPlan::Rt,
            "adms" => ReadPlan::Adms,
            "none" => ReadPlan::None,
            other => {
                return Err(ApiError::request(format!(
                    "unknown read plan {other:?} (rt, adms, none)"
                )))
            }
        };
        let open = open_baud(Radio::Ftx1, options.baud)?;
        let opt_ins: BTreeSet<String> = options.opt_ins.iter().cloned().collect();
        let gate = read_gate("ftx1", &opt_ins)?;
        let cfg = Ftx1ReadConfig {
            baud: mode(options.baud),
            plan,
            ex_keys: options.ex_keys.clone(),
            cat: options
                .cat
                .unwrap_or_else(|| opt_ins.contains("cat_settings")),
            p105: options.p105.unwrap_or_else(|| opt_ins.contains("p105")),
        };
        Ok(Machine {
            inner: Box::new(Ftx1Read::new(gate, cfg)?),
            radio: "ftx1",
            open_baud: open,
        })
    }

    /// FT-3185 clone receive.
    pub fn ft3185_read() -> ApiResult<Machine> {
        let open = open_baud(Radio::Ft3185, BaudArg::Default)?;
        let gate = read_gate("ft3185", &BTreeSet::new())?;
        Ok(Machine {
            inner: Box::new(Ft3185Read::new(gate)?),
            radio: "ft3185",
            open_baud: open,
        })
    }

    /// FTX-1 write: a dry run unless `live`; a live write identifies the radio, hands over a full backup
    /// (`save_backup`), writes the blocks that differ, restarts the radio, reads back and compares, then sets the EX and
    /// CAT items. The gate is the write-path gate of the spec with the opt-ins named.
    pub fn ftx1_write(options: &Ftx1WriteOptions) -> ApiResult<Machine> {
        let opt_ins = write_opts("ftx1", &options.opt_ins)?;
        let open = open_baud(Radio::Ftx1, BaudArg::Default)?;
        let cat_target = options
            .cat_target
            .iter()
            .map(|f| {
                if f.is_ascii() {
                    Ok(f.as_bytes().to_vec())
                } else {
                    Err(ApiError::request(format!(
                        "cat_target {f:?}: a CAT frame is ASCII"
                    )))
                }
            })
            .collect::<ApiResult<Vec<_>>>()?;
        let cfg = Ftx1WriteConfig {
            target: options.target.clone(),
            live: options.live,
            backup_dir: if options.backup_dir_given {
                BackupDir::Given
            } else {
                BackupDir::Missing
            },
            force: options.all_blocks,
            pmg: options.pmg,
            opt_ins: opt_ins.clone(),
            ex_target: options.ex_target.clone(),
            cat_target,
            backup_ve0: options.backup_ve0.clone(),
            restart_wait: duration("restart_wait", options.restart_wait)?,
            restart_limit: duration("restart_limit", options.restart_limit)?,
            keys: key_source(&options.keys, options.key_seed)?,
        };
        let gate = write_gate("ftx1", &opt_ins, None)?;
        Ok(Machine {
            inner: Box::new(Ftx1Write::new(gate, cfg)?),
            radio: "ftx1",
            open_baud: open,
        })
    }

    /// FT-3185 clone write: a dry run unless `live`; refuses a target or backup of the wrong size or model, then
    /// answers the radio's requests with slices of the target.
    pub fn ft3185_write(options: &Ft3185WriteOptions) -> ApiResult<Machine> {
        let open = open_baud(Radio::Ft3185, BaudArg::Default)?;
        let gate = write_gate("ft3185", &BTreeSet::new(), Some(&options.target))?;
        let cfg = Ft3185WriteConfig {
            target: options.target.clone(),
            live: options.live,
            backup: options.backup.clone(),
        };
        Ok(Machine {
            inner: Box::new(Ft3185Write::new(gate, cfg)?),
            radio: "ft3185",
            open_baud: open,
        })
    }

    /// `ftx1` or `ft3185`.
    pub fn radio(&self) -> &'static str {
        self.radio
    }

    /// The rate to open the port at.
    pub fn open_baud(&self) -> u32 {
        self.open_baud
    }

    /// The gate path of the machine: `read` or `write`.
    pub fn path(&self) -> &'static str {
        match self.inner.path() {
            Path::Read => "read",
            Path::Write => "write",
        }
    }

    pub fn start(&mut self) -> Vec<Record> {
        records(self.inner.start())
    }

    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Record> {
        records(self.inner.feed(bytes))
    }

    /// `elapsed` seconds have passed since the previous call into the machine.
    pub fn tick(&mut self, elapsed: f64) -> ApiResult<Vec<Record>> {
        let d = Duration::try_from_secs_f64(elapsed).map_err(|_| {
            ApiError::request(format!(
                "tick needs a number of seconds >= 0, not {elapsed}"
            ))
        })?;
        Ok(records(self.inner.tick(d)))
    }

    pub fn disconnected(&mut self) -> Vec<Record> {
        records(self.inner.disconnected())
    }

    pub fn backup_saved(&mut self) -> Vec<Record> {
        records(self.inner.backup_saved())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::session::{Backup, Details};
    use std::collections::BTreeMap;

    /// The first frame the machine sends: it sets the rate and drains the line first, so the send follows the first wait.
    fn first_send(m: &mut Machine) -> (Vec<u8>, String) {
        let mut all = m.start();
        all.extend(m.tick(60.0).unwrap());
        match all.into_iter().find_map(|r| match r {
            Record::Send { frame, entry } => Some((frame, entry)),
            _ => None,
        }) {
            Some(s) => s,
            None => panic!("no send record"),
        }
    }

    #[test]
    fn identify_starts_with_the_rate_and_a_wait() {
        let mut m = Machine::ftx1_identify(BaudArg::Default).unwrap();
        assert_eq!(
            (m.radio(), m.path(), m.open_baud()),
            ("ftx1", "read", 38400)
        );
        let records = m.start();
        assert_eq!(records[0], Record::SetBaud { baud: 38400 });
        assert!(records.iter().any(|r| matches!(r, Record::Wait { .. })));
        // started once
        assert!(m.start().is_empty());
    }

    #[test]
    fn the_first_frame_and_its_entry_come_from_the_spec() {
        let mut m = Machine::ftx1_identify(BaudArg::Default).unwrap();
        let (frame, entry) = first_send(&mut m);
        assert_eq!(frame, b"ID;");
        assert_eq!(entry, "R1");
    }

    #[test]
    fn baud_arguments() {
        assert_eq!(open_baud(Radio::Ftx1, BaudArg::Auto).unwrap(), 38400);
        assert_eq!(open_baud(Radio::Ftx1, BaudArg::Fixed(9600)).unwrap(), 9600);
        assert_eq!(open_baud(Radio::Ft3185, BaudArg::Default).unwrap(), 115_200);
        let e = open_baud(Radio::Ftx1, BaudArg::Fixed(1234)).unwrap_err();
        assert_eq!(e.kind, "request");
        assert!(e.message.contains("1234"));
        assert!(Machine::ftx1_identify(BaudArg::Fixed(1234)).is_err());
    }

    #[test]
    fn read_options_are_checked_before_a_machine_exists() {
        let opts = |plan: Option<&str>, ex: &[&str], opt_ins: &[&str]| ReadOptions {
            baud: BaudArg::Default,
            plan: plan.map(str::to_owned),
            ex_keys: ex.iter().map(|s| (*s).to_owned()).collect(),
            opt_ins: opt_ins.iter().map(|s| (*s).to_owned()).collect(),
            cat: None,
            p105: None,
        };
        assert!(Machine::ftx1_read(&opts(None, &[], &[])).is_ok());
        assert!(Machine::ftx1_read(&opts(
            Some("adms"),
            &["01-01-01"],
            &["cat_settings", "p105"]
        ))
        .is_ok());
        assert!(Machine::ftx1_read(&opts(Some("none"), &[], &[])).is_ok());
        let e = Machine::ftx1_read(&opts(Some("bogus"), &[], &[]))
            .err()
            .unwrap();
        assert_eq!(e.kind, "request");
        // a write-path opt-in is refused before the gate is asked, an undeclared one by the gate's list
        let e = Machine::ftx1_read(&opts(None, &[], &["pmg"]))
            .err()
            .unwrap();
        assert!(e.message.contains("read path"));
        let e = Machine::ftx1_read(&opts(None, &[], &["no_such"]))
            .err()
            .unwrap();
        assert_eq!(e.kind, "request");
        let e = Machine::ftx1_read(&opts(None, &["nonsense"], &[]))
            .err()
            .unwrap();
        assert_eq!(e.kind, "request");
    }

    #[test]
    fn cat_and_p105_follow_the_opt_ins_unless_asked_otherwise() {
        let base = ReadOptions {
            plan: Some("none".into()),
            ..ReadOptions::default()
        };
        // a read whose opt-in is not open can be asked for: the machine is made, the gate refuses the frame later
        for (cat, p105) in [(Some(true), None), (None, Some(true)), (Some(false), None)] {
            let o = ReadOptions {
                opt_ins: vec!["cat_settings".into(), "p105".into()],
                cat,
                p105,
                ..base.clone()
            };
            assert!(Machine::ftx1_read(&o).is_ok());
        }
        let o = ReadOptions {
            p105: Some(true),
            ..base
        };
        assert!(Machine::ftx1_read(&o).is_ok());
    }

    #[test]
    fn clone_receive_waits_for_the_radio() {
        let mut m = Machine::ft3185_read().unwrap();
        assert_eq!((m.radio(), m.open_baud()), ("ft3185", 115_200));
        assert!(m.start().iter().any(|r| matches!(r, Record::Wait { .. })));
    }

    #[test]
    fn tick_takes_seconds_and_refuses_nonsense() {
        let mut m = Machine::ftx1_identify(BaudArg::Default).unwrap();
        m.start();
        assert!(m.tick(0.5).is_ok());
        for bad in [-1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(m.tick(bad).unwrap_err().kind, "request");
        }
    }

    #[test]
    fn a_dead_link_ends_the_sequence_with_a_failed_record() {
        let mut m = Machine::ftx1_identify(BaudArg::Default).unwrap();
        m.start();
        let end = m.disconnected();
        match end.last() {
            Some(Record::Failed {
                status,
                reason,
                gate,
                message,
                ..
            }) => {
                assert_eq!(
                    (status.as_str(), reason.as_str()),
                    ("aborted", "disconnect")
                );
                assert_eq!(gate, &None);
                assert!(message.contains("disconnect"));
            }
            other => panic!("not failed: {other:?}"),
        }
        assert!(m.disconnected().is_empty());
        assert!(m.backup_saved().is_empty());
        assert!(m.feed(b"x").is_empty());
    }

    #[test]
    fn every_action_kind_has_a_record() {
        use crate::protocol::session::{Done, Failed, Progress, Status};
        let b = Backup {
            image: vec![1, 2],
            ex: BTreeMap::from([("01-01-01".to_owned(), Some("+00".to_owned()))]),
            cat: BTreeMap::new(),
            identity: Details::default(),
        };
        assert_eq!(
            record(Action::SaveBackup(Box::new(b))),
            Record::SaveBackup {
                image: vec![1, 2],
                ex: json!({"01-01-01": "+00"}),
                cat: json!({}),
                identity: json!({}),
            }
        );
        assert_eq!(
            record(Action::SetBaud(9600)),
            Record::SetBaud { baud: 9600 }
        );
        assert_eq!(
            record(Action::Wait(Duration::from_millis(1500))),
            Record::Wait { seconds: 1.5 }
        );
        let p = Progress {
            phase: "read",
            unit: "blocks",
            done: 1,
            total: 2,
        };
        assert_eq!(
            record(Action::Progress(p)),
            Record::Progress {
                phase: "read".into(),
                unit: "blocks".into(),
                done: 1,
                total: 2
            }
        );
        let done = Done {
            status: Status::Completed,
            image: Some(vec![9]),
            details: Details::default(),
        };
        assert_eq!(
            record(Action::Done(Box::new(done))),
            Record::Done {
                status: "completed".into(),
                image: Some(vec![9]),
                details: json!({})
            }
        );
        use crate::protocol::session::Refuse;
        let refused = Failed {
            failure: Failure::Refused {
                reason: Refuse::NoBackup,
                gate: None,
            },
            details: Details::default(),
        };
        match record(Action::Failed(Box::new(refused))) {
            Record::Failed { status, reason, .. } => {
                assert_eq!((status.as_str(), reason.as_str()), ("refused", "no_backup"));
            }
            other => panic!("{other:?}"),
        }
    }

    // ---- the write machines ------------------------------------------------------------------------------------------

    const FTX1_USAGE: usize = 129_011;
    const FT3185_IMAGE: usize = 6356;

    fn ftx1_target() -> Vec<u8> {
        vec![0; FTX1_USAGE]
    }

    fn write_options() -> Ftx1WriteOptions {
        Ftx1WriteOptions {
            target: ftx1_target(),
            ..Ftx1WriteOptions::default()
        }
    }

    /// Run a machine that has no radio: every wait runs out. The records up to the end (or the guard).
    fn run_deaf(m: &mut Machine) -> Vec<Record> {
        let mut all = m.start();
        for _ in 0..1000 {
            if all
                .last()
                .is_some_and(|r| matches!(r, Record::Done { .. } | Record::Failed { .. }))
            {
                break;
            }
            let wait = all.iter().rev().find_map(|r| match r {
                Record::Wait { seconds } => Some(*seconds),
                _ => None,
            });
            all.extend(m.tick(wait.unwrap_or(1.0)).unwrap());
        }
        all
    }

    #[test]
    fn a_write_machine_is_a_dry_run_unless_live_and_sends_nothing() {
        let mut m = Machine::ftx1_write(&write_options()).unwrap();
        assert_eq!(
            (m.radio(), m.path(), m.open_baud()),
            ("ftx1", "write", 38400)
        );
        let records = run_deaf(&mut m);
        assert!(!records.iter().any(|r| matches!(r, Record::Send { .. })));
        assert!(
            matches!(records.last(), Some(Record::Done { status, .. }) if status == "dry_run"),
            "{:?}",
            records.last()
        );

        let o = Ft3185WriteOptions {
            target: vec![0; FT3185_IMAGE],
            backup: Some(vec![0; FT3185_IMAGE]),
            live: false,
        };
        // (a zero image has no model code: the dry run refuses it before it plans a frame)
        let mut m = Machine::ft3185_write(&o).unwrap();
        assert_eq!(
            (m.radio(), m.path(), m.open_baud()),
            ("ft3185", "write", 115_200)
        );
        let records = run_deaf(&mut m);
        assert!(!records.iter().any(|r| matches!(r, Record::Send { .. })));
        assert!(
            matches!(records.last(), Some(Record::Failed { status, reason, .. }) if status == "refused" && reason == "wrong_model"),
            "{:?}",
            records.last()
        );
    }

    #[test]
    fn a_target_of_the_wrong_size_is_refused_by_the_machine_not_sent() {
        let o = Ftx1WriteOptions {
            target: vec![0; 10],
            ..write_options()
        };
        let mut m = Machine::ftx1_write(&o).unwrap();
        let records = run_deaf(&mut m);
        assert!(!records.iter().any(|r| matches!(r, Record::Send { .. })));
        assert!(
            matches!(records.last(), Some(Record::Failed { reason, .. }) if reason == "target_size"),
            "{:?}",
            records.last()
        );
        let o = Ft3185WriteOptions::default();
        let mut m = Machine::ft3185_write(&o).unwrap();
        let records = run_deaf(&mut m);
        assert!(
            matches!(records.last(), Some(Record::Failed { reason, .. }) if reason == "target_size"),
            "{:?}",
            records.last()
        );
    }

    #[test]
    fn the_write_opt_ins_are_checked_before_a_machine_exists() {
        let with = |keys: &[&str]| Ftx1WriteOptions {
            opt_ins: keys.iter().map(|k| (*k).to_owned()).collect(),
            ..write_options()
        };
        assert!(Machine::ftx1_write(&with(&["cat_settings", "link_change", "rt_extra"])).is_ok());
        // the read-only opt-in stays closed on the write path, an undeclared key is refused as well
        let e = Machine::ftx1_write(&with(&["p105"])).err().unwrap();
        assert_eq!(e.kind, "request");
        assert!(e.message.contains("stays closed"), "{}", e.message);
        let e = Machine::ftx1_write(&with(&["no_such"])).err().unwrap();
        assert_eq!(e.kind, "request");
        assert!(e.message.contains("write path"), "{}", e.message);
    }

    #[test]
    fn the_other_write_options_are_checked_before_a_machine_exists() {
        let kind = |o: Ftx1WriteOptions| Machine::ftx1_write(&o).err().map(|e| e.kind);
        assert_eq!(
            kind(Ftx1WriteOptions {
                ex_target: BTreeMap::from([("nonsense".into(), "1".into())]),
                ..write_options()
            }),
            Some("request")
        );
        for bad in [-1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                kind(Ftx1WriteOptions {
                    restart_limit: Some(bad),
                    ..write_options()
                }),
                Some("request")
            );
            assert_eq!(
                kind(Ftx1WriteOptions {
                    restart_wait: Some(bad),
                    ..write_options()
                }),
                Some("request")
            );
        }
        for bad in [0, 256, -3] {
            assert_eq!(
                kind(Ftx1WriteOptions {
                    keys: vec![bad],
                    ..write_options()
                }),
                Some("request")
            );
        }
        assert_eq!(
            kind(Ftx1WriteOptions {
                cat_target: vec!["KS\u{e9};".into()],
                ..write_options()
            }),
            Some("request")
        );
        assert_eq!(
            kind(Ftx1WriteOptions {
                keys: vec![1, 255],
                key_seed: Some(7),
                restart_wait: Some(0.5),
                restart_limit: Some(6.0),
                backup_ve0: Some("0113".into()),
                all_blocks: true,
                pmg: true,
                ..write_options()
            }),
            None
        );
    }

    #[test]
    fn listed_keys_come_first_then_the_seeded_generator() {
        let mut k = key_source(&[9, 200], Some(5)).unwrap();
        let mut g = keys_from_seed(5);
        assert_eq!((k(), k()), (9, 200));
        for _ in 0..10 {
            assert_eq!(k(), g());
        }
        let mut d = key_source(&[], None).unwrap();
        let mut g = keys_from_seed(1);
        assert_eq!(d(), g());
    }

    #[test]
    fn a_live_write_without_a_backup_directory_is_refused_by_the_machine() {
        // the machine gets as far as the identity reads (read frames) and then refuses; no write frame leaves it
        let o = Ftx1WriteOptions {
            live: true,
            ..write_options()
        };
        let mut m = Machine::ftx1_write(&o).unwrap();
        let records = run_deaf(&mut m);
        assert!(
            records.iter().all(|r| match r {
                Record::Send { frame, .. } =>
                    !frame.starts_with(b"A0W") && !frame.starts_with(b"PS"),
                _ => true,
            }),
            "{records:?}"
        );
        assert!(matches!(records.last(), Some(Record::Failed { .. })));
    }
}
