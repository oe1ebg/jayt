//! Integration tier for the driver (SPEC R22, ADR 0004): every transcript of `conformance/protocol/` runs through the
//! driver and the scripted transport that plays its radio.
//!
//! The driver must send exactly the recorded host frames (the scripted transport fails any other write and keeps it as a
//! violation), end the way the recorded outcome says, and record a capture whose host bytes hash to the transcript's
//! `frames_sha256.h2r`. The capture is then turned into a document, read back and decoded: the gate admits every host
//! frame under the entry the capture names.
//!
//! The write machines appear here (and only here, over the scripted transport): the library's live API has none.
//!
//! Run with `cargo test -p jayt-serial --features integration`.
#![cfg(feature = "integration")]

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jayt_core::protocol::gate::{Gate, Path as GatePath};
use jayt_core::protocol::session::{
    BackupDir, BaudMode, Ft3185Read, Ft3185Write, Ft3185WriteConfig, Ftx1Read, Ftx1ReadConfig,
    Ftx1Write, Ftx1WriteConfig, KeySource, Machine, ReadPlan,
};
use jayt_serial::capture::{Capture, Meta, Outcome};
use jayt_serial::driver::{drive, End};
use jayt_serial::transcript::{Event, Transcript};
use jayt_serial::{decode_document, ScriptedTransport, Transport, Verdict};
use serde_json::Value;
use sha2::{Digest, Sha256};

fn conformance() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance")
}

fn sha256(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

fn arg<'a>(doc: &'a Value, k: &str) -> Option<&'a Value> {
    doc["host"]["args"].get(k)
}

fn recorded_keys(evs: &[Event]) -> KeySource {
    let mut keys = VecDeque::new();
    let mut powered = false;
    for e in evs.iter().filter(|e| e.host) {
        if e.data.starts_with(b"A0W") {
            keys.push_back(e.data[3]);
        } else if e.label == "PS9" {
            powered = true;
        } else if powered && e.data.starts_with(b"A0R") {
            keys.push_back(e.data[3]);
        }
    }
    Box::new(move || keys.pop_front().expect("more block keys than recorded"))
}

fn build(t: &Transcript) -> Box<dyn Machine> {
    let doc = &t.doc;
    let path = if t.path() == "read" {
        GatePath::Read
    } else {
        GatePath::Write
    };
    let opts = t.opt_ins();
    match (t.radio(), doc["host"]["call"].as_str().unwrap()) {
        ("ftx1", "read") => {
            let gate = Gate::load("ftx1", path, &opts, None).unwrap();
            let cfg = Ftx1ReadConfig {
                baud: if arg(doc, "baud").is_some_and(|b| b == "auto") {
                    BaudMode::Auto
                } else {
                    BaudMode::Default
                },
                plan: match arg(doc, "plan").and_then(Value::as_str).unwrap_or("rt") {
                    "rt" => ReadPlan::Rt,
                    "adms" => ReadPlan::Adms,
                    _ => ReadPlan::None,
                },
                ex_keys: arg(doc, "ex_keys")
                    .map(|k| {
                        k.as_array()
                            .unwrap()
                            .iter()
                            .map(|x| x.as_str().unwrap().to_owned())
                            .collect()
                    })
                    .unwrap_or_default(),
                cat: arg(doc, "cat").is_some_and(|v| v == true),
                p105: arg(doc, "p105").is_some_and(|v| v == true),
            };
            Box::new(Ftx1Read::new(gate, cfg).unwrap())
        }
        ("ftx1", "write") => {
            let gate = Gate::load("ftx1", path, &opts, None).unwrap();
            let cfg = Ftx1WriteConfig {
                target: t.image_arg("target").unwrap().clone(),
                live: arg(doc, "live").is_some_and(|v| v == true),
                backup_dir: match arg(doc, "backup_dir").and_then(Value::as_str) {
                    None => BackupDir::Missing,
                    Some("outside") => BackupDir::Outside,
                    Some(_) => BackupDir::InsideRepository,
                },
                force: arg(doc, "force").is_some_and(|v| v == true),
                pmg: false,
                opt_ins: opts,
                ex_target: arg(doc, "ex_target")
                    .map(|m| {
                        m.as_object()
                            .unwrap()
                            .iter()
                            .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_owned()))
                            .collect()
                    })
                    .unwrap_or_default(),
                cat_target: arg(doc, "cat_target")
                    .map(|m| {
                        m.as_array()
                            .unwrap()
                            .iter()
                            .map(|x| x.as_str().unwrap().as_bytes().to_vec())
                            .collect()
                    })
                    .unwrap_or_default(),
                backup_ve0: arg(doc, "backup_ve0")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                restart_wait: None,
                restart_limit: arg(doc, "restart_limit")
                    .and_then(Value::as_f64)
                    .map(Duration::from_secs_f64),
                keys: recorded_keys(&t.events),
            };
            Box::new(Ftx1Write::new(gate, cfg).unwrap())
        }
        ("ft3185", "read") => {
            let gate = Gate::load("ft3185", path, &opts, None).unwrap();
            Box::new(Ft3185Read::new(gate).unwrap())
        }
        ("ft3185", "write") => {
            let target = t.image_arg("target").unwrap().clone();
            let gate = Gate::load("ft3185", path, &opts, Some(&target)).unwrap();
            let cfg = Ft3185WriteConfig {
                target,
                live: arg(doc, "live").is_some_and(|v| v == true),
                backup: t.image_arg("backup").cloned(),
            };
            Box::new(Ft3185Write::new(gate, cfg).unwrap())
        }
        other => panic!("no machine for {other:?}"),
    }
}

fn run_transcript(file: &Path) -> Result<String, String> {
    let t = Transcript::from_file(file, false).map_err(|e| e.to_string())?;
    let doc = &t.doc;
    let mut machine = build(&t);
    let mut transport = ScriptedTransport::from_transcript(&t);
    let mut capture = Capture::new();
    let mut backups = 0usize;
    let mut sink = |_: &jayt_core::protocol::session::Backup| {
        backups += 1;
        Ok(())
    };
    let end = drive(machine.as_mut(), &mut transport, &mut sink, &mut capture)
        .map_err(|e| format!("driver: {e}"))?;
    if !transport.violations().is_empty() {
        return Err(format!("violations: {:?}", transport.violations()));
    }
    if !transport.is_closed() {
        return Err("the transport was not closed".into());
    }

    // the outcome
    let o = &doc["outcome"];
    let (status, reason, image, details) = match &end {
        End::Done(d) => (
            d.status.as_str().to_owned(),
            None,
            d.image.clone(),
            d.details.to_value(),
        ),
        End::Failed(f) => (
            f.failure.status().to_owned(),
            Some(f.failure.reason().to_owned()),
            None,
            f.details.to_value(),
        ),
    };
    if o["status"].as_str() != Some(&status) {
        return Err(format!("status {status}, recorded {}", o["status"]));
    }
    if o["reason"].as_str() != reason.as_deref() {
        return Err(format!("reason {reason:?}, recorded {}", o["reason"]));
    }
    let digest = image.as_deref().map(sha256);
    if o["image_sha256"].as_str() != digest.as_deref() {
        return Err(format!(
            "image digest {digest:?}, recorded {}",
            o["image_sha256"]
        ));
    }
    let mut want = o["details"].as_object().unwrap().clone();
    want.remove("gate");
    if Value::Object(want.clone()) != details {
        return Err(format!(
            "details {details}, recorded {}",
            Value::Object(want)
        ));
    }
    // every recorded host frame was sent; a normal end leaves no radio event unread
    let left = transport.remaining();
    if left
        .iter()
        .any(|s| matches!(s, jayt_serial::fake::Step::Host { .. }))
    {
        return Err("host frames left unsent".into());
    }
    if matches!(end, End::Done(_)) && !left.is_empty() {
        return Err(format!("{} recorded events left unread", left.len()));
    }
    let wrote = doc["scenario"].as_str().unwrap().starts_with("ftx1_write")
        && o["status"] != "refused"
        && o["status"] != "dry_run";
    if wrote && backups != 1 {
        return Err(format!("a live write hands over one backup, got {backups}"));
    }

    // the capture: host bytes hash to the transcript's, and it decodes with every frame admitted as recorded
    let (h2r, _) = capture.digests();
    if doc["frames_sha256"]["h2r"].as_str() != Some(h2r.as_str()) {
        return Err("the captured host bytes differ from the transcript's".into());
    }
    let meta = Meta {
        radio: t.radio().to_owned(),
        sequence: doc["sequence"].as_str().unwrap().to_owned(),
        path: t.path().to_owned(),
        opt_ins: t.opt_ins().into_iter().collect(),
        args: doc["host"]["args"].clone(),
    };
    let outcome = Outcome {
        status,
        reason,
        image_sha256: digest,
        details,
    };
    let captured = capture.to_document(&meta, &outcome);
    let again = Transcript::from_value(captured, None, false).map_err(|e| e.to_string())?;
    if again.events.len() != capture.events().len() {
        return Err("the capture document lost events".into());
    }
    // the ft3185 write gate needs its target to judge the data frames; give the decoded copy the same images
    let mut again = again;
    again.doc["host"]["args"] = doc["host"]["args"].clone();
    again.images = t.images.clone();
    let decoded = decode_document(&again).map_err(|e| e.to_string())?;
    for f in &decoded.frames {
        if f.host {
            match &f.verdict {
                Some(Verdict::Admitted(e)) if f.recorded_entry.as_ref() == Some(e) => {}
                other => {
                    return Err(format!(
                        "capture frame {}: verdict {other:?}, recorded {:?}",
                        f.index, f.recorded_entry
                    ))
                }
            }
        }
    }
    // the timestamps never run backwards
    let times: Vec<f64> = decoded.frames.iter().filter_map(|f| f.t_ms).collect();
    if times.windows(2).any(|w| w[1] < w[0]) {
        return Err("time stamps run backwards".into());
    }
    let sent = capture.events().iter().filter(|e| e.host).count();
    Ok(format!("{sent} host frames, {}", doc["outcome"]["status"]))
}

#[test]
fn every_transcript_runs_through_driver_and_fake_transport() {
    let dir = conformance().join("protocol");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().ends_with(".transcript.json"))
        .collect();
    files.sort();
    assert_eq!(files.len(), 33, "the corpus has 33 transcripts");
    let mut failures = Vec::new();
    for f in &files {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        match run_transcript(f) {
            Ok(note) => eprintln!("ok   {name}: {note}"),
            Err(e) => {
                eprintln!("FAIL {name}: {e}");
                failures.push(format!("{name}: {e}"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} transcripts diverge:\n{}",
        failures.len(),
        files.len(),
        failures.join("\n")
    );
}

#[test]
fn the_clock_is_virtual_so_the_whole_corpus_takes_no_wall_time() {
    // a clone receive that hears nothing waits 300 s on the transport's clock; the test must not
    let started = std::time::Instant::now();
    let mut machine =
        Ft3185Read::new(Gate::load("ft3185", GatePath::Read, &Default::default(), None).unwrap())
            .unwrap();
    let mut transport = ScriptedTransport::new(vec![]);
    let mut sink = |_: &jayt_core::protocol::session::Backup| Ok(());
    let end = drive(&mut machine, &mut transport, &mut sink, &mut Capture::new()).unwrap();
    assert!(matches!(end, End::Failed(_)));
    assert!(transport.now() >= Duration::from_secs(300));
    assert!(started.elapsed() < Duration::from_secs(30));
}
