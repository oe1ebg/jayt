//! The command layer of the desktop application: list the ports, identify an FTX-1, read an image, plan and run a write
//! (SPEC R17, docs/SAFETY.md "The desktop application in this build").
//!
//! This module knows nothing of Tauri (`lib.rs` is the thin glue), so it is tested with the scripted transport and,
//! in the integration tier, with the conformance transcripts.
//!
//! What it does, in the order it checks:
//!
//! 1. One radio operation at a time: a second request while one runs is refused (`busy`), before anything is opened.
//! 2. The port must be one the operating system lists *now* and that `jayt_serial::classify` offers (class `candidate`
//!    or `interface_unknown`). A name made up by the web view is refused (`port_not_offered`) before it is opened.
//! 3. The request is validated by `jayt_serial::live` (`Request::validate`) before the port is opened.
//! 4. The machines of identify and read are built on **read-path** gates only (`jayt_serial::live`): a frame outside
//!    `read_allowlist`, and every set form, is refused inside the machine, before the transport. The write flow
//!    (`write_plan`, `write`) is in the submodule `write`, which builds a `WriteRequest` and nothing else: the machine
//!    and its write-path gate come from `jayt_serial::live`. Live writes are not enabled on a real port in this build.
//! 5. The opt-ins of the read path (`cat_settings`, `p105`) arrive **by key** in `opt_ins` and stay off by default. They go
//!    unchanged into `ReadRequest::opt_ins`; `Request::validate` refuses a key the read path does not have (a write-path
//!    key such as `link_change`, an unknown word, any key for the FT-3185) before the port is opened. This module never
//!    maps a key to a frame or to a flag of its own: the machine and the gate do, from the spec.
//!
//! The radio itself sits behind the [`Radios`] trait. The only implementation in a release build is [`SerialRadios`];
//! [`ScriptedRadios`] exists in test builds only (`cfg(test)` or the `integration` feature), which
//! `tests/no_test_hook.rs` proves on the built executable.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use base64::Engine;
use jayt_core::protocol::session::{Backup, BaudMode, Progress, ReadPlan};
use jayt_serial::live::{self, LiveError, ReadRequest, Request, Run};
use jayt_serial::{ClassifiedPort, Radio};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

mod write;
pub use write::{
    confirmation_text, WriteArgs, WriteOutcome, WritePlan, WritePlanArgs, PLAN_LIFETIME,
};

/// Why a command did not run. The text goes to the web view as the rejection of the invoke call.
#[derive(Debug, thiserror::Error)]
pub enum CommandError {
    #[error("another radio operation is still running; wait for it to finish")]
    Busy,
    #[error("the serial ports could not be listed: {0}")]
    Ports(String),
    #[error(
        "{0:?} is not a serial port that can be a radio's programming port (list the ports again)"
    )]
    PortNotOffered(String),
    #[error("{0}")]
    Request(String),
    /// A write-flow check said no: the `reason` is a stable word, the `message` says what and that nothing was sent.
    #[error("{message}")]
    Refused {
        reason: &'static str,
        message: String,
    },
    #[error("{0}")]
    Live(#[from] LiveError),
}

/// What the commands need from the outside world: the list of ports and the means to run one request on one port.
pub trait Radios: Send + Sync {
    /// The ports of this computer with the verdict of `jayt_serial::classify`. Opens nothing.
    fn ports(&self) -> Result<Vec<ClassifiedPort>, String>;
    /// Run `request` on the named port (already checked to be an offered one) and report progress.
    fn run(
        &self,
        request: &Request,
        port: &str,
        progress: &mut dyn FnMut(&Progress),
    ) -> Result<Run, LiveError>;

    /// May a write of `radio` run on this radio list? The default is the answer of the comms library,
    /// `jayt_core::protocol::live_writes_allowed` (`LIVE_WRITE_RADIOS`): the desktop application has no switch of its
    /// own. The serial radio keeps the default; only the test radios override it, to cover both answers.
    /// `Service::write` asks this before anything is opened, and the entry of [`Radios::run_write`] asks the same list
    /// again, independently.
    fn writes_enabled(&self, radio: Radio) -> bool {
        jayt_core::protocol::live_writes_allowed(Some(radio))
    }

    /// Run a write request on the named port. The default is the entry of `jayt-serial` that opens a real port, with the
    /// caller's backup sink (the FTX-1 machine hands its backup over before its first write frame). That entry refuses a
    /// write of a radio outside `LIVE_WRITE_RADIOS` before it opens anything (`LiveError::WritesNotEnabled`), and the
    /// driver refuses its machine on a transport that reaches a radio.
    fn run_write(
        &self,
        request: &Request,
        port: &str,
        save_backup: &mut dyn FnMut(&Backup) -> Result<(), String>,
        progress: &mut dyn FnMut(&Progress),
    ) -> Result<Run, LiveError> {
        live::run_on_port_with_sink(request, port, save_backup, progress)
    }
}

/// The real thing: the serial ports of the operating system, opened with the settings of the radio's link description.
pub struct SerialRadios;

impl Radios for SerialRadios {
    fn ports(&self) -> Result<Vec<ClassifiedPort>, String> {
        jayt_serial::list_classified().map_err(|e| e.to_string())
    }

    fn run(
        &self,
        request: &Request,
        port: &str,
        progress: &mut dyn FnMut(&Progress),
    ) -> Result<Run, LiveError> {
        live::run_on_port_with_progress(request, port, progress)
    }
}

/// `identify`: the FTX-1 identity reads on the named port.
#[derive(Debug, Clone, Deserialize)]
pub struct IdentifyArgs {
    pub port: String,
}

/// The `baud` of a read as the front end sends it: `"auto"` or a rate.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum BaudArg {
    Rate(u32),
    Word(String),
}

impl BaudArg {
    fn mode(&self) -> Result<BaudMode, CommandError> {
        match self {
            BaudArg::Rate(rate) => Ok(BaudMode::Fixed(*rate)),
            BaudArg::Word(w) if w == "auto" => Ok(BaudMode::Auto),
            BaudArg::Word(w) => Err(CommandError::Request(format!(
                "unknown baud {w:?} (\"auto\" or a rate)"
            ))),
        }
    }
}

/// `read`: the named radio's image from the named port.
#[derive(Debug, Clone, Deserialize)]
pub struct ReadArgs {
    pub port: String,
    /// `ftx1` or `ft3185`.
    pub radio: String,
    /// FTX-1 only: `rt` (default), `adms` or `none`.
    #[serde(default)]
    pub plan: Option<String>,
    /// FTX-1 only: EX menu keys (`01-01-01`) to read after the image, as `jayt read --ex`. Checked by the machine and the
    /// read-path gate like every other frame; the front end of this build does not send any.
    #[serde(default)]
    pub ex_keys: Vec<String>,
    /// FTX-1 only: `"auto"` searches the baud rate, a number opens at that rate; absent: the link's default rate.
    #[serde(default)]
    pub baud: Option<BaudArg>,
    /// FTX-1 only: the read opt-ins by key (`cat_settings`, `p105`), as `jayt read --opt-in`. Off unless named. A key the
    /// read path does not have is refused by `Request::validate` before anything is opened.
    #[serde(default)]
    pub opt_ins: Vec<String>,
    /// Also return the capture of the exchange (the transcript format) for the glue to offer for saving.
    #[serde(default)]
    pub capture: bool,
}

/// One progress report, as the web view receives it (the `progress` action of the JavaScript machines).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProgressEvent {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub phase: &'static str,
    pub unit: &'static str,
    pub done: usize,
    pub total: usize,
}

impl From<&Progress> for ProgressEvent {
    fn from(p: &Progress) -> ProgressEvent {
        ProgressEvent {
            kind: "progress",
            phase: p.phase,
            unit: p.unit,
            done: p.done,
            total: p.total,
        }
    }
}

/// The ending of an identify.
#[derive(Debug, Clone, Serialize)]
pub struct IdentifyOutcome {
    /// `completed`, `aborted` or `refused`.
    pub status: String,
    pub reason: Option<String>,
    /// The machine's details: `id`, `ve`, `variant`, `model`.
    pub details: Value,
    /// `FTX-1 (Optima) — firmware V01-10 — PORT`, when the radio answered ID.
    pub display: Option<String>,
    pub frames: usize,
}

/// The ending of a read.
#[derive(Debug, Clone, Serialize)]
pub struct ReadOutcome {
    pub status: String,
    pub reason: Option<String>,
    pub details: Value,
    pub frames: usize,
    /// The image, base64 (the invoke channel carries JSON), only for a read that ended as `completed`.
    pub image_base64: Option<String>,
    pub image_bytes: Option<usize>,
    pub image_sha256: Option<String>,
    /// `jayt detect` of the image: the format and layout names.
    pub format: Option<String>,
    pub layout: Option<String>,
    /// Where the glue saved the capture, when one was asked for and the user chose a place.
    pub capture_path: Option<String>,
    /// The capture document, for the glue to save; never sent to the web view.
    #[serde(skip)]
    pub capture: Option<Value>,
}

/// Releases the busy flag when the operation ends, however it ends.
struct Busy<'a>(&'a AtomicBool);

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// The commands, over a [`Radios`].
pub struct Service {
    radios: Box<dyn Radios>,
    busy: AtomicBool,
    writes: write::WriteState,
}

fn port_json(c: &ClassifiedPort) -> Value {
    let p = &c.port;
    // the keys of `ClassifiedPort` in spec/dictionary/binding_api.json, so the front end can take it as is
    json!({
        "name": p.name,
        "kind": p.kind,
        "vid": p.vid,
        "pid": p.pid,
        "manufacturer": p.manufacturer,
        "product": p.product,
        "interface": p.interface,
        "radios": p.radios,
        "class": c.class.key(),
        "offered": c.class.is_offered(),
        "radio": c.radio.map(Radio::key),
        "radio_name": c.radio_name,
        "role": c.role,
        "role_text": c.role_text(),
        "reason": c.reason,
    })
}

impl Service {
    pub fn new(radios: Box<dyn Radios>) -> Service {
        Service::with_plan_lifetime(radios, PLAN_LIFETIME)
    }

    /// As [`Service::new`], with another lifetime of a write plan (the tests make it short).
    pub fn with_plan_lifetime(radios: Box<dyn Radios>, lifetime: Duration) -> Service {
        Service {
            radios,
            busy: AtomicBool::new(false),
            writes: write::WriteState::new(lifetime),
        }
    }

    fn begin(&self) -> Result<Busy<'_>, CommandError> {
        if self.busy.swap(true, Ordering::SeqCst) {
            return Err(CommandError::Busy);
        }
        Ok(Busy(&self.busy))
    }

    /// The ports with their classification. Opens nothing.
    pub fn list_ports(&self) -> Result<Vec<Value>, CommandError> {
        let list = self.radios.ports().map_err(CommandError::Ports)?;
        Ok(list.iter().map(port_json).collect())
    }

    /// Refuse a port that is not in the current list or that the classification does not offer.
    fn check_port(&self, port: &str) -> Result<(), CommandError> {
        let list = self.radios.ports().map_err(CommandError::Ports)?;
        match list.iter().find(|c| c.port.name == port) {
            Some(c) if c.class.is_offered() => Ok(()),
            _ => Err(CommandError::PortNotOffered(port.to_owned())),
        }
    }

    /// The identity reads of the FTX-1 (`ID;`, `VE0;`..`VE5;`, A2, A1: the read allowlist).
    pub fn identify(
        &self,
        args: &IdentifyArgs,
        progress: &mut dyn FnMut(ProgressEvent),
    ) -> Result<IdentifyOutcome, CommandError> {
        let _busy = self.begin()?;
        self.check_port(&args.port)?;
        let request = Request::Identify {
            baud: BaudMode::Default,
        };
        let run = self
            .radios
            .run(&request, &args.port, &mut |p| progress(p.into()))?;
        let outcome = run.outcome();
        Ok(IdentifyOutcome {
            display: jayt_serial::identity::display_line(
                Radio::Ftx1,
                &outcome.details,
                Some(&args.port),
            ),
            status: outcome.status,
            reason: outcome.reason,
            details: outcome.details,
            frames: run.capture.events().len(),
        })
    }

    /// A read: FTX-1 (the plan `rt`, `adms` or `none`) or the FT-3185 clone receive. Read-path gates only.
    pub fn read(
        &self,
        args: &ReadArgs,
        progress: &mut dyn FnMut(ProgressEvent),
    ) -> Result<ReadOutcome, CommandError> {
        let radio = Radio::parse(&args.radio)
            .ok_or_else(|| CommandError::Request(format!("unknown radio {:?}", args.radio)))?;
        let plan = match args.plan.as_deref() {
            None | Some("rt") => ReadPlan::Rt,
            Some("adms") => ReadPlan::Adms,
            Some("none") => ReadPlan::None,
            Some(other) => {
                return Err(CommandError::Request(format!(
                    "unknown read plan {other:?} (rt, adms or none)"
                )))
            }
        };
        let baud = match &args.baud {
            None => BaudMode::Default,
            Some(b) => b.mode()?,
        };
        let request = Request::Read(ReadRequest {
            radio,
            baud,
            plan,
            ex_keys: args.ex_keys.clone(),
            opt_ins: args.opt_ins.iter().cloned().collect::<BTreeSet<_>>(),
        });
        // before anything is opened, and before the busy flag is taken
        request.validate()?;
        let _busy = self.begin()?;
        self.check_port(&args.port)?;
        let run = self
            .radios
            .run(&request, &args.port, &mut |p| progress(p.into()))?;
        let outcome = run.outcome();
        let image = run.image();
        let detected = image.and_then(|i| jayt_core::detect(i).ok());
        Ok(ReadOutcome {
            status: outcome.status,
            reason: outcome.reason,
            details: outcome.details,
            frames: run.capture.events().len(),
            image_base64: image.map(|i| base64::engine::general_purpose::STANDARD.encode(i)),
            image_bytes: image.map(<[u8]>::len),
            image_sha256: outcome.image_sha256,
            format: detected.as_ref().map(|d| d.format.clone()),
            layout: detected.as_ref().map(|d| d.layout.clone()),
            capture_path: None,
            capture: args.capture.then(|| run.capture_document()),
        })
    }
}

// ---- the scripted radio (test builds only) -------------------------------------------------------------------------

#[cfg(any(test, feature = "integration"))]
pub use scripted::ScriptedRadios;

#[cfg(any(test, feature = "integration"))]
mod scripted {
    use std::sync::Mutex;

    use jayt_core::ports::PortInfo;
    use jayt_serial::transcript::Transcript;
    use jayt_serial::ScriptedTransport;

    use super::*;

    type RadioFor = Box<dyn Fn(&str) -> Option<ScriptedTransport> + Send + Sync>;

    /// Test builds only: a made-up list of ports and, per port name, the radio that answers on it. A port without a
    /// radio must never be opened: opening it is an error the tests look for.
    pub struct ScriptedRadios {
        pub ports: Vec<PortInfo>,
        radio: RadioFor,
        write_radio: Option<TranscriptFor>,
        opened: Mutex<Vec<String>>,
    }

    type TranscriptFor = Box<dyn Fn(&str) -> Option<Transcript> + Send + Sync>;

    impl ScriptedRadios {
        pub fn new(
            ports: Vec<PortInfo>,
            radio: impl Fn(&str) -> Option<ScriptedTransport> + Send + Sync + 'static,
        ) -> ScriptedRadios {
            ScriptedRadios {
                ports,
                radio: Box::new(radio),
                write_radio: None,
                opened: Mutex::new(Vec::new()),
            }
        }

        /// The radio that answers a write request is the recording of a write transcript, as `jayt write --test-transcript`
        /// plays it: the block keys, the backup version and the restart limit of the recording are used. Without it a
        /// write plays the transport of [`ScriptedRadios::new`].
        pub fn with_write_transcript(
            mut self,
            f: impl Fn(&str) -> Option<Transcript> + Send + Sync + 'static,
        ) -> ScriptedRadios {
            self.write_radio = Some(Box::new(f));
            self
        }

        /// The names of the ports that were opened, in order.
        pub fn opened(&self) -> Vec<String> {
            self.opened.lock().expect("lock").clone()
        }
    }

    impl Radios for ScriptedRadios {
        fn ports(&self) -> Result<Vec<ClassifiedPort>, String> {
            Ok(jayt_core::ports::classify(
                self.ports.clone(),
                &jayt_core::ports::all_links(),
            ))
        }

        fn run(
            &self,
            request: &Request,
            port: &str,
            progress: &mut dyn FnMut(&Progress),
        ) -> Result<Run, LiveError> {
            self.opened.lock().expect("lock").push(port.to_owned());
            let Some(mut transport) = (self.radio)(port) else {
                return Err(LiveError::Request(format!(
                    "TEST-ONLY: the port {port} was opened"
                )));
            };
            live::run_on_with_progress(request, &mut transport, progress)
        }

        fn writes_enabled(&self, _radio: Radio) -> bool {
            true
        }

        fn run_write(
            &self,
            request: &Request,
            port: &str,
            save_backup: &mut dyn FnMut(&Backup) -> Result<(), String>,
            progress: &mut dyn FnMut(&Progress),
        ) -> Result<Run, LiveError> {
            self.opened.lock().expect("lock").push(port.to_owned());
            let mut request = request.clone();
            let mut transport = match &self.write_radio {
                Some(f) => {
                    let Some(t) = f(port) else {
                        return Err(LiveError::Request(format!(
                            "TEST-ONLY: the port {port} was opened"
                        )));
                    };
                    if let Request::Write(w) = &mut request {
                        // a replay sends the frames of the recording
                        w.keys = live::KeyPlan::Fixed(t.recorded_write_keys());
                        if let Some(v) = t
                            .doc
                            .pointer("/host/args/backup_ve0")
                            .and_then(Value::as_str)
                        {
                            w.backup_ve0 = Some(v.to_owned());
                        }
                        if let Some(s) = t
                            .doc
                            .pointer("/host/args/restart_limit")
                            .and_then(Value::as_f64)
                        {
                            w.restart_limit = Some(Duration::from_secs_f64(s));
                        }
                    }
                    ScriptedTransport::from_transcript(&t)
                }
                None => {
                    let Some(t) = (self.radio)(port) else {
                        return Err(LiveError::Request(format!(
                            "TEST-ONLY: the port {port} was opened"
                        )));
                    };
                    t
                }
            };
            live::run_on_with_sink(&request, &mut transport, save_backup, progress)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use jayt_core::ports::{all_links, PortInfo};
    use jayt_serial::fake::Step;
    use jayt_serial::{Link, ScriptedTransport};

    use super::*;

    fn usb(name: &str, vid: u16, pid: u16, interface: Option<u8>) -> PortInfo {
        PortInfo {
            name: name.to_owned(),
            kind: "usb",
            vid: Some(vid),
            pid: Some(pid),
            manufacturer: Some("Maker".into()),
            product: Some("Bridge".into()),
            interface,
            radios: vec![],
        }
    }

    /// An FTX-1 programming port, one that is the FTX-1's other port, and a port of nothing we know.
    fn ports() -> Vec<PortInfo> {
        let l = Link::for_radio(Radio::Ftx1).unwrap();
        let none = usb("/dev/cu.other", 0x1111, 0x2222, None);
        let (prog, aux) = (
            l.ports.iter().find(|p| p.programming).unwrap(),
            l.ports.iter().find(|p| !p.programming),
        );
        let mut v = vec![usb("/dev/cu.cat1", l.vid, l.pid, prog.usb_interface)];
        if let Some(a) = aux {
            v.push(usb("/dev/cu.cat2", l.vid, l.pid, a.usb_interface));
        }
        v.push(none);
        v
    }

    fn silent_radio(port: &str) -> Option<ScriptedTransport> {
        (port == "/dev/cu.cat1").then(|| ScriptedTransport::new(vec![]))
    }

    fn service(
        radio: impl Fn(&str) -> Option<ScriptedTransport> + Send + Sync + 'static,
    ) -> Service {
        Service::new(Box::new(ScriptedRadios::new(ports(), radio)))
    }

    fn read_args(radio: &str) -> ReadArgs {
        ReadArgs {
            port: "/dev/cu.cat1".into(),
            radio: radio.into(),
            plan: None,
            ex_keys: vec![],
            baud: None,
            opt_ins: vec![],
            capture: false,
        }
    }

    #[test]
    fn the_ports_are_listed_with_their_class_and_the_keys_of_the_binding_contract() {
        let list = service(silent_radio).list_ports().unwrap();
        assert!(list.len() >= 2);
        let first = &list[0];
        assert_eq!(first["name"], "/dev/cu.cat1");
        assert_eq!(first["offered"], true);
        assert_eq!(first["radio"], "ftx1");
        for key in [
            "name",
            "kind",
            "vid",
            "pid",
            "manufacturer",
            "product",
            "interface",
            "radios",
            "class",
            "offered",
            "radio",
            "radio_name",
            "role",
            "role_text",
            "reason",
        ] {
            assert!(first.get(key).is_some(), "missing {key}");
        }
        let other = list.iter().find(|p| p["name"] == "/dev/cu.other").unwrap();
        assert_eq!(
            (other["class"].as_str(), other["offered"].as_bool()),
            (Some("other"), Some(false))
        );
        assert!(other["radio"].is_null());
        // the front end re-classifies the same list: only `name`, `kind`, `vid`, `pid`, `interface` matter, and exist
        assert!(!all_links().is_empty());
    }

    #[test]
    fn a_port_that_is_not_offered_is_never_opened() {
        let radios = Arc::new(ScriptedRadios::new(ports(), |_| {
            Some(ScriptedTransport::new(vec![]))
        }));
        struct Shared(Arc<ScriptedRadios>);
        impl Radios for Shared {
            fn ports(&self) -> Result<Vec<ClassifiedPort>, String> {
                self.0.ports()
            }
            fn run(
                &self,
                r: &Request,
                p: &str,
                f: &mut dyn FnMut(&Progress),
            ) -> Result<Run, LiveError> {
                self.0.run(r, p, f)
            }
        }
        let s = Service::new(Box::new(Shared(radios.clone())));
        for name in ["/dev/cu.other", "/dev/not-listed", ""] {
            let e = s
                .identify(&IdentifyArgs { port: name.into() }, &mut |_| {})
                .unwrap_err();
            assert!(matches!(e, CommandError::PortNotOffered(_)), "{name}: {e}");
            let mut a = read_args("ftx1");
            a.port = name.into();
            assert!(matches!(
                s.read(&a, &mut |_| {}),
                Err(CommandError::PortNotOffered(_))
            ));
        }
        assert!(radios.opened().is_empty(), "{:?}", radios.opened());
        // the second port of the FTX-1 is not a programming port either (when the dictionary numbers its interfaces)
        let aux = s.list_ports().unwrap();
        if let Some(p) = aux.iter().find(|p| p["name"] == "/dev/cu.cat2") {
            if p["offered"] == false {
                let e = s
                    .identify(
                        &IdentifyArgs {
                            port: "/dev/cu.cat2".into(),
                        },
                        &mut |_| {},
                    )
                    .unwrap_err();
                assert!(matches!(e, CommandError::PortNotOffered(_)));
                assert!(radios.opened().is_empty());
            }
        }
    }

    #[test]
    fn a_bad_request_is_refused_before_the_port_is_looked_at() {
        let s = service(|_| panic!("nothing may be opened"));
        let mut a = read_args("ftx1");
        a.radio = "ft9999".into();
        assert!(matches!(
            s.read(&a, &mut |_| {}),
            Err(CommandError::Request(_))
        ));
        let mut a = read_args("ftx1");
        a.plan = Some("everything".into());
        assert!(matches!(
            s.read(&a, &mut |_| {}),
            Err(CommandError::Request(_))
        ));
        // the FT-3185 clone receive has no plan
        let mut a = read_args("ft3185");
        a.plan = Some("adms".into());
        let e = s.read(&a, &mut |_| {}).unwrap_err();
        assert!(
            matches!(e, CommandError::Live(LiveError::Request(_))),
            "{e}"
        );
        // an EX key that is not one is refused by the machine, before a byte is sent
        let mut a = read_args("ftx1");
        a.ex_keys = vec!["not-an-ex-key".into()];
        let e = service(silent_radio).read(&a, &mut |_| {}).unwrap_err();
        assert!(
            matches!(e, CommandError::Live(LiveError::Machine(_))),
            "{e}"
        );
        // all of them were refused before the busy flag was taken
        assert!(s.begin().is_ok());
    }

    #[test]
    fn plans_are_passed_through() {
        for plan in [None, Some("rt"), Some("adms"), Some("none")] {
            let mut a = read_args("ftx1");
            a.plan = plan.map(str::to_owned);
            // a radio that never answers: the read ends aborted, which is an outcome, not an error
            let out = service(silent_radio).read(&a, &mut |_| {}).unwrap();
            assert_eq!(out.status, "aborted", "{plan:?}");
            assert!(out.image_base64.is_none() && out.image_sha256.is_none());
            assert!(out.capture.is_none());
        }
    }

    #[test]
    fn the_read_opt_ins_arrive_by_key_and_are_off_by_default() {
        // nothing named: nothing opened (the capture records the opt-ins in force)
        let mut a = read_args("ftx1");
        a.capture = true;
        let out = service(silent_radio).read(&a, &mut |_| {}).unwrap();
        let doc = out.capture.unwrap();
        assert_eq!(doc["opt_ins"], json!([]));
        assert_eq!(doc["host"]["args"]["cat"], false);
        assert_eq!(doc["host"]["args"]["p105"], false);
        // each key reaches the read request unchanged (and only that key)
        for (keys, cat, p105) in [
            (vec!["cat_settings"], true, false),
            (vec!["p105"], false, true),
            (vec!["p105", "cat_settings", "p105"], true, true),
        ] {
            let mut a = read_args("ftx1");
            a.capture = true;
            a.opt_ins = keys.iter().map(|k| (*k).to_owned()).collect();
            let out = service(silent_radio).read(&a, &mut |_| {}).unwrap();
            let doc = out.capture.unwrap();
            let mut want: Vec<&str> = keys.clone();
            want.sort_unstable();
            want.dedup();
            assert_eq!(doc["opt_ins"], json!(want), "{keys:?}");
            assert_eq!(doc["host"]["args"]["cat"], cat, "{keys:?}");
            assert_eq!(doc["host"]["args"]["p105"], p105, "{keys:?}");
        }
    }

    #[test]
    fn an_opt_in_the_read_path_does_not_have_is_refused_before_anything_is_opened() {
        // write-path keys of the protocol dictionary, an unknown word, an empty key
        for key in ["link_change", "rt_extra", "write_everything", ""] {
            let s = service(|_| panic!("nothing may be opened"));
            let mut a = read_args("ftx1");
            a.opt_ins = vec![key.into()];
            let e = s.read(&a, &mut |_| {}).unwrap_err();
            assert!(
                matches!(e, CommandError::Live(LiveError::Request(_))),
                "{key:?}: {e}"
            );
            // a good key next to a bad one does not save the request
            a.opt_ins = vec!["cat_settings".into(), key.into()];
            assert!(s.read(&a, &mut |_| {}).is_err(), "{key:?}");
            // refused before the busy flag was taken
            assert!(s.begin().is_ok());
        }
        // the FT-3185 clone receive takes none
        let mut a = read_args("ft3185");
        a.opt_ins = vec!["p105".into()];
        let e = service(silent_radio).read(&a, &mut |_| {}).unwrap_err();
        assert!(
            matches!(e, CommandError::Live(LiveError::Request(_))),
            "{e}"
        );
    }

    #[test]
    fn opt_ins_are_read_from_the_json_of_the_invoke_call() {
        let args: ReadArgs = serde_json::from_value(
            json!({"port": "p", "radio": "ftx1", "opt_ins": ["cat_settings", "p105"]}),
        )
        .unwrap();
        assert_eq!(args.opt_ins, ["cat_settings", "p105"]);
        let none: ReadArgs = serde_json::from_value(json!({"port": "p", "radio": "ftx1"})).unwrap();
        assert!(none.opt_ins.is_empty());
        // the opt-ins are a list of words, not one word
        assert!(serde_json::from_value::<ReadArgs>(
            json!({"port": "p", "radio": "ftx1", "opt_ins": "p105"})
        )
        .is_err());
    }

    #[test]
    fn a_radio_that_goes_away_is_an_outcome_with_a_capture_on_request() {
        let id = b"ID;".to_vec();
        let s = service(move |p| {
            (p == "/dev/cu.cat1").then(|| {
                ScriptedTransport::new(vec![
                    Step::Host {
                        data: id.clone(),
                        lost: false,
                    },
                    Step::Disconnect,
                ])
            })
        });
        let mut a = read_args("ftx1");
        a.capture = true;
        let mut seen = Vec::new();
        let out = s.read(&a, &mut |p| seen.push(p)).unwrap();
        assert_eq!(
            (out.status.as_str(), out.reason.as_deref()),
            ("aborted", Some("disconnect"))
        );
        let doc = out.capture.as_ref().expect("capture was asked for");
        assert_eq!(doc["events"][1]["event"], "disconnect");
        assert_eq!(out.frames, 2);
        // the capture never travels to the web view
        let sent = serde_json::to_value(&out).unwrap();
        assert!(sent.get("capture").is_none());
        assert!(sent["capture_path"].is_null());
        assert!(seen.iter().all(|p| p.kind == "progress"));
    }

    #[test]
    fn identify_reports_the_outcome_and_progress() {
        let s = service(silent_radio);
        let mut seen = Vec::new();
        let out = s
            .identify(
                &IdentifyArgs {
                    port: "/dev/cu.cat1".into(),
                },
                &mut |p| seen.push(p),
            )
            .unwrap();
        // nothing answers: no ID, no display line
        assert!(out.display.is_none());
        assert_ne!(out.status, "refused");
        assert!(out.details.is_object());
        assert!(seen
            .iter()
            .all(|p| p.done <= p.total && p.kind == "progress"));
    }

    #[test]
    fn a_clone_receive_that_hears_nothing_times_out_on_the_virtual_clock() {
        let out = service(silent_radio)
            .read(&read_args("ft3185"), &mut |_| {})
            .unwrap();
        assert_eq!(
            (out.status.as_str(), out.reason.as_deref()),
            ("aborted", Some("timeout"))
        );
    }

    #[test]
    fn the_baud_of_a_read_is_auto_a_rate_or_absent() {
        let parse = |v: serde_json::Value| -> ReadArgs {
            serde_json::from_value(serde_json::json!({"port": "p", "radio": "ftx1", "baud": v}))
                .unwrap()
        };
        assert_eq!(
            parse("auto".into()).baud.unwrap().mode().unwrap(),
            BaudMode::Auto
        );
        assert_eq!(
            parse(38400.into()).baud.unwrap().mode().unwrap(),
            BaudMode::Fixed(38400)
        );
        assert!(parse(serde_json::Value::Null).baud.is_none());
        // an unknown word is a request error before any port is opened
        let mut args = read_args("ftx1");
        args.baud = Some(BaudArg::Word("fast".into()));
        let e = service(silent_radio).read(&args, &mut |_| {}).unwrap_err();
        assert!(matches!(e, CommandError::Request(_)), "{e}");
        // the FT-3185 clone receive takes no baud: refused by the request check of jayt-serial
        let mut args = read_args("ft3185");
        args.baud = Some(BaudArg::Word("auto".into()));
        let e = service(silent_radio).read(&args, &mut |_| {}).unwrap_err();
        assert!(matches!(e, CommandError::Live(_)), "{e}");
    }

    #[test]
    fn one_operation_at_a_time() {
        let s = service(silent_radio);
        let first = s.begin().unwrap();
        for e in [
            s.identify(
                &IdentifyArgs {
                    port: "/dev/cu.cat1".into(),
                },
                &mut |_| {},
            )
            .unwrap_err(),
            s.read(&read_args("ftx1"), &mut |_| {}).unwrap_err(),
        ] {
            assert!(matches!(e, CommandError::Busy), "{e}");
        }
        drop(first);
        // released: the next one runs
        assert!(s.read(&read_args("ftx1"), &mut |_| {}).is_ok());
        // and released again after a failure
        let _ = s.read(&read_args("ftx1"), &mut |_| {});
        assert!(s.begin().is_ok());
    }

    #[test]
    fn error_texts_are_plain() {
        let texts = [
            CommandError::Busy.to_string(),
            CommandError::PortNotOffered("COM1".into()).to_string(),
            CommandError::Ports("denied".into()).to_string(),
            CommandError::Request("no".into()).to_string(),
        ];
        assert!(texts.iter().all(|t| !t.is_empty()));
        assert!(texts[1].contains("COM1"));
    }

    #[test]
    fn the_progress_event_has_the_shape_of_the_javascript_action() {
        let p = Progress {
            phase: "read",
            unit: "blocks",
            done: 3,
            total: 10,
        };
        assert_eq!(
            serde_json::to_value(ProgressEvent::from(&p)).unwrap(),
            json!({"type": "progress", "phase": "read", "unit": "blocks", "done": 3, "total": 10})
        );
    }
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod commands_tests;
