//! Integration tier (SPEC R22) of the command layer: every read transcript of `conformance/protocol/` that the desktop
//! application can express runs through `Service::read` and `Service::identify` over the scripted radio.
//!
//! The application offers the read opt-ins by key (`cat_settings`, `p105`), so a transcript is expressible when its opt-ins
//! are named in `opt_ins` and its host arguments ask for exactly what those opt-ins open. The one that asks for a read
//! its opt-in does not open (the gated transcript) is skipped: the command cannot say it, which is the point (the skipped
//! and run numbers below change when the corpus does). For the others the outcome (status, reason, details, image
//! hash), the image bytes (base64 in the answer), the capture's host-frame hash and the progress events must be what the
//! transcript and the machines say.
//!
//! Run with `cargo test -p jayt-desktop --features integration`.
#![cfg(feature = "integration")]

use std::path::{Path, PathBuf};

use base64::Engine;
use jayt_core::ports::PortInfo;
use jayt_desktop_lib::commands::{
    BaudArg, CommandError, IdentifyArgs, ProgressEvent, Radios, ReadArgs, ScriptedRadios, Service,
};
use jayt_serial::live::{self, ReadRequest, Request};
use jayt_serial::transcript::Transcript;
use jayt_serial::{Link, Radio, ScriptedTransport};
use serde_json::Value;
use sha2::{Digest, Sha256};

fn conformance() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../conformance")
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

const PORT: &str = "/dev/cu.jayt-fake";

fn port_of(radio: Radio) -> PortInfo {
    let l = Link::for_radio(radio).unwrap();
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

fn service_for(radio: Radio, transcript: &Path) -> Service {
    let t = Transcript::from_file(transcript, false).unwrap();
    Service::new(Box::new(ScriptedRadios::new(
        vec![port_of(radio)],
        move |p| (p == PORT).then(|| ScriptedTransport::from_transcript(&t)),
    )))
}

/// The opt-ins of the transcript, by key, as the command takes them.
fn opt_ins(doc: &Value) -> Vec<String> {
    doc["opt_ins"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|k| k.as_str().unwrap().to_owned())
        .collect()
}

/// Can the desktop application express this transcript? The opt-ins are named by key and the CAT and P1 05 reads are what
/// they open: a transcript that asks for a read without its opt-in (to see the gate refuse it) cannot be said.
fn expressible(doc: &Value) -> bool {
    let keys = opt_ins(doc);
    let has = |k: &str| keys.iter().any(|x| x == k);
    doc["path"] == "read"
        && keys.iter().all(|k| k == "cat_settings" || k == "p105")
        && (doc["host"]["args"]["cat"] == true) == has("cat_settings")
        && (doc["host"]["args"]["p105"] == true) == has("p105")
}

fn ex_keys(doc: &Value) -> Vec<String> {
    doc["host"]["args"]["ex_keys"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|k| k.as_str().unwrap().to_owned())
        .collect()
}

fn baud_of(doc: &Value) -> Option<BaudArg> {
    match &doc["host"]["args"]["baud"] {
        Value::String(w) => Some(BaudArg::Word(w.clone())),
        Value::Number(n) => Some(BaudArg::Rate(n.as_u64().unwrap() as u32)),
        _ => None,
    }
}

fn baud_mode(doc: &Value) -> jayt_core::protocol::session::BaudMode {
    use jayt_core::protocol::session::BaudMode;
    match baud_of(doc) {
        None => BaudMode::Default,
        Some(BaudArg::Word(_)) => BaudMode::Auto,
        Some(BaudArg::Rate(r)) => BaudMode::Fixed(r),
    }
}

fn radio_of(doc: &Value) -> Radio {
    Radio::parse(doc["radio"].as_str().unwrap()).unwrap()
}

/// The progress the machines report for this transcript, taken straight from `jayt-serial` (what the command layer must
/// pass on unchanged).
fn machine_progress(
    radio: Radio,
    plan: jayt_core::protocol::session::ReadPlan,
    doc: &Value,
    t: &Transcript,
) -> Vec<ProgressEvent> {
    let mut transport = ScriptedTransport::from_transcript(t);
    let mut seen = Vec::new();
    live::run_on_with_progress(
        &Request::Read(ReadRequest {
            radio,
            baud: baud_mode(doc),
            plan,
            ex_keys: ex_keys(doc),
            opt_ins: opt_ins(doc).into_iter().collect(),
        }),
        &mut transport,
        &mut |p| seen.push(ProgressEvent::from(p)),
    )
    .unwrap();
    seen
}

#[test]
fn the_read_transcripts_replay_through_the_read_command() {
    use jayt_core::protocol::session::ReadPlan;
    let mut ran = 0;
    let mut with_image = 0;
    let mut with_opt_ins = Vec::new();
    let mut skipped = Vec::new();
    for (name, path, doc) in transcripts() {
        if !expressible(&doc) {
            if doc["path"] == "read" {
                skipped.push(name);
            }
            continue;
        }
        if !opt_ins(&doc).is_empty() {
            with_opt_ins.push(name.clone());
        }
        let radio = radio_of(&doc);
        let plan_name = doc["host"]["args"]["plan"].as_str().unwrap_or("rt");
        let plan = match plan_name {
            "adms" => ReadPlan::Adms,
            "none" => ReadPlan::None,
            _ => ReadPlan::Rt,
        };
        let args = ReadArgs {
            port: PORT.into(),
            radio: radio.key().into(),
            plan: (radio == Radio::Ftx1).then(|| plan_name.to_owned()),
            ex_keys: ex_keys(&doc),
            baud: baud_of(&doc),
            opt_ins: opt_ins(&doc),
            capture: true,
        };
        let mut seen = Vec::new();
        let out = service_for(radio, &path)
            .read(&args, &mut |p| seen.push(p))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(out.status, doc["outcome"]["status"], "{name}");
        assert_eq!(
            out.reason.as_deref(),
            doc["outcome"]["reason"].as_str(),
            "{name}"
        );
        let mut want = doc["outcome"]["details"].clone();
        want.as_object_mut().unwrap().remove("gate");
        assert_eq!(out.details, want, "{name}");
        match doc["outcome"]["image_sha256"].as_str() {
            Some(sha) if plan != ReadPlan::None => {
                let image = base64::engine::general_purpose::STANDARD
                    .decode(out.image_base64.as_deref().expect("an image"))
                    .unwrap();
                assert_eq!(sha256(&image), sha, "{name}");
                assert_eq!(out.image_sha256.as_deref(), Some(sha), "{name}");
                assert_eq!(out.image_bytes, Some(image.len()), "{name}");
                assert!(out.format.is_some(), "{name}: detect names the format");
                with_image += 1;
            }
            _ => assert!(
                out.image_base64.is_none() && out.image_sha256.is_none(),
                "{name}: no image on a failed or imageless read"
            ),
        }
        // the capture carries every frame and the same host bytes as the transcript, and the opt-ins in force
        let cap = out.capture.as_ref().expect("capture was asked for");
        assert_eq!(cap["opt_ins"], doc["opt_ins"], "{name}");
        assert_eq!(
            cap["frames_sha256"]["h2r"], doc["frames_sha256"]["h2r"],
            "{name}"
        );
        assert_eq!(
            cap["events"].as_array().unwrap().len(),
            out.frames,
            "{name}"
        );
        // progress: what the machines report, in order, and well-formed
        let t = Transcript::from_file(&path, false).unwrap();
        assert_eq!(seen, machine_progress(radio, plan, &doc, &t), "{name}");
        assert!(
            seen.iter()
                .all(|p| p.kind == "progress" && p.done <= p.total),
            "{name}"
        );
        if doc["outcome"]["status"] == "completed" && plan != ReadPlan::None {
            assert!(
                !seen.is_empty(),
                "{name}: a completed image read reports progress"
            );
            let last = seen.last().unwrap();
            assert_eq!(last.done, last.total, "{name}: the last report is complete");
        }
        ran += 1;
    }
    // before the opt-ins were offered the application expressed 12 of the 15 read transcripts; the two with an opt-in were added
    assert_eq!(ran, 14, "the read corpus the application can express");
    assert_eq!(
        with_opt_ins,
        [
            "ftx1_read_cat_settings.transcript.json",
            "ftx1_read_p105.transcript.json"
        ]
    );
    // the one it cannot say asks for the P1 05 reads without their opt-in, to see the gate refuse them
    assert_eq!(skipped, ["ftx1_read_p105_gated.transcript.json"]);
    assert_eq!(with_image, 3, "reads that end with an image");
}

#[test]
fn the_progress_of_an_ftx1_read_is_monotone_within_each_phase() {
    let (_, path, _) = transcripts()
        .into_iter()
        .find(|(n, _, _)| n == "ftx1_read_ok.transcript.json")
        .unwrap();
    let mut seen: Vec<ProgressEvent> = Vec::new();
    let args = ReadArgs {
        port: PORT.into(),
        radio: "ftx1".into(),
        plan: None,
        ex_keys: vec![],
        baud: None,
        opt_ins: vec![],
        capture: false,
    };
    service_for(Radio::Ftx1, &path)
        .read(&args, &mut |p| seen.push(p))
        .unwrap();
    assert!(seen.iter().any(|p| p.phase == "read"), "{seen:?}");
    let mut last: Option<(&str, usize)> = None;
    for p in &seen {
        if let Some((phase, done)) = last {
            if phase == p.phase {
                assert!(p.done >= done, "{p:?} after {done}");
            }
        }
        last = Some((p.phase, p.done));
    }
}

#[test]
fn identify_replays_the_identity_reads() {
    // the identity reads are the first part of every FTX-1 read transcript; a transcript of plan "none" holds nothing else
    let mut ran = 0;
    for (name, path, doc) in transcripts() {
        if !expressible(&doc)
            || doc["radio"] != "ftx1"
            || doc["host"]["args"]["plan"] != "none"
            || doc["outcome"]["status"] != "completed"
        {
            continue;
        }
        let out = service_for(Radio::Ftx1, &path)
            .identify(&IdentifyArgs { port: PORT.into() }, &mut |_| {})
            .unwrap();
        assert_eq!(out.status, "completed", "{name}");
        assert_eq!(out.details["id"], doc["outcome"]["details"]["id"], "{name}");
        assert!(
            out.display
                .as_deref()
                .is_some_and(|d| d.starts_with("FTX-1")),
            "{name}: {:?}",
            out.display
        );
        ran += 1;
    }
    assert!(ran >= 1, "an identify-only transcript exists in the corpus");
}

#[test]
fn a_port_the_list_does_not_offer_is_never_opened_while_replaying() {
    let (_, path, _) = transcripts()
        .into_iter()
        .find(|(n, _, _)| n == "ftx1_read_ok.transcript.json")
        .unwrap();
    let t = Transcript::from_file(&path, false).unwrap();
    let radios = ScriptedRadios::new(vec![port_of(Radio::Ftx1)], move |_| {
        Some(ScriptedTransport::from_transcript(&t))
    });
    assert_eq!(radios.ports().unwrap().len(), 1);
    let service = Service::new(Box::new(radios));
    let e = service
        .read(
            &ReadArgs {
                port: "/dev/cu.made-up".into(),
                radio: "ftx1".into(),
                plan: None,
                ex_keys: vec![],
                baud: None,
                opt_ins: vec![],
                capture: false,
            },
            &mut |_| {},
        )
        .unwrap_err();
    assert!(matches!(e, CommandError::PortNotOffered(_)), "{e}");
}

#[test]
fn an_opt_in_that_is_not_one_of_the_read_path_is_refused_on_a_replayed_radio() {
    use jayt_serial::live::LiveError;
    let (_, path, _) = transcripts()
        .into_iter()
        .find(|(n, _, _)| n == "ftx1_read_p105.transcript.json")
        .unwrap();
    for key in ["link_change", "rt_extra", "not_an_opt_in"] {
        let args = ReadArgs {
            port: PORT.into(),
            radio: "ftx1".into(),
            plan: Some("none".into()),
            ex_keys: vec![],
            baud: None,
            opt_ins: vec!["p105".into(), key.into()],
            capture: true,
        };
        let e = service_for(Radio::Ftx1, &path)
            .read(&args, &mut |_| {})
            .unwrap_err();
        assert!(
            matches!(e, CommandError::Live(LiveError::Request(_))),
            "{key}: {e}"
        );
    }
}
