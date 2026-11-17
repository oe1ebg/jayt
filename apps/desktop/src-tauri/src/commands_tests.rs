//! More unit tests of the command layer: the failing port list, the trait defaults, the serial radio's refusal of a bad
//! request, and the refusals of the scripted radio when a port has no radio. No port is ever opened: the serial radio is
//! only given requests that `Request::validate` refuses, on a port name that does not exist, and every test radio here
//! answers nothing.
use jayt_core::ports::PortInfo;
use jayt_serial::{Link, ScriptedTransport};

use super::*;

/// A port list that cannot be read; nothing else is ever asked of it.
struct NoPortList;

impl Radios for NoPortList {
    fn ports(&self) -> Result<Vec<ClassifiedPort>, String> {
        Err("permission denied".to_owned())
    }

    fn run(
        &self,
        _request: &Request,
        _port: &str,
        _progress: &mut dyn FnMut(&Progress),
    ) -> Result<Run, LiveError> {
        Err(LiveError::Request("TEST-ONLY: nothing may run".to_owned()))
    }
}

/// A request that `Request::validate` refuses (the FT-3185 clone receive takes no opt-in), so no port is opened.
fn refused_request() -> Request {
    Request::Read(ReadRequest {
        radio: Radio::Ft3185,
        baud: BaudMode::Default,
        plan: ReadPlan::Rt,
        ex_keys: vec![],
        opt_ins: ["p105".to_owned()].into_iter().collect(),
    })
}

fn one_port() -> Vec<PortInfo> {
    let l = Link::for_radio(Radio::Ftx1).unwrap();
    let prog = l.ports.iter().find(|p| p.programming).unwrap();
    vec![PortInfo {
        name: "/dev/cu.synthetic1".to_owned(),
        kind: "usb",
        vid: Some(l.vid),
        pid: Some(l.pid),
        manufacturer: None,
        product: None,
        interface: prog.usb_interface,
        radios: vec![],
    }]
}

fn identify_request() -> Request {
    Request::Identify {
        baud: BaudMode::Default,
    }
}

#[test]
fn a_port_list_that_cannot_be_read_is_a_plain_error_in_every_command() {
    let s = Service::new(Box::new(NoPortList));
    let e = s.list_ports().unwrap_err();
    assert!(
        matches!(&e, CommandError::Ports(m) if m == "permission denied"),
        "{e}"
    );
    assert!(e.to_string().contains("could not be listed"));
    let e = s
        .identify(
            &IdentifyArgs {
                port: "/dev/cu.synthetic1".to_owned(),
            },
            &mut |_| {},
        )
        .unwrap_err();
    assert!(matches!(e, CommandError::Ports(_)), "{e}");
    let args = ReadArgs {
        port: "/dev/cu.synthetic1".to_owned(),
        radio: "ftx1".to_owned(),
        plan: Some("none".to_owned()),
        ex_keys: vec![],
        baud: Some(BaudArg::Rate(38400)),
        opt_ins: vec![],
        capture: false,
    };
    let e = s.read(&args, &mut |_| {}).unwrap_err();
    assert!(matches!(e, CommandError::Ports(_)), "{e}");
    // the busy flag was released by every one of them
    assert!(s.begin().is_ok());
}

#[test]
fn the_default_of_writes_enabled_is_the_answer_of_the_comms_library() {
    for radio in [Radio::Ftx1, Radio::Ft3185] {
        assert_eq!(
            NoPortList.writes_enabled(radio),
            jayt_core::protocol::live_writes_allowed(Some(radio))
        );
    }
}

#[test]
fn the_serial_radio_refuses_a_bad_request_before_it_opens_a_port() {
    let mut progress = |_: &Progress| {};
    let e = SerialRadios
        .run(&refused_request(), "/dev/jayt-no-such-port", &mut progress)
        .err()
        .expect("a refused request is an error");
    assert!(!e.to_string().is_empty());
    let mut backup = |_: &Backup| Ok(());
    let e = SerialRadios
        .run_write(
            &refused_request(),
            "/dev/jayt-no-such-port",
            &mut backup,
            &mut progress,
        )
        .err()
        .expect("a refused request is an error");
    assert!(!e.to_string().is_empty());
}

#[test]
fn a_scripted_port_without_a_radio_fails_the_test_that_opens_it() {
    let mut progress = |_: &Progress| {};
    let mut backup = |_: &Backup| Ok(());
    let radios = ScriptedRadios::new(one_port(), |_| None);
    assert!(radios.writes_enabled(Radio::Ftx1) && radios.writes_enabled(Radio::Ft3185));
    assert_eq!(radios.ports().unwrap().len(), 1);
    let e = radios
        .run(&identify_request(), "/dev/cu.synthetic1", &mut progress)
        .err()
        .unwrap();
    assert!(e.to_string().contains("TEST-ONLY"), "{e}");
    // a write without a recording plays the transport of `new`
    let e = radios
        .run_write(
            &identify_request(),
            "/dev/cu.synthetic1",
            &mut backup,
            &mut progress,
        )
        .err()
        .unwrap();
    assert!(e.to_string().contains("TEST-ONLY"), "{e}");
    // and with a recording that has nothing for the port
    let radios = ScriptedRadios::new(one_port(), |_| Some(ScriptedTransport::new(vec![])))
        .with_write_transcript(|_| None);
    let e = radios
        .run_write(
            &identify_request(),
            "/dev/cu.synthetic1",
            &mut backup,
            &mut progress,
        )
        .err()
        .unwrap();
    assert!(e.to_string().contains("TEST-ONLY"), "{e}");
    // every attempt was recorded
    assert_eq!(radios.opened(), ["/dev/cu.synthetic1"]);
}

#[test]
fn a_silent_scripted_radio_answers_a_write_request_without_a_recording() {
    // a write request that the machine refuses is an error or an outcome; either way nothing is sent to a real port
    let radios = ScriptedRadios::new(one_port(), |_| Some(ScriptedTransport::new(vec![])));
    let mut progress = |_: &Progress| {};
    let mut backup = |_: &Backup| Ok(());
    let _ = radios.run_write(
        &identify_request(),
        "/dev/cu.synthetic1",
        &mut backup,
        &mut progress,
    );
    assert_eq!(radios.opened().len(), 1);
}

#[test]
fn baud_words_and_rates_have_their_own_error_texts() {
    let e = BaudArg::Word("fast".to_owned()).mode().unwrap_err();
    assert!(e.to_string().contains("fast"), "{e}");
    assert_eq!(BaudArg::Rate(9600).mode().unwrap(), BaudMode::Fixed(9600));
    assert_eq!(
        BaudArg::Word("auto".to_owned()).mode().unwrap(),
        BaudMode::Auto
    );
}

#[test]
fn a_refusal_of_the_write_flow_shows_its_message() {
    let e = CommandError::Refused {
        reason: "synthetic",
        message: "nothing was sent".to_owned(),
    };
    assert_eq!(e.to_string(), "nothing was sent");
    let live: CommandError = LiveError::Request("bad".to_owned()).into();
    assert!(matches!(live, CommandError::Live(_)));
}
