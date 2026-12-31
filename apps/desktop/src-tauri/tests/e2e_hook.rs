//! Integration tier (SPEC R22) of the end-to-end test hook (`src/e2e_hook.rs`): the service of the end-to-end build reads
//! through the conformance transcript `ftx1_read_ok`, refuses every live write with the usual message, opens no real port,
//! and the replacements of the dialogs hand out only what is inside `conformance/` or the application's scratch directory.
//!
//! Run with `cargo test -p jayt-desktop --features integration`.
#![cfg(feature = "integration")]

use std::path::Path;
use std::sync::Arc;

use jayt_core::protocol::session::{Backup, Progress};
use jayt_desktop_lib::commands::{
    CommandError, IdentifyArgs, Radios, ReadArgs, Service, WriteArgs, WritePlanArgs,
};
use jayt_desktop_lib::e2e_hook::{self, E2eRadios, FIXTURE, PORT};
use jayt_serial::live::{LiveError, Request, Run};
use jayt_serial::{ClassifiedPort, Radio};
use serde_json::Value;

/// The radios of the hook, shared so the test can ask which ports were opened. Every method is passed on, the write
/// answers included.
struct Shared(Arc<E2eRadios>);

impl Radios for Shared {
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

    fn writes_enabled(&self, radio: Radio) -> bool {
        self.0.writes_enabled(radio)
    }

    fn run_write(
        &self,
        request: &Request,
        port: &str,
        save_backup: &mut dyn FnMut(&Backup) -> Result<(), String>,
        progress: &mut dyn FnMut(&Progress),
    ) -> Result<Run, LiveError> {
        self.0.run_write(request, port, save_backup, progress)
    }
}

fn service() -> (Service, Arc<E2eRadios>) {
    let radios = Arc::new(E2eRadios::new().expect("the hook radios"));
    (Service::new(Box::new(Shared(radios.clone()))), radios)
}

fn read_args() -> ReadArgs {
    ReadArgs {
        port: PORT.into(),
        radio: "ftx1".into(),
        plan: None,
        ex_keys: vec![],
        baud: None,
        opt_ins: vec![],
        capture: false,
    }
}

fn fixture_bytes() -> Vec<u8> {
    std::fs::read(e2e_hook::fixture_path().unwrap()).unwrap()
}

#[test]
fn the_port_list_is_the_one_made_up_ftx1_port() {
    let (s, radios) = service();
    let list = s.list_ports().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["name"], PORT);
    assert_eq!(list[0]["offered"], true);
    assert!(radios.opened().is_empty(), "listing opens nothing");
}

#[test]
fn the_read_returns_the_data_of_the_transcript_and_opens_only_the_scripted_port() {
    let transcript: Value = serde_json::from_slice(
        &std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../conformance")
                .join(e2e_hook::TRANSCRIPT),
        )
        .unwrap(),
    )
    .unwrap();
    let (s, radios) = service();
    let out = s.read(&read_args(), &mut |_| {}).unwrap();
    assert_eq!(out.status, transcript["outcome"]["status"]);
    assert_eq!(
        out.reason.as_deref(),
        transcript["outcome"]["reason"].as_str()
    );
    if out.status == "completed" {
        assert!(out.image_base64.is_some() && out.image_bytes.unwrap_or(0) > 0);
        assert!(out.format.is_some());
    }
    assert!(out.frames > 0);
    assert_eq!(radios.opened(), [PORT]);
    // a port name the web view makes up is refused before anything is opened
    let mut other = read_args();
    other.port = "/dev/cu.real-radio".into();
    assert!(matches!(
        s.read(&other, &mut |_| {}),
        Err(CommandError::PortNotOffered(_))
    ));
    assert!(matches!(
        s.identify(
            &IdentifyArgs {
                port: "COM1".into()
            },
            &mut |_| {}
        ),
        Err(CommandError::PortNotOffered(_))
    ));
    assert_eq!(radios.opened(), [PORT]);
}

#[test]
fn the_write_flow_is_refused_with_the_usual_message_and_opens_nothing() {
    let (s, radios) = service();
    // the dry run is allowed and says that live writes are off for both radios
    for radio in [Radio::Ftx1, Radio::Ft3185] {
        assert!(!radios.writes_enabled(radio));
    }
    let plan = s
        .write_plan(
            &WritePlanArgs {
                port: PORT.into(),
                ..WritePlanArgs::default()
            },
            "synthetic_ftx1_image_basic.bin",
            fixture_bytes(),
        )
        .unwrap();
    assert_eq!(plan.status, "dry_run");
    assert!(!plan.live_writes_enabled);
    let backups = e2e_hook::scratch_dir().unwrap();
    s.set_backup_dir(&backups).unwrap();
    let e = s
        .write(
            &WriteArgs {
                plan_id: plan.plan_id.clone().expect("a plan id"),
                confirmation: plan.model.clone(),
            },
            &mut |_| {},
        )
        .unwrap_err();
    assert!(
        e.to_string()
            .contains("live writes are not enabled in this build"),
        "{e}"
    );
    assert!(radios.opened().is_empty(), "{:?}", radios.opened());
}

#[test]
fn the_dialogs_hand_out_the_fixture_and_a_scratch_directory_only() {
    let fixture = e2e_hook::fixture_path().unwrap();
    assert!(fixture.ends_with(Path::new(FIXTURE)));
    assert_eq!(
        jayt_core::detect(&fixture_bytes()).unwrap().format,
        "ftx1_image"
    );
    // the save target keeps the last component of the name and nothing else
    let scratch = e2e_hook::scratch_dir().unwrap();
    for (suggested, name) in [
        ("export.json", "export.json"),
        ("../../etc/passwd", "passwd"),
        ("C:\\Users\\x\\export.yaml", "export.yaml"),
        ("", "export"),
        ("..", "export"),
    ] {
        let target = e2e_hook::save_target(suggested).unwrap();
        assert_eq!(target, scratch.join(name), "{suggested:?}");
    }
}

#[test]
fn a_path_outside_conformance_is_rejected() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    for path in [
        manifest.join("Cargo.toml"),
        manifest.join("../../../conformance/../Cargo.toml"),
        manifest.join("../../../README.md"),
        std::env::temp_dir(),
    ] {
        let e = e2e_hook::restricted(&path);
        assert!(e.is_err(), "{} was accepted", path.display());
    }
    assert!(e2e_hook::restricted(&manifest.join("../../../conformance/MANIFEST.json")).is_ok());
    assert!(e2e_hook::restricted(&e2e_hook::fixture_path().unwrap()).is_ok());
    // a path that does not exist is an error, not a pass
    assert!(e2e_hook::restricted(&manifest.join("../../../conformance/no-such-file")).is_err());
}

/// The hook reaches no real port: its source names none of the functions that list, open or classify one.
#[test]
fn the_hook_source_calls_no_real_port_function() {
    let source =
        std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/e2e_hook.rs"))
            .unwrap();
    let code: String = source
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    for name in [
        "SerialRadios",
        "SerialTransport",
        "list_classified",
        "run_on_port",
        "available_ports",
        "serialport",
        "live_writes_allowed",
    ] {
        assert!(!code.contains(name), "e2e_hook.rs mentions {name}");
    }
}
