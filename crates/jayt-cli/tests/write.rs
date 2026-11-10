//! CLI end to end for `jayt write` (SPEC R11, R22 integration tier): the built `jayt` binary, with the scripted transport
//! selected by the test-only `--test-transcript` option, runs every write transcript of `conformance/protocol/`.
//!
//! For each transcript: the exit code, the outcome (status, reason, details), the frames sent (the host bytes of the
//! capture hash to the transcript's `frames_sha256.h2r`; the scripted radio fails any other frame), the backup file the
//! machine asked for (its bytes are the image the radio held) and the capture file. The dry run opens no port.
//!
//! The option exists only in builds with the `integration` feature (see `no_test_hook.rs` for the proof that the normal
//! binary lacks it, and that `jayt write --live` on a normal build opens no port).
#![cfg(feature = "integration")]

use std::path::{Path, PathBuf};
use std::process::Command;

use jayt_serial::transcript::Transcript;
use serde_json::{json, Value};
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
    let d = std::env::temp_dir().join(format!("jayt-cli-write-it-{}-{name}", std::process::id()));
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

fn write_transcripts() -> Vec<(String, PathBuf, Value)> {
    transcripts()
        .into_iter()
        .filter(|(n, _, d)| {
            d["path"] == "write" && (n.starts_with("ftx1_write_") || n.starts_with("ft3185_write_"))
        })
        .collect()
}

fn model(radio: &str) -> &'static str {
    if radio == "ft3185" {
        "FT-3185"
    } else {
        "FTX-1"
    }
}

/// The hash of the host bytes of a capture document, recomputed from its events.
fn host_digest(capture: &Value) -> String {
    let mut all = Vec::new();
    for e in capture["events"].as_array().unwrap() {
        if e["dir"] == "h2r" {
            if let Some(h) = e["hex"].as_str() {
                all.extend(
                    h.split_whitespace()
                        .map(|b| u8::from_str_radix(b, 16).unwrap()),
                );
            }
        }
    }
    sha256(&all)
}

fn backups_in(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "bin"))
        .collect();
    v.sort();
    v
}

fn read_ok_transcript() -> PathBuf {
    conformance().join("protocol/ft3185_read_ok.transcript.json")
}

#[test]
fn every_write_transcript_runs_through_the_write_command() {
    let mut ran = 0;
    for (name, path, doc) in write_transcripts() {
        let t = Transcript::from_file(&path, false).unwrap();
        let radio = doc["radio"].as_str().unwrap().to_owned();
        let dir = scratch(&name);
        let target = dir.join("target.bin");
        std::fs::write(&target, t.image_arg("target").unwrap()).unwrap();
        let backups = dir.join("backups");
        std::fs::create_dir_all(&backups).unwrap();
        let capture = dir.join("capture.json");
        let args = &doc["host"]["args"];
        let live = args["live"] == true;

        let mut cli: Vec<String> = vec![
            "--json".into(),
            "write".into(),
            target.to_str().unwrap().into(),
            "--port".into(),
            "FAKE".into(),
            "--capture".into(),
            capture.to_str().unwrap().into(),
            "--test-transcript".into(),
            path.to_str().unwrap().into(),
        ];
        if live {
            cli.extend(["--live".into(), "--confirm".into(), model(&radio).into()]);
        }
        if args.get("backup_dir").is_some() || radio == "ft3185" {
            cli.extend(["--backup-dir".into(), backups.to_str().unwrap().into()]);
        }
        if args["force"] == true {
            cli.push("--all-blocks".into());
        }
        for o in doc["opt_ins"].as_array().unwrap() {
            cli.extend(["--opt-in".into(), o.as_str().unwrap().into()]);
        }
        for (k, v) in args["ex_target"].as_object().into_iter().flatten() {
            cli.extend(["--ex".into(), format!("{k}={}", v.as_str().unwrap())]);
        }
        for f in args["cat_target"].as_array().into_iter().flatten() {
            cli.extend(["--cat".into(), f.as_str().unwrap().into()]);
        }
        if radio == "ft3185" {
            cli.extend([
                "--test-backup-transcript".into(),
                read_ok_transcript().to_str().unwrap().into(),
            ]);
        }
        let refs: Vec<&str> = cli.iter().map(String::as_str).collect();
        let (code, out, err) = jayt(&refs);

        // the image of this transcript carries another model code: the check refuses it before anything else happens
        if name == "ft3185_write_refused_model.transcript.json" {
            assert_eq!(code, 4, "{name}: {err}{out}");
            let v: Value = serde_json::from_str(out.trim()).unwrap();
            assert_eq!(v["reason"], "check_failed", "{name}");
            assert!(
                v["findings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|f| f["rule"] == "ft3185_image_model_code" && f["severity"] == "error"),
                "{name}: {out}"
            );
            assert!(
                backups_in(&backups).is_empty() && !capture.exists(),
                "{name}"
            );
            ran += 1;
            continue;
        }

        // the target of this transcript patches the head of QMB with a value the check calls an error (a notch
        // frequency out of range): R10 refuses it, and `write` has no way around that. The flow itself is covered by
        // the machine's own transcript replay (jayt-serial); the gate it exercises is checked in the dry run below.
        if name == "ftx1_write_rt_extra.transcript.json" {
            assert_eq!(code, 4, "{name}: {err}{out}");
            let v: Value = serde_json::from_str(out.trim()).unwrap();
            assert_eq!(v["reason"], "check_failed", "{name}");
            assert!(
                v["findings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|f| f["rule"] == "field_range" && f["severity"] == "error"),
                "{name}: {out}"
            );
            assert!(
                backups_in(&backups).is_empty() && !capture.exists(),
                "{name}"
            );
            ran += 1;
            continue;
        }

        let status = doc["outcome"]["status"].as_str().unwrap();
        let want_code = match status {
            "completed" | "dry_run" => 0,
            "written_different" => 3,
            "refused" => 4,
            _ => 1,
        };
        assert_eq!(code, want_code, "{name}: {err}\n{out}");
        let v: Value =
            serde_json::from_str(out.trim()).unwrap_or_else(|e| panic!("{name}: {e}: {out}"));
        assert_eq!(v["command"], "write", "{name}");
        assert_eq!(v["status"], doc["outcome"]["status"], "{name}");
        assert_eq!(v["reason"], doc["outcome"]["reason"], "{name}");
        if v.get("details").is_some() {
            let mut want = doc["outcome"]["details"].clone();
            want.as_object_mut().unwrap().remove("gate");
            assert_eq!(v["details"], want, "{name}");
        }

        // a refusal before the radio is touched leaves no capture; every other ending writes one
        if name == "ftx1_write_refused_backup_dir_missing.transcript.json" {
            assert!(!capture.exists(), "{name}");
            assert!(err.is_empty() || !err.contains("panicked"), "{name}");
        } else {
            let cap: Value = serde_json::from_slice(&std::fs::read(&capture).unwrap()).unwrap();
            let recorded = doc["frames_sha256"]["h2r"].as_str().unwrap();
            assert_eq!(cap["frames_sha256"]["h2r"], recorded, "{name}");
            assert_eq!(host_digest(&cap), recorded, "{name}: the frames sent");
            assert_eq!(cap["sequence"], "jayt_write", "{name}");
            assert_eq!(cap["path"], "write", "{name}");
            assert_eq!(cap["outcome"]["status"], status, "{name}");
            assert_eq!(
                v["frames"].as_u64().unwrap(),
                cap["events"].as_array().unwrap().len() as u64,
                "{name}"
            );
        }

        // the backup: a new file in the directory with the image the radio held, written before the first write frame
        let files = backups_in(&backups);
        if radio == "ftx1" {
            let reads_backup = t
                .events
                .iter()
                .any(|e| e.host && e.data.starts_with(b"A0R"));
            let base = &t.images[doc["radio_config"]["image"].as_str().unwrap()];
            if reads_backup {
                assert_eq!(files.len(), 1, "{name}");
                assert_eq!(&std::fs::read(&files[0]).unwrap(), base, "{name}");
                let file_name = files[0].file_name().unwrap().to_str().unwrap().to_owned();
                assert!(
                    file_name.starts_with("jayt-backup-ftx1-")
                        && file_name.ends_with(&format!("-{}.bin", &sha256(base)[..8])),
                    "{file_name}"
                );
                let side: Value = serde_json::from_slice(
                    &std::fs::read(format!("{}.json", files[0].display())).unwrap(),
                )
                .unwrap();
                assert_eq!(side["image_sha256"], sha256(base), "{name}");
                assert_eq!(side["identity"]["id"], "0840", "{name}");
                assert_eq!(side["ex"].as_object().unwrap().len(), 402, "{name}");
                assert_eq!(v["backup"], files[0].to_str().unwrap(), "{name}");
            } else {
                assert!(files.is_empty(), "{name}: no backup was asked for");
                assert!(v.get("backup").is_none_or(Value::is_null), "{name}");
            }
        } else {
            // the FT-3185 backup is the clone receive that precedes the write
            let read: Value =
                serde_json::from_slice(&std::fs::read(read_ok_transcript()).unwrap()).unwrap();
            let image = read["outcome"]["image_sha256"].as_str().unwrap();
            assert_eq!(files.len(), 1, "{name}");
            assert_eq!(sha256(&std::fs::read(&files[0]).unwrap()), image, "{name}");
            assert_eq!(
                sha256(&t.images["base"]),
                image,
                "{name}: the radio held the backup image"
            );
            assert!(files[0]
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("jayt-backup-ft3185-"));
        }
        ran += 1;
    }
    assert_eq!(ran, 20, "the write corpus (ftx1: 14, ft3185: 6)");
}

#[test]
fn the_dry_run_sends_no_frame_and_opens_no_port() {
    let path = conformance().join("protocol/ftx1_write_dry_run.transcript.json");
    let t = Transcript::from_file(&path, false).unwrap();
    let dir = scratch("dry-run");
    let target = dir.join("target.bin");
    std::fs::write(&target, t.image_arg("target").unwrap()).unwrap();
    // a made-up port list in which the named port has no radio behind it: opening it is an error the test looks for
    let ports = dir.join("ports.json");
    std::fs::write(&ports, json!([{"name": "FAKE"}]).to_string()).unwrap();
    let (code, out, err) = jayt(&[
        "--json",
        "write",
        target.to_str().unwrap(),
        "--port",
        "FAKE",
        "--ex",
        "01-01-01=+05",
        "--test-transcript",
        path.to_str().unwrap(),
        "--test-ports",
        ports.to_str().unwrap(),
    ]);
    assert_eq!(code, 0, "{err}{out}");
    assert!(!err.contains("TEST-ONLY"));
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    assert_eq!(v["status"], "dry_run");
    assert_eq!(v["frames"], 0);
    assert_eq!(v["details"], t.doc["outcome"]["details"]);
    assert!(v["ranges"].as_array().unwrap().len() >= 2);
    assert_eq!(v["target_sha256"], sha256(t.image_arg("target").unwrap()));
    // an opt-in opens more of the plan: rt_extra adds the two ranges only RT writes
    let blocks = |extra: &[&str]| {
        let mut a = vec!["--json", "write", target.to_str().unwrap()];
        a.extend_from_slice(extra);
        let (code, out, err) = jayt(&a);
        assert_eq!(code, 0, "{err}{out}");
        let v: Value = serde_json::from_str(out.trim()).unwrap();
        v["details"]["planned_blocks"].as_u64().unwrap()
    };
    assert!(blocks(&["--opt-in", "rt_extra"]) > blocks(&[]));
    // a CAT link item is refused by the plan without its opt-in, and planned with it
    let (code, out, _) = jayt(&[
        "--json",
        "write",
        target.to_str().unwrap(),
        "--ex",
        "03-01-05=1",
    ]);
    assert_eq!(code, 4);
    assert_eq!(
        serde_json::from_str::<Value>(out.trim()).unwrap()["reason"],
        "link_change"
    );
    let (code, _, err) = jayt(&[
        "write",
        target.to_str().unwrap(),
        "--ex",
        "03-01-05=1",
        "--opt-in",
        "link_change",
    ]);
    assert_eq!(code, 0, "{err}");
    // the same flags with --live reach the port, and the made-up port refuses to be opened (the proof that the check
    // above would have noticed)
    let backups = dir.join("backups");
    std::fs::create_dir_all(&backups).unwrap();
    let (code, _, err) = jayt(&[
        "write",
        target.to_str().unwrap(),
        "--live",
        "--port",
        "FAKE",
        "--backup-dir",
        backups.to_str().unwrap(),
        "--confirm",
        "FTX-1",
        "--test-ports",
        ports.to_str().unwrap(),
    ]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("TEST-ONLY"), "{err}");
}

#[test]
fn nothing_is_sent_without_the_confirmation_or_the_backup_directory() {
    let path = conformance().join("protocol/ftx1_write_ok.transcript.json");
    let t = Transcript::from_file(&path, false).unwrap();
    let dir = scratch("refusals");
    let target = dir.join("target.bin");
    std::fs::write(&target, t.image_arg("target").unwrap()).unwrap();
    let backups = dir.join("backups");
    std::fs::create_dir_all(&backups).unwrap();
    let capture = dir.join("capture.json");
    let base = |extra: &[&str]| {
        let mut a = vec![
            "write",
            target.to_str().unwrap(),
            "--live",
            "--port",
            "FAKE",
            "--capture",
            capture.to_str().unwrap(),
            "--test-transcript",
            path.to_str().unwrap(),
        ];
        a.extend_from_slice(extra);
        jayt(&a)
    };
    let b = backups.to_str().unwrap();
    for (extra, word) in [
        (vec!["--backup-dir", b], "--confirm FTX-1"),
        (
            vec!["--backup-dir", b, "--confirm", "ftx1"],
            "does not match FTX-1",
        ),
        (
            vec!["--backup-dir", b, "--confirm", "FT-3185"],
            "does not match FTX-1",
        ),
        (vec!["--confirm", "FTX-1"], "--backup-dir"),
    ] {
        let (code, out, err) = base(&extra);
        assert_eq!(code, 4, "{extra:?}: {err}");
        assert!(err.contains(word), "{extra:?}: {err}");
        assert!(!out.contains("write: completed"));
        assert!(!capture.exists(), "no frame, no capture: {extra:?}");
        assert!(backups_in(&backups).is_empty(), "{extra:?}");
    }
    // and the right text goes through
    let (code, out, err) = base(&["--backup-dir", b, "--confirm", "FTX-1"]);
    assert_eq!(code, 0, "{err}{out}");
    assert!(out.contains("write: completed"), "{out}");
    assert_eq!(backups_in(&backups).len(), 1);
    // the capture file of a finished write is not replaced without --force-capture
    let (code, _, err) = base(&["--backup-dir", b, "--confirm", "FTX-1"]);
    assert_eq!(code, 1);
    assert!(err.contains("already exists"), "{err}");
}

#[test]
fn progress_names_the_phases_and_changes_nothing_else() {
    let path = conformance().join("protocol/ftx1_write_ok.transcript.json");
    let t = Transcript::from_file(&path, false).unwrap();
    let dir = scratch("progress");
    let target = dir.join("target.bin");
    std::fs::write(&target, t.image_arg("target").unwrap()).unwrap();
    let run = |name: &str, progress: bool| {
        let backups = dir.join(name);
        std::fs::create_dir_all(&backups).unwrap();
        let mut a = vec![
            "--json",
            "write",
            target.to_str().unwrap(),
            "--live",
            "--port",
            "FAKE",
            "--confirm",
            "FTX-1",
            "--ex",
            "01-01-01=+05",
            "--ex",
            "04-02-05=1",
            "--test-transcript",
            path.to_str().unwrap(),
            "--backup-dir",
            backups.to_str().unwrap(),
        ];
        if progress {
            a.push("--progress");
        }
        jayt(&a)
    };
    let (code, plain, plain_err) = run("a", false);
    assert_eq!(code, 0, "{plain_err}");
    assert!(!plain_err.contains("steps"), "{plain_err}");
    let (code, with, err) = run("b", true);
    assert_eq!(code, 0, "{err}");
    for phase in [
        "identify: 1/1 steps",
        "backup: 126/126 blocks (100%)",
        "write: 4/4 blocks (100%)",
        "readback: 4/4 blocks (100%)",
        "write_settings: 2/2 items (100%)",
    ] {
        assert!(err.contains(phase), "{phase}: {err}");
    }
    // the JSON on stdout is the same but for the backup path
    let (mut a, mut b): (Value, Value) = (
        serde_json::from_str(plain.trim()).unwrap(),
        serde_json::from_str(with.trim()).unwrap(),
    );
    a["backup"] = Value::Null;
    b["backup"] = Value::Null;
    assert_eq!(a, b);
}

/// The file formats that are not the radio's own image are refused with a clear message, and a recognised image
/// goes through the check first: the exit code is 0 exactly when `jayt check` finds no error.
#[test]
fn only_the_radio_image_is_written_and_the_check_comes_first() {
    let dir = conformance().join("files");
    let mut images = 0;
    let mut others = 0;
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    for f in files {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        if name.ends_with(".json") {
            continue;
        }
        let (dcode, dout, _) = jayt(&["--json", "detect", f.to_str().unwrap()]);
        if dcode != 0 {
            continue;
        }
        let format = serde_json::from_str::<Value>(dout.trim()).unwrap()["format"]
            .as_str()
            .unwrap()
            .to_owned();
        let (code, out, err) = jayt(&["write", f.to_str().unwrap()]);
        if format == "ftx1_image" || format == "ft3185_image" {
            images += 1;
            let (ccode, _, _) = jayt(&["check", f.to_str().unwrap()]);
            if ccode == 0 {
                assert!(code == 0 || code == 4, "{name}: {code} {err}");
                if code == 4 {
                    // refused by the plan, never by the format
                    assert!(
                        !err.contains("takes the radio image itself"),
                        "{name}: {err}"
                    );
                }
            } else {
                assert_eq!(
                    code, 4,
                    "{name}: a file with check errors is refused: {err}"
                );
                assert!(err.contains("fails `jayt check`"), "{name}: {err}");
            }
            assert!(!out.contains("write: completed"), "{name}");
        } else {
            others += 1;
            assert_eq!(code, 4, "{name} ({format}): {err}");
            assert!(
                err.contains("takes the radio image itself"),
                "{name}: {err}"
            );
            assert!(err.contains(&format), "{name}: {err}");
            assert!(out.is_empty(), "{name}");
        }
    }
    assert!(images >= 6, "{images} images tried");
    assert!(others >= 10, "{others} other formats tried");
}
