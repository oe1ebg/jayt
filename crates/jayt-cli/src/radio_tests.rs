//! Unit tier for the radio subcommands (SPEC R22): argument parsing, gating, output files and exit codes, with the
//! scripted transport selected by the test-only `--test-transcript` option (which exists only in test builds). The
//! scripts are written here; no conformance data is read.

use std::path::{Path, PathBuf};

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
    for args in [&["identify"][..], &["read", "-o", "x"]] {
        let (code, _, err) = run_args(args);
        assert_eq!(code, NOT_IMPLEMENTED, "{args:?}");
        assert!(err.contains("--port"), "{err}");
    }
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
fn read_checks_its_arguments_before_connecting() {
    let dir = scratch("read-args");
    let t = vanishing(&dir);
    let base = ["read", "--port", "FAKE", "--test-transcript", s(&t)];
    // no -o with an image plan
    let (code, _, err) = run_args(&base);
    assert_eq!(code, NOT_IMPLEMENTED);
    assert!(err.contains("-o FILE"), "{err}");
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
fn read_never_writes_inside_a_repository_or_over_a_file() {
    let dir = scratch("read-out");
    let t = vanishing(&dir);
    // a directory that is a git working tree
    let repo = dir.join("work");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    std::fs::create_dir_all(repo.join("sub")).unwrap();
    for target in [repo.join("a.img"), repo.join("sub/a.img")] {
        let (code, _, err) = run_args(&[
            "read",
            "--port",
            "FAKE",
            "-o",
            s(&target),
            "--test-transcript",
            s(&t),
        ]);
        assert_eq!(code, REFUSED, "{err}");
        assert!(err.contains("git working tree"), "{err}");
        assert!(!target.exists());
    }
    let (code, _, _) = run_args(&[
        "read",
        "--port",
        "FAKE",
        "--plan",
        "none",
        "--capture",
        s(&repo.join("c.json")),
        "--test-transcript",
        s(&t),
    ]);
    assert_eq!(code, REFUSED);
    // an existing file is never overwritten
    let existing = dir.join("old.img");
    std::fs::write(&existing, b"keep").unwrap();
    let (code, _, err) = run_args(&[
        "read",
        "--port",
        "FAKE",
        "-o",
        s(&existing),
        "--test-transcript",
        s(&t),
    ]);
    assert_eq!(code, FAILED);
    assert!(err.contains("already exists"), "{err}");
    assert_eq!(std::fs::read(&existing).unwrap(), b"keep");
    // a read that fails writes no image
    let fresh = dir.join("new.img");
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
fn the_repository_test_looks_at_ancestors_only_that_exist() {
    let dir = scratch("repo-test");
    assert!(!crate::radio_cmds::inside_repository(
        &dir.join("a/b/c.img")
    ));
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    assert!(crate::radio_cmds::inside_repository(&dir.join("a/b/c.img")));
    // a .git file (a worktree) counts as well
    let other = scratch("repo-test-file");
    std::fs::write(other.join(".git"), b"gitdir: x").unwrap();
    assert!(crate::radio_cmds::inside_repository(&other.join("x.img")));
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
fn write_is_declared_and_refuses() {
    for args in [
        &["write"][..],
        &[
            "write",
            "--port",
            "p",
            "--live",
            "--backup-dir",
            "/tmp/x",
            "file.img",
        ],
    ] {
        let (code, out, err) = run_args(args);
        assert_eq!(code, REFUSED, "{args:?}");
        assert!(out.is_empty());
        assert!(err.contains("live writes are not enabled"), "{err}");
    }
    let (code, out, _) = run_args(&["--json", "write", "--live"]);
    assert_eq!(code, REFUSED);
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(
        (v["status"].as_str(), v["reason"].as_str()),
        (Some("refused"), Some("writes_not_enabled"))
    );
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
