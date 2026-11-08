//! The protocol machines as the JavaScript package sees them (ADR 0015): the core's sans-IO machines behind one object
//! type, their actions as plain records. Only the read path exists here: every constructor loads a read-path gate from
//! the embedded spec, and nothing in this file can make a `Send` record, build a gate for the write path or open an
//! opt-in the read path does not know (the core refuses it).

use std::collections::BTreeSet;
use std::time::Duration;

use jayt_core::protocol::gate::{Gate, Path};
use jayt_core::protocol::session::{
    Action, BaudMode, Failure, Ft3185Read, Ftx1Identify, Ftx1Read, Ftx1ReadConfig,
    Machine as CoreMachine, ReadPlan,
};
use serde_json::{json, Value};

use crate::api::{link_settings, ApiError, ApiResult};

/// The opt-ins the FTX-1 read implements (the others of the dictionary belong to the write path); the same two as the
/// `jayt` command-line tool (`jayt-serial`, `READ_OPT_INS`).
pub const READ_OPT_INS: [&str; 2] = ["cat_settings", "p105"];

/// What a machine asks its caller to do, as plain data (ADR 0015).
#[derive(Debug, Clone, PartialEq)]
pub enum Record {
    /// Write these bytes; `entry` is the dictionary entry that admitted the frame.
    Send { frame: Vec<u8>, entry: String },
    /// From now on wait up to `seconds` for input; if nothing completes the wait, call `tick` with that time.
    Wait { seconds: f64 },
    /// Change the serial rate before anything else is sent.
    SetBaud { baud: u32 },
    /// Store this backup, then call `backup_saved` (write machines only; none is built before M5).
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
}

/// A protocol machine of the read path.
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
fn open_baud(radio: &str, baud: BaudArg) -> ApiResult<u32> {
    let link = link_settings(radio)?;
    let default = link["baud"].as_u64().and_then(|n| u32::try_from(n).ok());
    let Some(default) = default else {
        return Err(ApiError::new(
            "spec",
            "protocol dictionary: no default baud",
        ));
    };
    match baud {
        BaudArg::Default | BaudArg::Auto => Ok(default),
        BaudArg::Fixed(n) => {
            let allowed = link["allowed_bauds"].as_array().into_iter().flatten();
            if allowed.filter_map(Value::as_u64).any(|a| a == u64::from(n)) {
                Ok(n)
            } else {
                Err(ApiError::request(format!(
                    "baud rate {n} is not one the radio offers ({})",
                    link["allowed_bauds"]
                )))
            }
        }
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

impl Machine {
    /// FTX-1 identity: the optional baud search, `ID;`, `VE0;`..`VE5;`, A2 and A1.
    pub fn ftx1_identify(baud: BaudArg) -> ApiResult<Machine> {
        let open = open_baud("ftx1", baud)?;
        let gate = read_gate("ftx1", &BTreeSet::new())?;
        Ok(Machine {
            inner: Box::new(Ftx1Identify::new(gate, mode(baud))?),
            radio: "ftx1",
            open_baud: open,
        })
    }

    /// FTX-1 read: identity, the image blocks of the plan, EX reads and the optional reads the opt-ins open.
    pub fn ftx1_read(options: &ReadOptions) -> ApiResult<Machine> {
        if let Some(k) = options
            .opt_ins
            .iter()
            .find(|k| !READ_OPT_INS.contains(&k.as_str()))
        {
            return Err(ApiError::request(format!(
                "opt-in {k:?} does not belong to the read path ({})",
                READ_OPT_INS.join(", ")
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
        let open = open_baud("ftx1", options.baud)?;
        let opt_ins: BTreeSet<String> = options.opt_ins.iter().cloned().collect();
        let gate = read_gate("ftx1", &opt_ins)?;
        let cfg = Ftx1ReadConfig {
            baud: mode(options.baud),
            plan,
            ex_keys: options.ex_keys.clone(),
            cat: opt_ins.contains("cat_settings"),
            p105: opt_ins.contains("p105"),
        };
        Ok(Machine {
            inner: Box::new(Ftx1Read::new(gate, cfg)?),
            radio: "ftx1",
            open_baud: open,
        })
    }

    /// FT-3185 clone receive.
    pub fn ft3185_read() -> ApiResult<Machine> {
        let open = open_baud("ft3185", BaudArg::Default)?;
        let gate = read_gate("ft3185", &BTreeSet::new())?;
        Ok(Machine {
            inner: Box::new(Ft3185Read::new(gate)?),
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

    /// The gate path of the machine: always `read` here.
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
    use jayt_core::protocol::session::{Backup, Details};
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
        assert_eq!(open_baud("ftx1", BaudArg::Auto).unwrap(), 38400);
        assert_eq!(open_baud("ftx1", BaudArg::Fixed(9600)).unwrap(), 9600);
        assert_eq!(open_baud("ft3185", BaudArg::Default).unwrap(), 115_200);
        let e = open_baud("ftx1", BaudArg::Fixed(1234)).unwrap_err();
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
        use jayt_core::protocol::session::{Done, Failed, Progress, Status};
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
        use jayt_core::protocol::session::Refuse;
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
}
