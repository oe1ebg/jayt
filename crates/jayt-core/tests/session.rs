//! Integration tier for the protocol state machines (SPEC R22, ADR 0004): every transcript of `conformance/protocol/` is
//! replayed through the matching machine.
//!
//! The harness plays the radio and the transport. It feeds the recorded radio frames in order, and when the recorded
//! radio has nothing more to say before the next host frame (or the end) it lets the wait in force time out, which is how
//! a transcript expresses a timeout ("nothing in a transcript is a wall-clock time"). The host frames the machine emits
//! must equal the recorded ones byte for byte, with the gate entry the transcript names, and the machine must end the way
//! the recorded outcome says: status, reason, image digest and details.
//!
//! Run with `cargo test -p jayt-core --features integration`.
#![cfg(feature = "integration")]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use jayt_core::protocol::frames::Ftx1Frames;
use jayt_core::protocol::gate::{Gate, Path as GatePath};
use jayt_core::protocol::session::{
    Action, BackupDir, BaudMode, Details, Done, Failed, Ft3185Read, Ft3185Write, Ft3185WriteConfig,
    Ftx1Read, Ftx1ReadConfig, Ftx1Write, Ftx1WriteConfig, KeySource, Machine, ReadPlan,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

fn conformance() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance")
}

fn read_json(p: &Path) -> Value {
    serde_json::from_slice(&fs::read(p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
        .unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn hex(s: &str) -> Vec<u8> {
    let digits: String = s.split_whitespace().collect();
    (0..digits.len() / 2)
        .map(|i| u8::from_str_radix(&digits[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

fn sha256(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

// ---- transcripts ---------------------------------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Ev {
    host: bool,
    label: String,
    entry: Option<String>,
    data: Vec<u8>,
    disconnect: bool,
}

fn images(doc: &Value) -> BTreeMap<String, Vec<u8>> {
    fn get(defs: &Value, name: &str, out: &mut BTreeMap<String, Vec<u8>>) {
        if out.contains_key(name) {
            return;
        }
        let d = &defs[name];
        let bytes = if let Some(p) = d["path"].as_str() {
            fs::read(conformance().join(p)).unwrap()
        } else {
            let base = d["from"].as_str().unwrap();
            get(defs, base, out);
            let mut b = out[base].clone();
            for patch in d["patches"].as_array().unwrap() {
                let raw = hex(patch["hex"].as_str().unwrap());
                let at = patch["offset"].as_u64().unwrap() as usize;
                b[at..at + raw.len()].copy_from_slice(&raw);
            }
            b
        };
        assert_eq!(
            sha256(&bytes),
            d["sha256"].as_str().unwrap(),
            "image {name}"
        );
        out.insert(name.to_owned(), bytes);
    }
    let mut out = BTreeMap::new();
    for name in doc["images"].as_object().unwrap().keys() {
        get(&doc["images"], name, &mut out);
    }
    out
}

fn events(doc: &Value, images: &BTreeMap<String, Vec<u8>>) -> Vec<Ev> {
    let f = Ftx1Frames::load().unwrap();
    doc["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let disconnect = e.get("event").is_some();
            let data = if disconnect {
                Vec::new()
            } else if let Some(b) = e.get("block") {
                let (addr, n) = (
                    b["addr"].as_u64().unwrap() as usize,
                    b["len"].as_u64().unwrap() as usize,
                );
                let mut image = images[b["data"].as_str().unwrap()].clone();
                if image.len() < f.end_limit {
                    image.resize(f.end_limit, 0xFF);
                }
                let key = u8::try_from(b["key"].as_u64().unwrap()).unwrap();
                match b["frame"].as_str().unwrap() {
                    "a0r_answer" => {
                        f.a0r_answer(addr as u32, n as u16, &image[addr..addr + n], key, true)
                    }
                    "a0w_request" => f.a0w_request(addr as u32, &image[addr..addr + n], key),
                    other => panic!("block frame {other}"),
                }
            } else {
                hex(e["hex"].as_str().unwrap())
            };
            Ev {
                host: e["dir"] == "h2r",
                label: e["label"].as_str().unwrap().to_owned(),
                entry: e.get("entry").and_then(Value::as_str).map(str::to_owned),
                data,
                disconnect,
            }
        })
        .collect()
}

fn opt_ins(doc: &Value) -> BTreeSet<String> {
    doc["opt_ins"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o.as_str().unwrap().to_owned())
        .collect()
}

fn gate_path(doc: &Value) -> GatePath {
    match doc["path"].as_str().unwrap() {
        "read" => GatePath::Read,
        _ => GatePath::Write,
    }
}

// ---- the replay ----------------------------------------------------------------------------------------------------

enum Ended {
    Done(Box<Done>),
    Failed(Box<Failed>),
}

struct Replay {
    ended: Ended,
    left: Vec<Ev>,
    saved_backups: usize,
    frames_sent: usize,
}

fn replay(machine: &mut dyn Machine, evs: &[Ev]) -> Result<Replay, String> {
    let mut pos = 0;
    let mut wait: Option<Duration> = None;
    let mut saved = 0;
    let mut sent = 0;
    let mut pending: VecDeque<Action> = machine.start().into();
    let mut guard = 0usize;
    loop {
        guard += 1;
        if guard > 100_000 {
            return Err("replay does not end".into());
        }
        while let Some(action) = pending.pop_front() {
            match action {
                Action::Send(s) => {
                    let ev = evs.get(pos).ok_or_else(|| {
                        format!(
                            "the machine sent {:02x?} after the transcript ended",
                            &s.frame()[..s.frame().len().min(12)]
                        )
                    })?;
                    if !ev.host {
                        return Err(format!(
                            "event {pos}: the machine sent {:02x?} but the transcript has a radio frame ({})",
                            &s.frame()[..s.frame().len().min(12)],
                            ev.label
                        ));
                    }
                    if ev.data != s.frame() {
                        return Err(format!(
                            "event {pos} ({}): host frame differs: sent {:02x?}, recorded {:02x?}",
                            ev.label,
                            &s.frame()[..s.frame().len().min(16)],
                            &ev.data[..ev.data.len().min(16)]
                        ));
                    }
                    if let Some(entry) = &ev.entry {
                        if entry != s.entry() {
                            return Err(format!(
                                "event {pos} ({}): gate entry {} recorded {entry}",
                                ev.label,
                                s.entry()
                            ));
                        }
                    }
                    pos += 1;
                    sent += 1;
                }
                Action::Wait(d) => wait = Some(d),
                Action::SetBaud(_) => {}
                Action::SaveBackup(_) => {
                    saved += 1;
                    pending.extend(machine.backup_saved());
                }
                Action::Done(d) => {
                    return Ok(Replay {
                        ended: Ended::Done(d),
                        left: evs[pos..].to_vec(),
                        saved_backups: saved,
                        frames_sent: sent,
                    })
                }
                Action::Failed(f) => {
                    return Ok(Replay {
                        ended: Ended::Failed(f),
                        left: evs[pos..].to_vec(),
                        saved_backups: saved,
                        frames_sent: sent,
                    })
                }
            }
        }
        match evs.get(pos) {
            Some(ev) if !ev.host => {
                pos += 1;
                pending = if ev.disconnect {
                    machine.disconnected().into()
                } else {
                    machine.feed(&ev.data).into()
                };
            }
            _ => {
                let d = wait.take().ok_or_else(|| {
                    format!("event {pos}: the machine waits for nothing and sends nothing")
                })?;
                pending = machine.tick(d).into();
            }
        }
    }
}

fn check_outcome(doc: &Value, r: &Replay) -> Result<(), String> {
    let o = &doc["outcome"];
    let (status, reason, image, details): (String, Option<String>, Option<&Vec<u8>>, &Details) =
        match &r.ended {
            Ended::Done(d) => (
                d.status.as_str().to_owned(),
                None,
                d.image.as_ref(),
                &d.details,
            ),
            Ended::Failed(f) => (
                f.failure.status().to_owned(),
                Some(f.failure.reason().to_owned()),
                None,
                &f.details,
            ),
        };
    if o["status"].as_str() != Some(&status) {
        return Err(format!("status {status}, recorded {}", o["status"]));
    }
    if o["reason"].as_str() != reason.as_deref() {
        return Err(format!("reason {reason:?}, recorded {}", o["reason"]));
    }
    let digest = image.map(|i| sha256(i));
    if o["image_sha256"].as_str() != digest.as_deref() {
        return Err(format!(
            "image digest {digest:?}, recorded {}",
            o["image_sha256"]
        ));
    }
    let mut want = o["details"].as_object().unwrap().clone();
    want.remove("gate"); // the reference gate's message; the Rust gate words its refusals itself
    if Value::Object(want.clone()) != details.to_value() {
        return Err(format!(
            "details {}, recorded {}",
            details.to_value(),
            Value::Object(want)
        ));
    }
    // every host frame was sent; recorded radio frames may stay unread only when the machine stopped on a failure
    // (it never looked at them), and never after a run that ended normally
    if r.left.iter().any(|e| e.host) {
        return Err(format!(
            "host frames left unsent: {}",
            r.left.iter().filter(|e| e.host).count()
        ));
    }
    if matches!(r.ended, Ended::Done(_)) && !r.left.is_empty() {
        return Err(format!(
            "{} recorded radio events left unread",
            r.left.len()
        ));
    }
    Ok(())
}

// ---- building the machines -----------------------------------------------------------------------------------------

fn arg<'a>(doc: &'a Value, k: &str) -> Option<&'a Value> {
    doc["host"]["args"].get(k)
}

fn image_arg(doc: &Value, k: &str, imgs: &BTreeMap<String, Vec<u8>>) -> Option<Vec<u8>> {
    arg(doc, k).map(|v| imgs[v["$image"].as_str().unwrap()].clone())
}

/// The keys the recorded host used for block writes and read-back reads, in order.
fn recorded_keys(evs: &[Ev]) -> KeySource {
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
    Box::new(move || {
        keys.pop_front()
            .expect("more block keys than the transcript recorded")
    })
}

fn build(
    doc: &Value,
    imgs: &BTreeMap<String, Vec<u8>>,
    evs: &[Ev],
) -> Result<Box<dyn Machine>, String> {
    let radio = doc["radio"].as_str().unwrap();
    let path = gate_path(doc);
    let opts = opt_ins(doc);
    match (radio, doc["host"]["call"].as_str().unwrap()) {
        ("ftx1", "read") => {
            let gate = Gate::load("ftx1", path, &opts, None).map_err(|e| e.to_string())?;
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
            Ok(Box::new(
                Ftx1Read::new(gate, cfg).map_err(|e| e.to_string())?,
            ))
        }
        ("ftx1", "write") => {
            let gate = Gate::load("ftx1", path, &opts, None).map_err(|e| e.to_string())?;
            let cfg = Ftx1WriteConfig {
                target: image_arg(doc, "target", imgs).unwrap(),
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
                keys: recorded_keys(evs),
            };
            Ok(Box::new(
                Ftx1Write::new(gate, cfg).map_err(|e| e.to_string())?,
            ))
        }
        ("ft3185", "read") => {
            let gate = Gate::load("ft3185", path, &opts, None).map_err(|e| e.to_string())?;
            Ok(Box::new(Ft3185Read::new(gate).map_err(|e| e.to_string())?))
        }
        ("ft3185", "write") => {
            let target = image_arg(doc, "target", imgs).unwrap();
            let gate =
                Gate::load("ft3185", path, &opts, Some(&target)).map_err(|e| e.to_string())?;
            let cfg = Ft3185WriteConfig {
                target,
                live: arg(doc, "live").is_some_and(|v| v == true),
                backup: image_arg(doc, "backup", imgs),
            };
            Ok(Box::new(
                Ft3185Write::new(gate, cfg).map_err(|e| e.to_string())?,
            ))
        }
        other => Err(format!("no machine for {other:?}")),
    }
}

fn run_transcript(file: &Path) -> Result<String, String> {
    let doc = read_json(file);
    let imgs = images(&doc);
    let evs = events(&doc, &imgs);
    let mut machine = build(&doc, &imgs, &evs)?;
    let r = replay(machine.as_mut(), &evs)?;
    check_outcome(&doc, &r)?;
    let wrote = doc["scenario"].as_str().unwrap().starts_with("ftx1_write")
        && doc["outcome"]["status"] != "refused"
        && doc["outcome"]["status"] != "dry_run";
    if wrote && r.saved_backups != 1 {
        return Err(format!(
            "a live write must hand over exactly one backup, got {}",
            r.saved_backups
        ));
    }
    Ok(format!(
        "{} host frames, {}",
        r.frames_sent, doc["outcome"]["status"]
    ))
}

#[test]
fn every_transcript_replays_through_its_machine() {
    let dir = conformance().join("protocol");
    let mut files: Vec<PathBuf> = fs::read_dir(&dir)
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
