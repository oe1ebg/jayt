//! Unit tier for the radio subcommands (SPEC R22): argument parsing, gating, output files and exit codes, with the
//! scripted transport selected by the test-only `--test-transcript` option (which exists only in test builds). The
//! scripts are written here; no conformance data is read.

use std::path::{Path, PathBuf};

use jayt_serial::{Link, Radio};
use serde_json::{json, Value};

use super::{run, FAILED, NOT_IMPLEMENTED, OK, REFUSED};

fn run_args(args: &[&str]) -> (u8, String, String) {
    let args: Vec<String> = std::iter::once("jayt")
        .chain(args.iter().copied())
        .map(String::from)
        .collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(&args, &mut out, &mut err);
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jayt-cli-radio-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn script(dir: &Path, name: &str, radio: &str, events: Value) -> PathBuf {
    let doc = json!({"radio": radio, "path": "read", "opt_ins": [], "events": events});
    let p = dir.join(name);
    std::fs::write(&p, doc.to_string()).unwrap();
    p
}

/// The radio goes away right after `ID;`.
fn vanishing(dir: &Path) -> PathBuf {
    script(
        dir,
        "vanish.json",
        "ftx1",
        json!([
            {"dir": "h2r", "label": "ID", "hex": "49 44 3b"},
            {"dir": "r2h", "label": "gone", "event": "disconnect"}
        ]),
    )
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

#[test]
fn live_commands_need_an_explicit_port() {
    let (code, _, err) = run_args(&["read", "-o", "x"]);
    assert_eq!(code, NOT_IMPLEMENTED);
    assert!(err.contains("--port"), "{err}");
}

#[test]
fn flags_that_do_not_exist_are_usage_errors() {
    for args in [
        &["read", "--port", "p", "-o", "x", "--opt-in", "link_change"][..],
        &["read", "--port", "p", "-o", "x", "--opt-in", "rt_extra"],
        &["read", "--port", "p", "-o", "x", "--radio", "ft991"],
        &["read", "--port", "p", "-o", "x", "--plan", "all"],
        &["read", "--port", "p", "-o", "x", "--live"],
        &["identify", "--port", "p", "--live"],
    ] {
        let (code, out, _) = run_args(args);
        assert_eq!(code, NOT_IMPLEMENTED, "{args:?}");
        assert!(out.is_empty());
    }
}

#[test]
fn identify_reports_a_radio_that_goes_away() {
    let dir = scratch("identify");
    let t = vanishing(&dir);
    let (code, out, err) = run_args(&["identify", "--port", "FAKE", "--test-transcript", s(&t)]);
    assert_eq!(code, FAILED);
    assert!(err.contains("aborted (disconnect)"), "{err}");
    assert!(out.is_empty());
    let (code, out, _) = run_args(&[
        "--json",
        "identify",
        "--port",
        "FAKE",
        "--test-transcript",
        s(&t),
    ]);
    assert_eq!(code, FAILED);
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(v["command"], "identify");
    assert_eq!(v["radio"], "ftx1");
    assert_eq!(v["status"], "aborted");
    assert_eq!(v["reason"], "disconnect");
    assert_eq!(v["frames"], 2);
}

#[test]
fn identify_writes_a_capture_that_decodes() {
    let dir = scratch("capture");
    let t = vanishing(&dir);
    let cap = dir.join("session.json");
    let (code, _, _) = run_args(&[
        "identify",
        "--port",
        "FAKE",
        "--capture",
        s(&cap),
        "--test-transcript",
        s(&t),
    ]);
    assert_eq!(code, FAILED);
    let doc: Value = serde_json::from_slice(&std::fs::read(&cap).unwrap()).unwrap();
    assert_eq!(doc["scenario"], "capture");
    assert_eq!(doc["outcome"]["reason"], "disconnect");
    assert!(doc["events"][0]["t_ms"].is_number());
    // the same command again refuses to overwrite the capture, before touching the port
    let (code, _, err) = run_args(&[
        "identify",
        "--port",
        "FAKE",
        "--capture",
        s(&cap),
        "--test-transcript",
        s(&t),
    ]);
    assert_eq!(code, FAILED);
    assert!(err.contains("already exists"), "{err}");
    // and the capture decodes: the one host frame is admitted by the read allowlist
    let (code, out, err) = run_args(&["capture", "decode", s(&cap)]);
    assert_eq!(code, OK, "{err}");
    assert!(out.contains("ftx1 radio, read path"), "{out}");
    assert!(out.contains("gate: admitted by R"), "{out}");
    assert!(out.contains("(disconnect)"), "{out}");
    assert!(out.contains("t="), "{out}");
}

#[test]
fn baud_is_checked_against_the_rates_of_the_spec() {
    let dir = scratch("baud");
    let t = vanishing(&dir);
    for baud in ["1234", "fast"] {
        let (code, _, err) = run_args(&[
            "identify",
            "--port",
            "FAKE",
            "--baud",
            baud,
            "--test-transcript",
            s(&t),
        ]);
        assert_eq!(code, NOT_IMPLEMENTED, "{baud}");
        assert!(err.contains("--baud") || err.contains("baud"), "{err}");
    }
    for baud in ["auto", "9600"] {
        let (code, _, _) = run_args(&[
            "identify",
            "--port",
            "FAKE",
            "--baud",
            baud,
            "--test-transcript",
            s(&t),
        ]);
        assert_ne!(code, NOT_IMPLEMENTED, "{baud}");
    }
}

#[test]
fn an_ft3185_read_tells_the_operator_what_the_spec_says_and_an_ftx1_read_does_not() {
    let dir = scratch("operator-hint");
    let hint = jayt_core::spec::spec()
        .unwrap()
        .operator_hints("ft3185", "jayt_read")[0]
        .to_owned();
    assert!(hint.contains("push the knob"), "{hint}");
    let ft = script(&dir, "ft.json", "ft3185", json!([]));
    let out = dir.join("ft.img");
    let (_, _, err) = run_args(&[
        "read",
        "--port",
        "FAKE",
        "--radio",
        "ft3185",
        "-o",
        s(&out),
        "--test-transcript",
        s(&ft),
    ]);
    assert!(err.contains(&hint), "{err}");
    let x = vanishing(&dir);
    let out = dir.join("x.img");
    let (_, _, err) = run_args(&[
        "read",
        "--port",
        "FAKE",
        "-o",
        s(&out),
        "--test-transcript",
        s(&x),
    ]);
    assert!(!err.contains(&hint), "{err}");
}

#[test]
fn read_checks_its_arguments_before_connecting() {
    let dir = scratch("read-args");
    let t = vanishing(&dir);
    let base = ["read", "--port", "FAKE", "--test-transcript", s(&t)];
    // no -o with an image plan: the image would go to stdout, which must not be a terminal, nor mixed with --json
    let mut args = base.to_vec();
    args.push("--test-stdout-terminal");
    let (code, out, err) = run_args(&args);
    assert_eq!(code, NOT_IMPLEMENTED);
    assert!(out.is_empty());
    assert!(err.contains("terminal") && err.contains("-o FILE"), "{err}");
    let mut args = base.to_vec();
    args.insert(0, "--json");
    let (code, out, err) = run_args(&args);
    assert_eq!(code, NOT_IMPLEMENTED);
    assert!(out.is_empty());
    assert!(err.contains("--json") && err.contains("-o FILE"), "{err}");
    // the FT-3185 clone receive has no plan, no baud
    let out = dir.join("x.img");
    for extra in [
        &["--plan", "rt"][..],
        &["--baud", "auto"],
        &["--ex", "01-01-01"],
    ] {
        let mut args = vec!["read", "--port", "FAKE", "--radio", "ft3185", "-o", s(&out)];
        args.extend_from_slice(extra);
        args.extend_from_slice(&["--test-transcript", s(&t)]);
        let (code, _, err) = run_args(&args);
        assert_eq!(code, NOT_IMPLEMENTED, "{extra:?}: {err}");
    }
    // an EX key that is none
    let (code, _, err) = run_args(&[
        "read",
        "--port",
        "FAKE",
        "--plan",
        "none",
        "--ex",
        "bogus",
        "--test-transcript",
        s(&t),
    ]);
    assert_eq!(code, FAILED, "{err}");
    // a rate the radio does not offer
    let (code, _, _) = run_args(&[
        "read",
        "--port",
        "FAKE",
        "-o",
        s(&out),
        "--baud",
        "300",
        "--test-transcript",
        s(&t),
    ]);
    assert_eq!(code, NOT_IMPLEMENTED);
    assert!(!out.exists());
}

#[test]
fn read_writes_anywhere_but_over_a_file_without_force() {
    let dir = scratch("read-out");
    let t = vanishing(&dir);
    // a directory that is a git working tree is no obstacle: the capture of a failed read is written there
    let repo = dir.join("work");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(repo.join("sub")).unwrap();
    let cap = repo.join("sub/c.json");
    let run_capture = |extra: &[&str]| {
        let mut args = vec![
            "read",
            "--port",
            "FAKE",
            "--plan",
            "none",
            "--capture",
            s(&cap),
            "--test-transcript",
            s(&t),
        ];
        args.extend_from_slice(extra);
        run_args(&args)
    };
    let (code, _, err) = run_capture(&[]);
    assert_eq!(code, FAILED, "{err}");
    assert!(err.contains("disconnect"), "{err}");
    assert!(!err.contains("git"), "{err}");
    let first = std::fs::read(&cap).unwrap();
    // an existing capture is refused before the port is touched ...
    std::fs::write(&cap, b"keep").unwrap();
    let (code, _, err) = run_capture(&[]);
    assert_eq!(code, FAILED);
    assert!(
        err.contains("already exists") && err.contains("--force"),
        "{err}"
    );
    assert_eq!(std::fs::read(&cap).unwrap(), b"keep");
    // ... and replaced with --force
    let (code, _, err) = run_capture(&["--force"]);
    assert_eq!(code, FAILED, "{err}");
    assert_eq!(std::fs::read(&cap).unwrap().len(), first.len());
    assert_ne!(std::fs::read(&cap).unwrap(), b"keep");
    // an existing image file is refused unless --force; a read that fails writes no image either way
    let existing = dir.join("old.img");
    std::fs::write(&existing, b"keep").unwrap();
    let image_args = |force: bool| {
        let mut args = vec![
            "read",
            "--port",
            "FAKE",
            "-o",
            s(&existing),
            "--test-transcript",
            s(&t),
        ];
        if force {
            args.push("--force");
        }
        run_args(&args)
    };
    let (code, _, err) = image_args(false);
    assert_eq!(code, FAILED);
    assert!(
        err.contains("already exists") && err.contains("--force"),
        "{err}"
    );
    assert_eq!(std::fs::read(&existing).unwrap(), b"keep");
    let (code, _, _) = image_args(true);
    assert_eq!(code, FAILED);
    assert_eq!(std::fs::read(&existing).unwrap(), b"keep"); // the read failed: nothing replaced
    let fresh = repo.join("new.img");
    let (code, _, _) = run_args(&[
        "read",
        "--port",
        "FAKE",
        "-o",
        s(&fresh),
        "--test-transcript",
        s(&t),
    ]);
    assert_eq!(code, FAILED);
    assert!(!fresh.exists());
}

#[test]
fn progress_goes_to_stderr_plain_or_as_one_line_and_never_into_json() {
    let dir = scratch("progress");
    let t = vanishing(&dir);
    let base = [
        "read",
        "--port",
        "FAKE",
        "--plan",
        "none",
        "--progress",
        "--test-transcript",
        s(&t),
    ];
    // not a terminal: plain lines
    let (code, out, err) = run_args(&base);
    assert_eq!(code, FAILED);
    assert!(err.contains("identify: 0/1 steps (0%)\n"), "{err:?}");
    assert!(!err.contains('\r'));
    assert!(!out.contains("identify: 0/1"), "{out}");
    // a terminal: one updating line, cleared before the messages
    let mut args = base.to_vec();
    args.push("--test-stderr-terminal");
    let (_, _, err) = run_args(&args);
    assert!(err.contains("\r\x1b[Kidentify: 0/1 steps (0%)"), "{err:?}");
    assert!(err.contains("\x1b[K"), "{err:?}");
    // without --progress nothing extra
    let (_, _, err) = run_args(&[
        "read",
        "--port",
        "FAKE",
        "--plan",
        "none",
        "--test-transcript",
        s(&t),
    ]);
    assert!(!err.contains("identify: 0/1"), "{err}");
    // --json: stdout is the one JSON value, the progress is on stderr
    let mut args = vec!["--json"];
    args.extend_from_slice(&base);
    let (_, out, err) = run_args(&args);
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(v["status"], "aborted");
    assert!(err.contains("identify: 0/1 steps"), "{err}");
}

#[test]
fn identify_capture_needs_force_to_replace_a_file() {
    let dir = scratch("identify-force");
    let t = vanishing(&dir);
    let cap = dir.join("c.json");
    std::fs::write(&cap, b"keep").unwrap();
    let args = |force: bool| {
        let mut a = vec![
            "identify",
            "--port",
            "FAKE",
            "--capture",
            s(&cap),
            "--test-transcript",
            s(&t),
        ];
        if force {
            a.push("--force");
        }
        run_args(&a)
    };
    let (code, _, err) = args(false);
    assert_eq!(code, FAILED);
    assert!(err.contains("--force"), "{err}");
    assert_eq!(std::fs::read(&cap).unwrap(), b"keep");
    args(true);
    assert_ne!(std::fs::read(&cap).unwrap(), b"keep");
    // --force without --capture is a usage error
    let (code, _, _) = run_args(&["identify", "--port", "FAKE", "--force"]);
    assert_eq!(code, NOT_IMPLEMENTED);
}

#[test]
fn a_clone_receive_that_hears_nothing_times_out_without_waiting() {
    let dir = scratch("clone");
    let t = script(&dir, "empty.json", "ft3185", json!([]));
    let out = dir.join("c.img");
    let started = std::time::Instant::now();
    let (code, _, err) = run_args(&[
        "read",
        "--port",
        "FAKE",
        "--radio",
        "ft3185",
        "-o",
        s(&out),
        "--test-transcript",
        s(&t),
    ]);
    assert_eq!(code, FAILED);
    assert!(err.contains("aborted (timeout)"), "{err}");
    assert!(!out.exists());
    assert!(
        started.elapsed().as_secs() < 30,
        "the 300 s wait is virtual"
    );
}

#[test]
fn plan_none_needs_no_output_file() {
    let dir = scratch("plan-none");
    let t = vanishing(&dir);
    let (code, _, err) = run_args(&[
        "read",
        "--port",
        "FAKE",
        "--plan",
        "none",
        "--opt-in",
        "cat_settings",
        "--opt-in",
        "p105",
        "--test-transcript",
        s(&t),
    ]);
    assert_eq!(code, FAILED, "{err}");
    assert!(err.contains("disconnect"));
}

#[test]
fn ports_lists_without_opening_anything() {
    let (code, out, err) = run_args(&["ports"]);
    assert_eq!(code, OK, "{err}");
    let _ = out;
    let (code, out, _) = run_args(&["--json", "ports"]);
    assert_eq!(code, OK);
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert!(v["ports"].is_array());
}

#[test]
fn capture_decode_reports_verdicts_and_problems() {
    let dir = scratch("decode");
    // a read-path capture that holds a frame the gate must refuse
    let p = script(
        &dir,
        "bad.json",
        "ftx1",
        json!([
            {"dir": "h2r", "label": "ID", "entry": "R1", "hex": "49 44 3b"},
            {"dir": "r2h", "label": "answer", "hex": "49 44 30 38 34 30 3b"},
            {"dir": "h2r", "label": "set", "hex": "46 41 31 3b"},
            {"dir": "h2r", "label": "long", "hex": "00 01 02 03 04 05 06 07 08 09 0a 0b 0c 0d 0e 0f 10 11 12 13 14 15 16 17 18 19"}
        ]),
    );
    let (code, out, err) = run_args(&["capture", "decode", s(&p)]);
    assert_eq!(code, FAILED);
    assert!(out.contains("gate: admitted by R1"), "{out}");
    assert!(out.contains("gate: REFUSED"), "{out}");
    assert!(out.contains("(26 bytes)"), "{out}");
    assert!(
        err.contains("refused or admitted under another entry"),
        "{err}"
    );
    let (code, out, _) = run_args(&["--json", "capture", "decode", s(&p)]);
    assert_eq!(code, FAILED);
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(v["frames"].as_array().unwrap().len(), 4);
    assert_eq!(v["frames"][2]["gate"]["verdict"], "refused");
    assert_eq!(v["refused_or_mismatched"], 2);

    // a clean one, with a note-worthy FT-3185 write whose target is not available
    let q = dir.join("write.json");
    std::fs::write(
        &q,
        json!({"radio": "ft3185", "path": "write", "opt_ins": [], "events": [
            {"dir": "r2h", "label": "x", "hex": "00"}]})
        .to_string(),
    )
    .unwrap();
    let (code, out, _) = run_args(&["capture", "decode", s(&q)]);
    assert_eq!(code, OK);
    assert!(
        out.contains("note: the clone target image is not available"),
        "{out}"
    );
    assert!(out.contains("opt-ins: none"));
}

#[test]
fn capture_decode_failures() {
    let dir = scratch("decode-fail");
    let (code, _, err) = run_args(&["capture", "decode", s(&dir.join("missing"))]);
    assert_eq!(code, FAILED);
    assert!(!err.is_empty());
    let pcap = dir.join("t.pcap");
    std::fs::write(&pcap, [0xd4, 0xc3, 0xb2, 0xa1, 0, 0]).unwrap();
    let (code, _, err) = run_args(&["capture", "decode", s(&pcap)]);
    assert_eq!(code, NOT_IMPLEMENTED);
    assert!(err.contains("pcap"), "{err}");
    let junk = dir.join("junk.json");
    std::fs::write(&junk, b"{ not json").unwrap();
    assert_eq!(run_args(&["capture", "decode", s(&junk)]).0, FAILED);
    let odd = script(&dir, "odd.json", "ftx1", json!([]));
    let mut d: Value = serde_json::from_slice(&std::fs::read(&odd).unwrap()).unwrap();
    d["path"] = json!("operate");
    std::fs::write(&odd, d.to_string()).unwrap();
    assert_eq!(run_args(&["capture", "decode", s(&odd)]).0, FAILED);
}

#[test]
fn a_gate_refusal_exits_4_and_names_the_gate() {
    use jayt_core::protocol::gate::{Path as GatePath, Refused};
    use jayt_core::protocol::session::{Details, Failed, Failure, Refuse};
    use jayt_serial::capture::{Capture, Meta};
    use jayt_serial::driver::End;
    use jayt_serial::live::Run;
    use jayt_serial::Radio;

    let run = Run {
        radio: Radio::Ftx1,
        end: End::Failed(Box::new(Failed {
            failure: Failure::Refused {
                reason: Refuse::NotAdmitted,
                gate: Some(Refused::NoEntry(GatePath::Read)),
            },
            details: Details::default(),
        })),
        capture: Capture::new(),
        meta: Meta {
            radio: "ftx1".into(),
            sequence: "jayt_read".into(),
            path: "read".into(),
            opt_ins: vec![],
            args: json!({}),
        },
    };
    assert_eq!(crate::radio_cmds::exit_code(&run), REFUSED);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = crate::radio_cmds::report(&run, "read", false, &mut out, &mut err);
    assert_eq!(code, REFUSED);
    let err = String::from_utf8(err).unwrap();
    assert!(
        err.contains("refused (not_admitted)") && err.contains("gate: no read path entry"),
        "{err}"
    );
    let o = run.outcome();
    assert_eq!(o.details["gate"], "no read path entry admits this frame");
}

#[test]
fn a_release_build_has_no_test_option() {
    // in this (test) build the option parses; tests/no_test_hook.rs proves it is absent from the real binary
    let (code, _, _) = run_args(&["--test-transcript", "x", "ports"]);
    assert_eq!(code, OK);
}

// ---- ports and identify without --port ----------------------------------------------------------------------------

/// The identity reads of an FTX-1 that answers (made-up firmware numbers).
fn identity_events() -> Value {
    let pairs = [
        ("49 44 3b", "49 44 30 38 34 30 3b"),
        ("56 45 30 3b", "56 45 30 30 31 31 33 3b"),
        ("56 45 31 3b", "56 45 31 30 31 31 30 3b"),
        ("56 45 32 3b", "56 45 32 30 31 30 36 3b"),
        ("56 45 33 3b", "56 45 33 30 31 31 30 3b"),
        ("56 45 34 3b", "56 45 34 30 31 31 34 3b"),
        ("56 45 35 3b", "3f 3b"),
        ("41 32 73 3b", "41 32 23 64 6b 53 5b 57 70 23 23 20 3b"),
        ("41 31 72 3b", "41 31 92 93 89 85 a5 3b"),
    ];
    let mut ev = Vec::new();
    for (h, r) in pairs {
        ev.push(json!({"dir": "h2r", "label": "request", "hex": h}));
        ev.push(json!({"dir": "r2h", "label": "answer", "hex": r}));
    }
    Value::Array(ev)
}

fn answering(dir: &Path) -> PathBuf {
    script(dir, "answers.json", "ftx1", identity_events())
}

/// The identity of a unit whose VE4 answer is `ve4` (`None`: VE4 says nothing).
fn variant_script(dir: &Path, name: &str, ve4: Option<&str>) -> PathBuf {
    let mut ev = identity_events().as_array().unwrap().clone();
    // events 10 and 11 are VE4 and its answer
    match ve4 {
        Some(hex) => ev[11] = json!({"dir": "r2h", "label": "answer", "hex": hex}),
        None => {
            ev.remove(11);
        }
    }
    script(dir, name, "ftx1", Value::Array(ev))
}

/// The radio hears every identity read and says nothing: the machine still ends as completed, with no ID.
fn silent(dir: &Path) -> PathBuf {
    script(
        dir,
        "silent.json",
        "ftx1",
        json!([
            {"dir": "h2r", "label": "ID", "hex": "49 44 3b"},
            {"dir": "h2r", "label": "VE0", "hex": "56 45 30 3b"},
            {"dir": "h2r", "label": "VE1", "hex": "56 45 31 3b"},
            {"dir": "h2r", "label": "VE2", "hex": "56 45 32 3b"},
            {"dir": "h2r", "label": "VE3", "hex": "56 45 33 3b"},
            {"dir": "h2r", "label": "VE4", "hex": "56 45 34 3b"},
            {"dir": "h2r", "label": "VE5", "hex": "56 45 35 3b"},
            {"dir": "h2r", "label": "A2", "hex": "41 32 73 3b"},
            {"dir": "h2r", "label": "A1", "hex": "41 31 72 3b"}
        ]),
    )
}

/// The radio answers `ID;` as another radio.
fn other_radio(dir: &Path) -> PathBuf {
    script(
        dir,
        "other.json",
        "ftx1",
        json!([
            {"dir": "h2r", "label": "ID", "hex": "49 44 3b"},
            {"dir": "r2h", "label": "ID answer", "hex": "49 44 30 38 34 31 3b"}
        ]),
    )
}

fn ports_file(dir: &Path, ports: Value) -> PathBuf {
    let p = dir.join("ports.json");
    std::fs::write(&p, ports.to_string()).unwrap();
    p
}

fn cp2105(name: &str, interface: Option<u8>, transcript: Option<&Path>) -> Value {
    let mut v = json!({
        "name": name, "vid": "10c4", "pid": "ea70",
        "manufacturer": "Silicon Labs", "product": "CP2105 Dual USB to UART Bridge"
    });
    if let Some(i) = interface {
        v["interface"] = json!(i);
    }
    if let Some(t) = transcript {
        v["transcript"] = json!(s(t));
    }
    v
}

#[test]
fn ports_offers_only_candidates_and_all_explains_the_rest() {
    let dir = scratch("ports");
    let list = ports_file(
        &dir,
        json!([
            cp2105("/dev/cu.A", Some(0), None),
            cp2105("/dev/cu.B", Some(1), None),
            cp2105("/dev/cu.C", None, None),
            {"name": "/dev/cu.hri", "vid": "26aa", "pid": "0030"},
            {"name": "/dev/cu.clone", "vid": "26aa", "pid": "002d", "interface": 0},
            {"name": "/dev/cu.Bluetooth-Incoming-Port"},
            {"name": "/dev/tty.A", "vid": "10c4", "pid": "ea70", "interface": 0}
        ]),
    );
    let (code, out, err) = run_args(&["ports", "--test-ports", s(&list)]);
    assert_eq!(code, OK, "{err}");
    assert!(
        out.contains("/dev/cu.A  FTX-1 CAT-1 Enhanced, programming port  (Silicon Labs CP2105 Dual USB to UART Bridge, 10c4:ea70)"),
        "{out}"
    );
    assert!(out.contains("/dev/cu.C  FTX-1, CAT-1 or CAT-2"), "{out}");
    assert!(out.contains("note: the USB interface is unknown"), "{out}");
    assert!(
        out.contains("/dev/cu.clone  FT-3185 clone"),
        "the FT-3185 port is offered: {out}"
    );
    for hidden in ["/dev/cu.B", "/dev/cu.hri", "Bluetooth", "/dev/tty.A"] {
        assert!(!out.contains(hidden), "{hidden} must not be offered: {out}");
    }
    assert!(out.contains("3 other port(s) not shown"), "{out}");

    let (code, out, _) = run_args(&["ports", "--all", "--test-ports", s(&list)]);
    assert_eq!(code, OK);
    assert!(out.contains("/dev/cu.B  [not_programming]"), "{out}");
    assert!(
        out.contains("CAT-2 Standard, which is not a programming port"),
        "{out}"
    );
    assert!(out.contains("/dev/cu.hri  [other]"), "{out}");
    assert!(out.contains("belongs to no supported radio"), "{out}");
    assert!(out.contains("/dev/cu.A  [candidate]"), "{out}");
    assert!(out.contains("/dev/cu.C  [interface_unknown]"), "{out}");
    assert!(
        !out.contains("/dev/tty.A"),
        "the tty twin is dropped: {out}"
    );
}

#[test]
fn ports_json_carries_the_class_of_every_port() {
    let dir = scratch("ports-json");
    let list = ports_file(
        &dir,
        json!([
            cp2105("COM3", Some(0), None),
            cp2105("COM4", Some(1), None),
            {"name": "COM1"}
        ]),
    );
    let (code, out, _) = run_args(&["--json", "ports", "--test-ports", s(&list)]);
    assert_eq!(code, OK);
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    let ports = v["ports"].as_array().unwrap();
    let class = |n: &str| {
        ports
            .iter()
            .find(|p| p["name"] == n)
            .map(|p| p["class"].as_str().unwrap().to_owned())
    };
    assert_eq!(class("COM3").as_deref(), Some("candidate"));
    assert_eq!(class("COM4").as_deref(), Some("not_programming"));
    assert_eq!(class("COM1").as_deref(), Some("other"));
    let com3 = &ports[0];
    assert_eq!(
        (
            com3["offered"].clone(),
            com3["role"].clone(),
            com3["interface"].clone()
        ),
        (json!(true), json!("CAT-1 Enhanced"), json!(0))
    );
    assert_eq!(ports[1]["offered"], false);
    assert!(ports[1]["reason"].as_str().unwrap().contains("CAT-2"));
}

#[test]
fn ports_says_so_when_nothing_can_work() {
    let dir = scratch("ports-none");
    let list = ports_file(
        &dir,
        json!([cp2105("COM4", Some(1), None), {"name": "COM1"}]),
    );
    let (code, out, _) = run_args(&["ports", "--test-ports", s(&list)]);
    assert_eq!(code, OK);
    assert!(
        out.contains("no serial port can be a radio's programming port"),
        "{out}"
    );
    assert!(
        out.contains("--all") && out.contains("cable") && out.contains("driver"),
        "{out}"
    );
    let empty = ports_file(&dir, json!([]));
    let (_, out, _) = run_args(&["ports", "--all", "--test-ports", s(&empty)]);
    assert!(out.contains("no serial ports"), "{out}");
}

#[test]
fn identify_probes_candidates_only_and_never_opens_the_others() {
    let dir = scratch("identify-all");
    let (yes, no, wrong) = (answering(&dir), silent(&dir), other_radio(&dir));
    // the ports without a transcript must stay closed: opening one is an error of the test backend
    let list = ports_file(
        &dir,
        json!([
            cp2105("/dev/cu.cat1", Some(0), Some(&yes)),
            cp2105("/dev/cu.cat2", Some(1), None),
            cp2105("/dev/cu.quiet", None, Some(&no)),
            {"name": "/dev/cu.wrong", "vid": "10c4", "pid": "ea70", "interface": 0, "transcript": s(&wrong)},
            {"name": "/dev/cu.other", "vid": "0403", "pid": "6001"},
            {"name": "/dev/cu.clone", "vid": "26aa", "pid": "002d"}
        ]),
    );
    let (code, out, err) = run_args(&["identify", "--test-ports", s(&list)]);
    assert_eq!(code, OK, "{err}");
    assert!(err.is_empty() && !out.contains("TEST-ONLY"), "{err}{out}");
    assert!(
        out.contains("FTX-1 (Optima) — firmware V01-13 — /dev/cu.cat1\n    FTX-1 CAT-1 Enhanced, programming port\n    ID 0840, model AH084M, variant optima, VE0=0113"),
        "{out}"
    );
    assert!(
        out.contains("read it with: jayt read --port /dev/cu.cat1 -o <file>"),
        "{out}"
    );
    assert!(
        out.contains("/dev/cu.quiet") && out.contains("no answer"),
        "{out}"
    );
    assert!(
        out.contains("not an FTX-1 (it answered ID with 0841)"),
        "{out}"
    );
    assert!(
        out.contains("not probed")
            && out.contains("clone mode")
            && out.contains("jayt read --radio ft3185 --port /dev/cu.clone"),
        "{out}"
    );
    for never in ["/dev/cu.cat2", "/dev/cu.other"] {
        assert!(!out.contains(never), "{never} listed: {out}");
    }

    let (code, out, _) = run_args(&["--json", "identify", "--test-ports", s(&list)]);
    assert_eq!(code, OK);
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(v["identified"], 1);
    let probes = v["probes"].as_array().unwrap();
    let status = |n: &str| {
        probes
            .iter()
            .find(|p| p["port"] == n)
            .map(|p| p["status"].as_str().unwrap().to_owned())
    };
    assert_eq!(status("/dev/cu.cat1").as_deref(), Some("identified"));
    assert_eq!(status("/dev/cu.quiet").as_deref(), Some("no_radio"));
    assert_eq!(status("/dev/cu.wrong").as_deref(), Some("no_radio"));
    assert_eq!(status("/dev/cu.clone").as_deref(), Some("not_probed"));
    assert_eq!(status("/dev/cu.cat2"), None);
    assert_eq!(probes[0]["details"]["model"], "AH084M");
    assert_eq!(
        probes[0]["display"],
        "FTX-1 (Optima) — firmware V01-13 — /dev/cu.cat1"
    );
    assert!(probes[0]["read_command"]
        .as_str()
        .unwrap()
        .starts_with("jayt read --port"));
}

#[test]
fn identify_without_a_radio_exits_1_and_hints() {
    let dir = scratch("identify-none");
    let no = silent(&dir);
    let list = ports_file(&dir, json!([cp2105("COM3", Some(0), Some(&no))]));
    let (code, out, _) = run_args(&["identify", "--test-ports", s(&list)]);
    assert_eq!(code, FAILED);
    assert!(out.contains("no answer"), "{out}");
    let list = ports_file(&dir, json!([cp2105("COM4", Some(1), None)]));
    let (code, out, _) = run_args(&["identify", "--test-ports", s(&list)]);
    assert_eq!(code, FAILED);
    assert!(
        out.contains("no serial port can be a radio's programming port"),
        "{out}"
    );
    assert!(out.contains("--all"), "{out}");
    let (code, out, _) = run_args(&["--json", "identify", "--test-ports", s(&list)]);
    assert_eq!(code, FAILED);
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(v["probes"], json!([]));
}

#[test]
fn identify_probing_takes_the_baud_flag_and_refuses_capture_without_a_port() {
    let dir = scratch("identify-flags");
    let no = silent(&dir);
    let list = ports_file(&dir, json!([cp2105("COM3", Some(0), Some(&no))]));
    let (code, _, err) = run_args(&["identify", "--baud", "1234", "--test-ports", s(&list)]);
    assert_eq!(code, NOT_IMPLEMENTED);
    assert!(err.contains("baud"), "{err}");
    let (code, _, err) = run_args(&["identify", "--capture", "x.json", "--test-ports", s(&list)]);
    assert_eq!(code, NOT_IMPLEMENTED);
    assert!(err.contains("--port"), "{err}");
}

#[test]
fn a_port_that_cannot_be_opened_is_reported_and_probing_goes_on() {
    use jayt_serial::{classify, PortInfo};
    let info = |name: &str, i: u8| PortInfo {
        name: name.to_owned(),
        kind: "usb",
        vid: Some(0x10c4),
        pid: Some(0xea70),
        manufacturer: None,
        product: None,
        interface: Some(i),
        radios: vec![],
    };
    let links: Vec<Link> = Radio::ALL
        .into_iter()
        .map(|r| Link::for_radio(r).unwrap())
        .collect();
    let ports = classify(
        vec![info("busy", 0), info("cat2", 1), info("free", 0)],
        &links,
    );
    let mut opened = Vec::new();
    let probes = crate::radio_cmds::probe_ports(&ports, &mut |name| {
        opened.push(name.to_owned());
        Err(jayt_serial::live::LiveError::Request("busy".into()))
    });
    assert_eq!(opened, ["busy", "free"], "CAT-2 is never opened");
    assert_eq!(probes.len(), 2);
    assert!(probes
        .iter()
        .all(|p| matches!(p.result, crate::radio_cmds::ProbeResult::CouldNotOpen(_))));
}

#[test]
fn a_port_name_with_a_space_is_quoted_in_the_read_command() {
    let dir = scratch("identify-quote");
    let yes = answering(&dir);
    let list = ports_file(&dir, json!([cp2105("COM 3", Some(0), Some(&yes))]));
    let (code, out, _) = run_args(&["identify", "--test-ports", s(&list)]);
    assert_eq!(code, OK);
    assert!(
        out.contains("jayt read --port \"COM 3\" -o <file>"),
        "{out}"
    );
}

#[test]
fn a_broken_test_port_list_is_reported() {
    let dir = scratch("ports-broken");
    let (code, _, err) = run_args(&["ports", "--test-ports", s(&dir.join("missing.json"))]);
    assert_eq!(code, FAILED);
    assert!(err.contains("--test-ports"), "{err}");
    for bad in ["{}", "[{}]", "nonsense"] {
        let p = dir.join("bad.json");
        std::fs::write(&p, bad).unwrap();
        let (code, _, err) = run_args(&["ports", "--test-ports", s(&p)]);
        assert_eq!(code, FAILED, "{bad}");
        assert!(err.contains("--test-ports"), "{err}");
    }
}

#[test]
fn the_first_line_names_the_radio_variant_firmware_and_port() {
    let dir = scratch("display");
    let cases = [
        (answering(&dir), "FTX-1 (Optima) — firmware V01-13 — P"),
        (
            variant_script(&dir, "field.json", Some("3f 3b")),
            "FTX-1 (Field) — firmware V01-13 — P",
        ),
        (
            variant_script(&dir, "unknown.json", None),
            "FTX-1 (variant unknown) — firmware V01-13 — P",
        ),
    ];
    for (t, line) in cases {
        // with --port: the line leads, the raw answers stay below it
        let (code, out, err) = run_args(&["identify", "--port", "P", "--test-transcript", s(&t)]);
        assert_eq!(code, OK, "{err}");
        assert!(
            out.starts_with(&format!("{line}\nidentify: completed\n")),
            "{out}"
        );
        assert!(out.contains("  id: 0840"), "{out}");
        let (_, out, _) = run_args(&[
            "--json",
            "identify",
            "--port",
            "P",
            "--test-transcript",
            s(&t),
        ]);
        let v: Value = serde_json::from_str(out.trim()).unwrap();
        assert_eq!(v["display"], line);
        assert_eq!(v["details"]["id"], "0840");
        // without --port
        let list = ports_file(&dir, json!([cp2105("P", Some(0), Some(&t))]));
        let (code, out, err) = run_args(&["identify", "--test-ports", s(&list)]);
        assert_eq!(code, OK, "{err}");
        assert!(
            out.starts_with(&format!("{line}\n    FTX-1 CAT-1 Enhanced")),
            "{out}"
        );
    }
}

#[test]
fn a_silent_radio_has_no_display_line() {
    let dir = scratch("display-none");
    let t = silent(&dir);
    let (_, out, _) = run_args(&[
        "--json",
        "identify",
        "--port",
        "P",
        "--test-transcript",
        s(&t),
    ]);
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(v["display"], Value::Null);
    let (_, out, _) = run_args(&["identify", "--port", "P", "--test-transcript", s(&t)]);
    assert!(out.starts_with("identify: completed"), "{out}");
}

/// A write transcript of the FT-3185 whose host sends one clone data frame (4 zero bytes at 0x0100) and, optionally, one
/// whose data differs from a target of zeros. The file carries no target image.
fn clone_write_script(dir: &Path, wrong: bool) -> PathBuf {
    let mut events =
        vec![json!({"dir": "h2r", "label": "data", "hex": "52 07 01 00 00 00 00 00 5a"})];
    if wrong {
        events.push(json!({"dir": "h2r", "label": "data", "hex": "52 07 01 00 01 00 00 00 5b"}));
    }
    let doc = json!({"radio": "ft3185", "path": "write", "opt_ins": [], "events": events});
    let p = dir.join(if wrong {
        "clone-wrong.json"
    } else {
        "clone.json"
    });
    std::fs::write(&p, doc.to_string()).unwrap();
    p
}

fn clone_target(dir: &Path) -> PathBuf {
    let mut b = vec![0u8; 6356];
    b[..6].copy_from_slice(b"AH087N");
    let p = dir.join("target.bin");
    std::fs::write(&p, b).unwrap();
    p
}

#[test]
fn capture_decode_of_a_clone_write_needs_the_target_to_judge_data_frames() {
    let dir = scratch("decode-target");
    let t = clone_write_script(&dir, false);
    // without the target: not refused, said plainly, and no problem
    let (code, out, err) = run_args(&["capture", "decode", s(&t)]);
    assert_eq!(code, OK, "{err}");
    assert!(
        out.contains("gate: not checkable without --target"),
        "{out}"
    );
    assert!(!out.contains("REFUSED"), "{out}");
    let (code, out, _) = run_args(&["--json", "capture", "decode", s(&t)]);
    assert_eq!(code, OK);
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(v["frames"][0]["gate"]["verdict"], "not_checkable");
    assert_eq!(v["refused_or_mismatched"], 0);
    // with the target: admitted; a frame that differs from it is refused
    let target = clone_target(&dir);
    let (code, out, err) = run_args(&["capture", "decode", s(&t), "--target", s(&target)]);
    assert_eq!(code, OK, "{err}");
    assert!(out.contains("gate: admitted by W2"), "{out}");
    let wrong = clone_write_script(&dir, true);
    let (code, out, _) = run_args(&["capture", "decode", s(&wrong), "--target", s(&target)]);
    assert_eq!(code, FAILED);
    assert!(
        out.contains("gate: admitted by W2") && out.contains("gate: REFUSED"),
        "{out}"
    );
    // a target that is not an FT-3185 image is refused before anything is decoded
    let junk = dir.join("junk.bin");
    std::fs::write(&junk, b"nothing").unwrap();
    let (code, _, err) = run_args(&["capture", "decode", s(&t), "--target", s(&junk)]);
    assert_eq!(code, NOT_IMPLEMENTED);
    assert!(err.contains("--target"), "{err}");
    let (code, _, err) = run_args(&["capture", "decode", s(&t), "--target", s(&dir.join("none"))]);
    assert_eq!(code, NOT_IMPLEMENTED);
    assert!(err.contains("--target"), "{err}");
}
