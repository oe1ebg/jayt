//! The read-only operations of the command-line tool: identify and read (R11).
//!
//! Every machine here is built from a **read-path** gate ([`Path::Read`]) of the embedded dictionary, so a frame outside
//! `read_allowlist` (and every set form) is refused inside the machine before it can reach the transport. This module
//! has no write machine and no way to ask for one: a write is not an operation of this crate's live API (AGENTS.md,
//! "Radio safety": the Rust write path stays off real ports until conformance and an owner-present live test).
//!
//! The opt-ins come from the request alone (the caller's explicit flags); nothing here reads an environment variable
//! or a file.

use std::collections::BTreeSet;

use jayt_core::protocol::gate::{Gate, GateError, Path};
use jayt_core::protocol::session::{
    BaudMode, Ft3185Read, Ftx1Identify, Ftx1Read, Ftx1ReadConfig, Machine, Progress, ReadPlan,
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
        }
    }

    pub fn baud(&self) -> BaudMode {
        match self {
            Request::Identify { baud } => *baud,
            Request::Read(r) => r.baud,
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
        Ok(())
    }

    fn meta(&self) -> Meta {
        let (opt_ins, args) = match self {
            Request::Identify { baud } => (
                BTreeSet::new(),
                json!({"identify_only": true, "baud": baud_json(*baud), "plan": "none"}),
            ),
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
    let mut machine = request.machine()?;
    let mut capture = Capture::new();
    // a read path never asks for a backup; a sink that refuses makes sure nothing is stored by accident
    let mut no_backup =
        |_: &jayt_core::protocol::session::Backup| Err("the read path stores no backup".to_owned());
    let end = drive_with_progress(
        machine.as_mut(),
        transport,
        &mut no_backup,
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

/// Open the port the caller named, with the settings of the radio's link description, and run `request` on it.
/// Nothing is picked: `port` is the explicit `--port`.
pub fn run_on_port(request: &Request, port: &str) -> Result<Run, LiveError> {
    run_on_port_with_progress(request, port, &mut |_| {})
}

/// As [`run_on_port`], reporting the progress of the sequence to `progress`.
pub fn run_on_port_with_progress(
    request: &Request,
    port: &str,
    progress: &mut dyn FnMut(&Progress),
) -> Result<Run, LiveError> {
    request.validate()?;
    let link = Link::for_radio(request.radio())?;
    let mut transport = SerialTransport::open(port, &link, open_baud(&link, request.baud()))?;
    run_on_with_progress(request, &mut transport, progress)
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
}
