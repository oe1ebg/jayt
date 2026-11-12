//! CLI end to end for the radio commands (SPEC R22 integration tier): the built `jayt` binary, with the scripted
//! transport selected by the test-only `--test-transcript` option, runs every read transcript of
//! `conformance/protocol/`; `capture decode` lists every transcript with the gate's verdicts.
//!
//! The option exists only in builds with the `integration` feature (see `no_test_hook.rs` for the proof that the normal
//! binary lacks it).
#![cfg(feature = "integration")]

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;
use sha2::{Digest, Sha256};

fn conformance() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance")
}

fn jayt(args: &[&str]) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_jayt"))
        .args(args)
        .output()
        .expect("run jayt");
    (
        o.status.code().expect("exit code"),
        String::from_utf8(o.stdout).unwrap(),
        String::from_utf8(o.stderr).unwrap(),
    )
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jayt-cli-radio-it-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn sha256(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

fn transcripts() -> Vec<(String, PathBuf, Value)> {
    let dir = conformance().join("protocol");
    let mut v: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().ends_with(".transcript.json"))
        .map(|p| {
            let doc: Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            (name, p, doc)
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

#[test]
fn every_read_transcript_runs_through_the_read_command() {
    let mut ran = 0;
    for (name, path, doc) in transcripts() {
        // the read path only; the transcript that asks for p105 without its opt-in cannot be expressed by flags
        if doc["path"] != "read" || name == "ftx1_read_p105_gated.transcript.json" {
            continue;
        }
        let dir = scratch(&name);
        let image = dir.join("image.bin");
        let capture = dir.join("capture.json");
        let args = &doc["host"]["args"];
        let mut cli: Vec<String> = vec![
            "--json".into(),
            "read".into(),
            "--port".into(),
            "FAKE".into(),
        ];
        let mut has_image = true;
        if doc["radio"] == "ft3185" {
            cli.extend(["--radio".into(), "ft3185".into()]);
        } else {
            let plan = args["plan"].as_str().unwrap_or("rt");
            cli.extend(["--plan".into(), plan.into()]);
            has_image = plan != "none";
            if args["baud"] == "auto" {
                cli.extend(["--baud".into(), "auto".into()]);
            }
            for o in doc["opt_ins"].as_array().unwrap() {
                cli.extend(["--opt-in".into(), o.as_str().unwrap().into()]);
            }
            for k in args["ex_keys"].as_array().into_iter().flatten() {
                cli.extend(["--ex".into(), k.as_str().unwrap().into()]);
            }
        }
        if has_image {
            cli.extend(["-o".into(), image.to_str().unwrap().into()]);
        }
        cli.extend([
            "--capture".into(),
            capture.to_str().unwrap().into(),
            "--test-transcript".into(),
            path.to_str().unwrap().into(),
        ]);
        let refs: Vec<&str> = cli.iter().map(String::as_str).collect();
        let (code, out, err) = jayt(&refs);
        let want = match doc["outcome"]["status"].as_str().unwrap() {
            "completed" => 0,
            "refused" => 4,
            _ => 1,
        };
        assert_eq!(code, want, "{name}: {err}\n{out}");
        let v: Value =
            serde_json::from_str(out.trim()).unwrap_or_else(|e| panic!("{name}: {e}: {out}"));
        assert_eq!(v["status"], doc["outcome"]["status"], "{name}");
        assert_eq!(v["reason"], doc["outcome"]["reason"], "{name}");
        let mut want_details = doc["outcome"]["details"].clone();
        want_details.as_object_mut().unwrap().remove("gate");
        assert_eq!(v["details"], want_details, "{name}");
        match doc["outcome"]["image_sha256"].as_str() {
            Some(sha) if has_image => {
                assert_eq!(sha256(&std::fs::read(&image).unwrap()), sha, "{name}");
                assert_eq!(v["image"]["sha256"], sha, "{name}");
                assert!(v["image"]["container"]
                    .as_str()
                    .unwrap()
                    .contains("raw radio image"));
                assert!(
                    v["image"]["format"].is_string(),
                    "{name}: detect names the format"
                );
            }
            _ => assert!(
                !image.exists(),
                "{name}: no image on a failed or imageless read"
            ),
        }
        // the capture holds every frame, and decodes with every host frame admitted
        let (dcode, dout, derr) = jayt(&["--json", "capture", "decode", capture.to_str().unwrap()]);
        assert_eq!(dcode, 0, "{name}: {derr}");
        let d: Value = serde_json::from_str(dout.trim()).unwrap();
        assert_eq!(d["refused_or_mismatched"], 0, "{name}");
        assert_eq!(
            d["frames"].as_array().unwrap().len() as u64,
            v["frames"].as_u64().unwrap(),
            "{name}"
        );
        let cap: Value = serde_json::from_slice(&std::fs::read(&capture).unwrap()).unwrap();
        let recorded_h2r = doc["frames_sha256"]["h2r"].as_str().unwrap();
        assert_eq!(cap["frames_sha256"]["h2r"], recorded_h2r, "{name}");
        ran += 1;
    }
    assert_eq!(ran, 14, "the read corpus");
}

fn jayt_raw(args: &[&str]) -> (i32, Vec<u8>, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_jayt"))
        .args(args)
        .output()
        .expect("run jayt");
    (
        o.status.code().expect("exit code"),
        o.stdout,
        String::from_utf8(o.stderr).unwrap(),
    )
}

/// The image on stdout (piped, so not a terminal) is byte-identical to the file `-o` writes, for every read transcript
/// with an image; the human messages go to stderr then, and a failed read leaves stdout empty.
#[test]
fn the_image_on_stdout_equals_the_file_of_dash_o() {
    let mut compared = 0;
    for (name, path, doc) in transcripts() {
        if doc["path"] != "read" || name == "ftx1_read_p105_gated.transcript.json" {
            continue;
        }
        let mut base: Vec<String> = vec!["read".into(), "--port".into(), "FAKE".into()];
        if doc["radio"] == "ft3185" {
            base.extend(["--radio".into(), "ft3185".into()]);
        } else {
            let plan = doc["host"]["args"]["plan"].as_str().unwrap_or("rt");
            if plan == "none" {
                continue;
            }
            base.extend(["--plan".into(), plan.into()]);
            for o in doc["opt_ins"].as_array().unwrap() {
                base.extend(["--opt-in".into(), o.as_str().unwrap().into()]);
            }
            for k in doc["host"]["args"]["ex_keys"]
                .as_array()
                .into_iter()
                .flatten()
            {
                base.extend(["--ex".into(), k.as_str().unwrap().into()]);
            }
            if doc["host"]["args"]["baud"] == "auto" {
                base.extend(["--baud".into(), "auto".into()]);
            }
        }
        base.extend(["--test-transcript".into(), path.to_str().unwrap().into()]);
        let dir = scratch(&format!("stdout-{name}"));
        let file = dir.join("image.bin");
        let mut with_file = base.clone();
        with_file.extend(["-o".into(), file.to_str().unwrap().into()]);
        let refs: Vec<&str> = with_file.iter().map(String::as_str).collect();
        let (code_file, out_file, _) = jayt_raw(&refs);
        let refs: Vec<&str> = base.iter().map(String::as_str).collect();
        let (code, out, err) = jayt_raw(&refs);
        assert_eq!(code, code_file, "{name}");
        if file.exists() {
            assert_eq!(out, std::fs::read(&file).unwrap(), "{name}");
            assert!(
                String::from_utf8_lossy(&out_file).contains("written:"),
                "{name}"
            );
            assert!(err.contains("read: completed"), "{name}: {err}");
            assert!(err.contains("written: stdout"), "{name}: {err}");
            compared += 1;
        } else {
            assert!(out.is_empty(), "{name}: stdout holds only the image");
            assert!(err.contains("jayt read"), "{name}: {err}");
        }
    }
    assert!(compared >= 2, "{compared} transcripts compared");
}

/// The FT-3185 read says on stderr what the person at the radio does (the words of the protocol dictionary); the image
/// on stdout is untouched, and an FTX-1 read says nothing of the kind.
#[test]
fn an_ft3185_read_prints_the_operator_hint_on_stderr() {
    let hint = jayt_core::spec::spec()
        .unwrap()
        .operator_hints("ft3185", "jayt_read")[0]
        .to_owned();
    let t = conformance().join("protocol/ft3185_read_ok.transcript.json");
    let (code, image, err) = jayt_raw(&[
        "read",
        "--port",
        "FAKE",
        "--radio",
        "ft3185",
        "--test-transcript",
        t.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{err}");
    assert!(err.contains(&hint), "{err}");
    assert!(!image.is_empty() && !String::from_utf8_lossy(&image).contains("push the knob"));
    let t = conformance().join("protocol/ftx1_read_ok.transcript.json");
    let (code, _, err) = jayt_raw(&[
        "read",
        "--port",
        "FAKE",
        "--test-transcript",
        t.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{err}");
    assert!(!err.contains(&hint), "{err}");
}

/// `--progress` shows the phases on stderr and changes nothing else: the image on stdout is byte-identical.
#[test]
fn progress_shows_the_phases_and_leaves_the_image_alone() {
    for (name, extra, phases) in [
        ("ft3185_read_ok", vec!["--radio", "ft3185"], vec!["clone: "]),
        (
            "ftx1_read_ok",
            vec![],
            vec![
                "identify: 0/1 steps",
                "identify: 1/1 steps",
                "read: 126/126 blocks (100%)",
            ],
        ),
    ] {
        let t = conformance().join(format!("protocol/{name}.transcript.json"));
        let mut args = vec!["read", "--port", "FAKE"];
        args.extend(&extra);
        args.extend(["--test-transcript", t.to_str().unwrap()]);
        let (code_plain, plain, plain_err) = jayt_raw(&args);
        assert_eq!(code_plain, 0, "{name}: {plain_err}");
        assert!(!plain_err.contains("steps"), "{name}: {plain_err}");
        let mut with = args.clone();
        with.push("--progress");
        let (code, image, err) = jayt_raw(&with);
        assert_eq!(code, 0, "{name}: {err}");
        assert_eq!(image, plain, "{name}: the image is unchanged");
        assert!(!image.is_empty());
        for ph in phases {
            assert!(err.contains(ph), "{name}: {ph} not in {err}");
        }
        assert!(
            !err.contains('\r'),
            "{name}: plain lines when stderr is not a terminal"
        );
        // a terminal: carriage returns and a cleared line
        let mut term = with.clone();
        term.push("--test-stderr-terminal");
        let (_, image, err) = jayt_raw(&term);
        assert_eq!(image, plain);
        assert!(err.contains('\r') && err.contains("\x1b[K"), "{name}");
        // --json with -o: stdout is only the JSON
        let dir = scratch(&format!("progress-{name}"));
        let file = dir.join("i.bin");
        let mut js = vec!["--json"];
        js.extend(&with);
        js.extend(["-o", file.to_str().unwrap()]);
        let (code, out, err) = jayt_raw(&js);
        assert_eq!(code, 0, "{err}");
        let v: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(v["status"], "completed");
        assert!(err.contains("100%"), "{err}");
        assert_eq!(std::fs::read(&file).unwrap(), plain);
    }
}

#[test]
fn stdout_refuses_a_terminal_and_json_and_files_are_replaced_only_with_force() {
    let t = conformance().join("protocol/ft3185_read_ok.transcript.json");
    let t = t.to_str().unwrap();
    let (code, out, err) = jayt_raw(&[
        "read",
        "--port",
        "FAKE",
        "--radio",
        "ft3185",
        "--test-stdout-terminal",
        "--test-transcript",
        t,
    ]);
    assert_eq!(code, 2);
    assert!(out.is_empty());
    assert!(err.contains("terminal"), "{err}");
    let (code, out, err) = jayt_raw(&[
        "--json",
        "read",
        "--port",
        "FAKE",
        "--radio",
        "ft3185",
        "--test-transcript",
        t,
    ]);
    assert_eq!(code, 2);
    assert!(out.is_empty());
    assert!(err.contains("--json"), "{err}");
    // -o on a terminal is fine, and --json with -o too
    let dir = scratch("force");
    let file = dir.join("clone.img");
    let f = file.to_str().unwrap();
    let args = |extra: &[&str]| {
        let mut a = vec![
            "read",
            "--port",
            "FAKE",
            "--radio",
            "ft3185",
            "-o",
            f,
            "--test-stdout-terminal",
            "--test-transcript",
            t,
        ];
        a.extend_from_slice(extra);
        jayt_raw(&a)
    };
    let (code, _, err) = args(&[]);
    assert_eq!(code, 0, "{err}");
    let image = std::fs::read(&file).unwrap();
    // inside a git working tree nothing is refused
    let repo = dir.join("repo");
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    let in_repo = repo.join("clone.img");
    let (code, _, err) = jayt_raw(&[
        "read",
        "--port",
        "FAKE",
        "--radio",
        "ft3185",
        "-o",
        in_repo.to_str().unwrap(),
        "--test-transcript",
        t,
    ]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(std::fs::read(&in_repo).unwrap(), image);
    // an existing file is refused (exit 1) without --force, replaced with it
    std::fs::write(&file, b"old").unwrap();
    let (code, _, err) = args(&[]);
    assert_eq!(code, 1);
    assert!(err.contains("--force"), "{err}");
    assert_eq!(std::fs::read(&file).unwrap(), b"old");
    let (code, _, err) = args(&["--force"]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(std::fs::read(&file).unwrap(), image);
    // captures: the same rule
    let cap = dir.join("cap.json");
    std::fs::write(&cap, b"old").unwrap();
    let c = cap.to_str().unwrap();
    std::fs::remove_file(&file).unwrap();
    let (code, _, err) = args(&["--capture", c]);
    assert_eq!(code, 1);
    assert!(err.contains("capture") && err.contains("--force"), "{err}");
    assert_eq!(std::fs::read(&cap).unwrap(), b"old");
    let (code, _, err) = args(&["--capture", c, "--force"]);
    assert_eq!(code, 0, "{err}");
    let doc: Value = serde_json::from_slice(&std::fs::read(&cap).unwrap()).unwrap();
    assert_eq!(doc["outcome"]["status"], "completed");
}

#[test]
fn read_in_human_words_says_which_file_it_wrote() {
    let t = conformance().join("protocol/ft3185_read_ok.transcript.json");
    let dir = scratch("human");
    let out_file = dir.join("clone.img");
    let (code, out, err) = jayt(&[
        "read",
        "--port",
        "FAKE",
        "--radio",
        "ft3185",
        "-o",
        out_file.to_str().unwrap(),
        "--test-transcript",
        t.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("read: completed"), "{out}");
    assert!(
        out.contains("raw radio image assembled from the clone transfer"),
        "{out}"
    );
    assert!(out.contains("jayt detect: ft3185_image"), "{out}");
    assert!(out.contains(out_file.to_str().unwrap()), "{out}");
}

#[test]
fn identify_runs_the_identity_reads_of_a_recorded_session() {
    let t = conformance().join("protocol/ftx1_read_ok.transcript.json");
    let (code, out, err) = jayt(&[
        "--json",
        "identify",
        "--port",
        "FAKE",
        "--test-transcript",
        t.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{err}");
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(v["status"], "completed");
    assert_eq!(v["details"]["id"], "0840");
    assert_eq!(v["details"]["model"], "AH084M");
    assert!(v.get("image").is_none());
}

#[test]
fn capture_decode_lists_every_transcript_with_the_gate_verdicts() {
    let mut n = 0;
    for (name, path, doc) in transcripts() {
        let (code, out, err) = jayt(&["--json", "capture", "decode", path.to_str().unwrap()]);
        assert_eq!(code, 0, "{name}: {err}");
        let v: Value = serde_json::from_str(out.trim()).unwrap();
        let frames = v["frames"].as_array().unwrap();
        assert_eq!(
            frames.len(),
            doc["events"].as_array().unwrap().len(),
            "{name}"
        );
        for (f, e) in frames.iter().zip(doc["events"].as_array().unwrap()) {
            if e["dir"] == "h2r" {
                assert_eq!(f["gate"]["verdict"], "admitted", "{name}: {f}");
                assert_eq!(f["gate"]["entry"], e["entry"], "{name}: {f}");
            } else {
                assert!(f.get("gate").is_none(), "{name}");
            }
        }
        assert_eq!(v["refused_or_mismatched"], 0, "{name}");
        // the human form prints the same events
        let (code, out, _) = jayt(&["capture", "decode", path.to_str().unwrap()]);
        assert_eq!(code, 0, "{name}");
        let any_host = doc["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["dir"] == "h2r");
        assert_eq!(out.contains("gate: admitted by"), any_host, "{name}");
        n += 1;
    }
    assert_eq!(n, 35);
}

#[test]
fn ports_runs_in_the_built_binary() {
    let (code, out, err) = jayt(&["--json", "ports"]);
    assert_eq!(code, 0, "{err}");
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert!(v["ports"].is_array());
}

#[test]
fn ports_and_identify_offer_only_programming_ports_in_the_built_binary() {
    let dir = scratch("ports-fake");
    let t = |n: &str| conformance().join("protocol").join(n);
    let (ok, wrong) = (
        t("ftx1_read_ok.transcript.json"),
        t("ftx1_read_wrong_radio.transcript.json"),
    );
    let cp = |name: &str, interface: Option<u8>, script: Option<&Path>| {
        let mut v = serde_json::json!({"name": name, "vid": "10c4", "pid": "ea70"});
        if let Some(i) = interface {
            v["interface"] = serde_json::json!(i);
        }
        if let Some(p) = script {
            v["transcript"] = serde_json::json!(p.to_str().unwrap());
        }
        v
    };
    let list = serde_json::json!([
        cp("/dev/cu.cat1", Some(0), Some(&ok)),
        cp("/dev/tty.cat1", Some(0), None),
        cp("/dev/cu.cat2", Some(1), None),
        cp("/dev/cu.unknown", None, Some(&wrong)),
        {"name": "/dev/cu.hri", "vid": "26aa", "pid": "0030"},
        {"name": "/dev/cu.clone", "vid": "26aa", "pid": "002d"}
    ]);
    let file = dir.join("ports.json");
    std::fs::write(&file, list.to_string()).unwrap();
    let f = file.to_str().unwrap();

    let (code, out, err) = jayt(&["ports", "--test-ports", f]);
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("/dev/cu.cat1  FTX-1 CAT-1 Enhanced, programming port"),
        "{out}"
    );
    assert!(
        out.contains("/dev/cu.unknown") && out.contains("/dev/cu.clone"),
        "{out}"
    );
    assert!(
        !out.contains("cat2") && !out.contains("hri") && !out.contains("/dev/tty"),
        "{out}"
    );

    let (code, out, _) = jayt(&["--json", "ports", "--test-ports", f]);
    assert_eq!(code, 0);
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    let classes: Vec<_> = v["ports"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["name"].as_str().unwrap(), p["class"].as_str().unwrap()))
        .collect();
    assert_eq!(
        classes,
        [
            ("/dev/cu.cat1", "candidate"),
            ("/dev/cu.cat2", "not_programming"),
            ("/dev/cu.unknown", "interface_unknown"),
            ("/dev/cu.hri", "other"),
            ("/dev/cu.clone", "candidate"),
        ]
    );

    // identify: only the offered ports are opened (cat2 and hri have no script: opening them would fail loudly)
    let (code, out, err) = jayt(&["identify", "--test-ports", f]);
    assert_eq!(code, 0, "{err}{out}");
    assert!(err.is_empty() && !out.contains("TEST-ONLY"), "{err}{out}");
    assert!(
        out.contains("FTX-1 (Optima) — firmware V01-13 — /dev/cu.cat1"),
        "{out}"
    );
    assert!(
        out.contains("read it with: jayt read --port /dev/cu.cat1"),
        "{out}"
    );
    assert!(out.contains("not an FTX-1"), "{out}");
    assert!(
        out.contains("jayt read --radio ft3185 --port /dev/cu.clone"),
        "{out}"
    );
}

/// The conformance clone write, decoded as a capture that does not carry its target: the 203 data frames are "not
/// checkable" without `--target` (and the exit code stays 0), and with the target they are all admitted by W2.
#[test]
fn capture_decode_of_the_clone_write_with_and_without_target() {
    let src = conformance().join("protocol/ft3185_write_ok.transcript.json");
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&src).unwrap()).unwrap();
    doc["host"]["args"]
        .as_object_mut()
        .unwrap()
        .remove("target");
    for im in doc["images"].as_object_mut().unwrap().values_mut() {
        let abs = conformance().join(im["path"].as_str().unwrap());
        im["path"] = Value::String(abs.to_str().unwrap().to_owned());
    }
    let dir = scratch("decode-target");
    let file = dir.join("write.transcript.json");
    std::fs::write(&file, doc.to_string()).unwrap();
    let target = conformance().join("files/synthetic_ft3185_image_blocks.bin");
    let hosts = doc["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["dir"] == "h2r" && e["entry"] == "W2")
        .count();
    assert_eq!(hosts, 203);

    let (code, out, err) = jayt(&["--json", "capture", "decode", file.to_str().unwrap()]);
    assert_eq!(code, 0, "{err}");
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    let verdicts = |v: &Value, want: &str| {
        v["frames"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["gate"]["verdict"] == want)
            .count()
    };
    assert_eq!(verdicts(&v, "not_checkable"), 203);
    assert_eq!(verdicts(&v, "refused"), 0);
    let (code, out, _) = jayt(&["capture", "decode", file.to_str().unwrap()]);
    assert_eq!(code, 0);
    assert!(out.contains("not checkable without --target") && !out.contains("REFUSED"));

    let (code, out, err) = jayt(&[
        "--json",
        "capture",
        "decode",
        file.to_str().unwrap(),
        "--target",
        target.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{err}");
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(verdicts(&v, "not_checkable"), 0);
    assert_eq!(v["refused_or_mismatched"], 0);
    assert_eq!(
        v["frames"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["gate"]["entry"] == "W2")
            .count(),
        203
    );
}
