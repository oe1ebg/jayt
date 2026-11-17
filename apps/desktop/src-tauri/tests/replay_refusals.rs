//! Integration tier (SPEC R22) of the command layer: requests the read commands must refuse before a port is opened,
//! checked over the scripted radio with the real read transcripts of `conformance/protocol/`.
//!
//! Nothing here opens a serial port or sends a command: the scripted radio counts the ports it was asked to open, and
//! every test below expects that count to stay empty.
//!
//! Run with `cargo test -p jayt-desktop --features integration`.
#![cfg(feature = "integration")]

use std::path::{Path, PathBuf};

use jayt_core::ports::PortInfo;
use jayt_core::protocol::session::Progress;
use jayt_desktop_lib::commands::{
    BaudArg, CommandError, IdentifyArgs, Radios, ReadArgs, ScriptedRadios, Service,
};
use jayt_serial::live::{LiveError, Request, Run};
use jayt_serial::transcript::Transcript;
use jayt_serial::{ClassifiedPort, Link, Radio, ScriptedTransport};

const PORT: &str = "/dev/cu.jayt-fake";

fn transcript() -> Transcript {
    let path: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../conformance/protocol/ftx1_read_ok.transcript.json");
    Transcript::from_file(&path, false).unwrap()
}

fn port() -> PortInfo {
    let l = Link::for_radio(Radio::Ftx1).unwrap();
    PortInfo {
        name: PORT.into(),
        kind: "usb",
        vid: Some(l.vid),
        pid: Some(l.pid),
        manufacturer: None,
        product: None,
        interface: None,
        radios: vec![],
    }
}

fn args(radio: &str, plan: Option<&str>, baud: Option<BaudArg>) -> ReadArgs {
    ReadArgs {
        port: PORT.into(),
        radio: radio.into(),
        plan: plan.map(str::to_owned),
        ex_keys: vec![],
        baud,
        opt_ins: vec![],
        capture: false,
    }
}

fn service() -> (Service, std::sync::Arc<ScriptedRadios>) {
    let t = transcript();
    let radios = std::sync::Arc::new(ScriptedRadios::new(vec![port()], move |p| {
        (p == PORT).then(|| ScriptedTransport::from_transcript(&t))
    }));
    (Service::new(Box::new(SharedRadios(radios.clone()))), radios)
}

/// Lets the test keep a handle on the scripted radio that the service owns.
struct SharedRadios(std::sync::Arc<ScriptedRadios>);

impl Radios for SharedRadios {
    fn ports(&self) -> Result<Vec<ClassifiedPort>, String> {
        self.0.ports()
    }
    fn run(
        &self,
        request: &Request,
        port: &str,
        progress: &mut dyn FnMut(&Progress),
    ) -> Result<Run, LiveError> {
        self.0.run(request, port, progress)
    }
}

#[test]
fn bad_requests_are_refused_before_any_port_is_opened() {
    let (service, radios) = service();
    let unknown_radio = service
        .read(&args("ft-9000", None, None), &mut |_| {})
        .unwrap_err();
    assert!(
        matches!(unknown_radio, CommandError::Request(ref m) if m.contains("unknown radio")),
        "{unknown_radio}"
    );
    let unknown_plan = service
        .read(&args("ftx1", Some("everything"), None), &mut |_| {})
        .unwrap_err();
    assert!(
        matches!(unknown_plan, CommandError::Request(ref m) if m.contains("unknown read plan")),
        "{unknown_plan}"
    );
    let unknown_baud = service
        .read(
            &args("ftx1", None, Some(BaudArg::Word("fast".into()))),
            &mut |_| {},
        )
        .unwrap_err();
    assert!(
        matches!(unknown_baud, CommandError::Request(_)),
        "{unknown_baud}"
    );
    assert!(radios.opened().is_empty(), "no port was opened");
}

#[test]
fn a_port_that_is_not_listed_is_refused_for_identify_and_read() {
    let (service, radios) = service();
    let e = service
        .identify(
            &IdentifyArgs {
                port: "/dev/cu.made-up".into(),
            },
            &mut |_| {},
        )
        .unwrap_err();
    assert!(matches!(e, CommandError::PortNotOffered(_)), "{e}");
    let mut a = args("ftx1", Some("none"), None);
    a.port = "/dev/cu.made-up".into();
    let e = service.read(&a, &mut |_| {}).unwrap_err();
    assert!(matches!(e, CommandError::PortNotOffered(_)), "{e}");
    assert!(radios.opened().is_empty(), "no port was opened");
}

#[test]
fn the_port_list_names_the_fake_port_and_opens_nothing() {
    let (service, radios) = service();
    let list = service.list_ports().unwrap();
    assert_eq!(list.len(), 1);
    assert!(radios.opened().is_empty());
}
