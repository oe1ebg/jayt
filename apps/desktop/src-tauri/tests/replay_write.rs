//! Integration tier (SPEC R22) of the write flow: every write transcript of `conformance/protocol/` that the desktop
//! application can express runs through `Service::write_plan` and `Service::write` over the scripted radio, which plays the
//! recording of the write (the block keys and machine settings of the recording; any frame the machine sends that the
//! recording does not hold fails the replay).
//!
//! What is checked for each transcript: the plan (a dry run: no frame, the machine's details), the outcome (status, reason,
//! details), the frames sent (their number is the recording's), the progress events, the backup file the machine asked for
//! (a new file in the chosen folder holding the image the radio held, with the FTX-1's sidecar), the message that goes with
//! a read-back that differs or a write that stopped, and that the plan is single use.
//!
//! Not expressible, and why (the numbers below change when the corpus does):
//! * two transcripts write an image that `check` calls wrong: the plan refuses it (R10), as `jayt write` does;
//! * `ftx1_write_refused_backup_dir_missing` is a write without a backup folder: the desktop refuses that earlier, before
//!   any plan is used, which is checked here too.
//!
//! Run with `cargo test -p jayt-desktop --features integration`.
#![cfg(feature = "integration")]

use std::path::{Path, PathBuf};

use jayt_core::ports::PortInfo;
use jayt_desktop_lib::commands::{
    CommandError, ProgressEvent, ScriptedRadios, Service, WriteArgs, WritePlanArgs,
};
use jayt_serial::transcript::Transcript;
use jayt_serial::{Link, Radio, ScriptedTransport};
use serde_json::Value;
use sha2::{Digest, Sha256};

const PORT: &str = "/dev/cu.jayt-fake";

fn conformance() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../conformance")
}

fn sha256(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!(
        "jayt-desktop-write-it-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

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

fn write_transcripts() -> Vec<(String, PathBuf, Value)> {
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
        .filter(|(n, _, d)| {
            d["path"] == "write" && (n.starts_with("ftx1_write_") || n.starts_with("ft3185_write_"))
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

/// The service for a write transcript: the radio of the write is the recording; for the FT-3185 the radio that is read
/// first (the backup) plays a clone receive of the same image.
fn service_for(radio: Radio, path: &Path) -> Service {
    let read_ok = conformance().join("protocol/ft3185_read_ok.transcript.json");
    let write_path = path.to_owned();
    let radios = ScriptedRadios::new(vec![port_of(radio)], move |p| {
        (p == PORT && radio == Radio::Ft3185).then(|| {
            ScriptedTransport::from_transcript(&Transcript::from_file(&read_ok, false).unwrap())
        })
    })
    .with_write_transcript(move |p| {
        (p == PORT).then(|| Transcript::from_file(&write_path, false).unwrap())
    });
    Service::new(Box::new(radios))
}

fn plan_args(doc: &Value) -> WritePlanArgs {
    let args = &doc["host"]["args"];
    let strings = |v: &Value| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .map(|x| x.as_str().unwrap().to_owned())
            .collect()
    };
    WritePlanArgs {
        port: PORT.into(),
        all_blocks: args["force"] == true,
        opt_ins: strings(&doc["opt_ins"]),
        ex: args["ex_target"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| format!("{k}={}", v.as_str().unwrap()))
            .collect(),
        cat: strings(&args["cat_target"]),
    }
}

fn model(radio: Radio) -> &'static str {
    match radio {
        Radio::Ftx1 => "FTX-1",
        Radio::Ft3185 => "FT-3185",
    }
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

fn details_without_gate(doc: &Value) -> Value {
    let mut want = doc["outcome"]["details"].clone();
    want.as_object_mut().unwrap().remove("gate");
    want
}

#[test]
fn the_write_transcripts_replay_through_the_plan_and_write_commands() {
    let mut ran = 0;
    let mut plan_only = Vec::new();
    let mut plan_refused = Vec::new();
    let mut check_refused = Vec::new();
    let mut not_expressible = Vec::new();
    let mut written = 0;
    for (name, path, doc) in write_transcripts() {
        let t = Transcript::from_file(&path, false).unwrap();
        let radio = Radio::parse(doc["radio"].as_str().unwrap()).unwrap();
        let target = t.image_arg("target").unwrap().clone();
        let service = service_for(radio, &path);
        let args = plan_args(&doc);
        let status = doc["outcome"]["status"].as_str().unwrap().to_owned();

        // the two images the check refuses: the plan refuses them, nothing is planned
        if name == "ft3185_write_refused_model.transcript.json"
            || name == "ftx1_write_rt_extra.transcript.json"
        {
            let e = service.write_plan(&args, "target.bin", target).unwrap_err();
            assert!(
                matches!(
                    &e,
                    CommandError::Refused {
                        reason: "check_failed",
                        ..
                    }
                ),
                "{name}: {e}"
            );
            check_refused.push(name);
            ran += 1;
            continue;
        }
        let plan = service
            .write_plan(&args, "target.bin", target.clone())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(plan.frames, 0, "{name}: a plan sends nothing");
        assert_eq!(plan.radio, radio.key(), "{name}");
        assert_eq!(plan.confirmation, model(radio), "{name}");
        assert_eq!(plan.target_sha256, sha256(&target), "{name}");
        assert_eq!(plan.opt_ins, args.opt_ins, "{name}");
        assert_eq!(plan.all_blocks, args.all_blocks, "{name}");

        // a transcript of a dry run: the plan is the whole of it
        if status == "dry_run" {
            assert_eq!(plan.status, "dry_run", "{name}");
            assert_eq!(plan.details, details_without_gate(&doc), "{name}");
            assert!(plan.plan_id.is_some(), "{name}");
            plan_only.push(name);
            ran += 1;
            continue;
        }
        // a refusal the plan already sees (the gate refuses a set before anything is sent)
        if plan.status == "refused" {
            assert_eq!(status, "refused", "{name}");
            assert_eq!(
                plan.reason,
                doc["outcome"]["reason"].as_str().map(str::to_owned),
                "{name}"
            );
            assert!(plan.plan_id.is_none(), "{name}: a refused plan has no id");
            plan_refused.push(name);
            ran += 1;
            continue;
        }
        assert_eq!(plan.status, "dry_run", "{name}");
        let id = plan.plan_id.clone().unwrap();

        // the desktop refuses a write without a backup folder before the plan is used, so that one is not replayed
        if name == "ftx1_write_refused_backup_dir_missing.transcript.json" {
            let e = service
                .write(
                    &WriteArgs {
                        plan_id: id.clone(),
                        confirmation: model(radio).into(),
                    },
                    &mut |_| {},
                )
                .unwrap_err();
            assert!(
                matches!(
                    &e,
                    CommandError::Refused {
                        reason: "backup_dir_missing",
                        ..
                    }
                ),
                "{name}: {e}"
            );
            not_expressible.push(name);
            ran += 1;
            continue;
        }

        let dir = scratch(&name);
        service.set_backup_dir(&dir).unwrap();
        let mut seen: Vec<ProgressEvent> = Vec::new();
        let out = service
            .write(
                &WriteArgs {
                    plan_id: id.clone(),
                    confirmation: model(radio).into(),
                },
                &mut |p| seen.push(p),
            )
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(out.status, status, "{name}");
        assert_eq!(
            out.reason,
            doc["outcome"]["reason"].as_str().map(str::to_owned),
            "{name}"
        );
        assert_eq!(out.details, details_without_gate(&doc), "{name}");
        assert_eq!(
            out.frames,
            doc["events"].as_array().unwrap().len(),
            "{name}: the frames of the recording and no other"
        );
        assert!(
            seen.iter()
                .all(|p| p.kind == "progress" && p.done <= p.total),
            "{name}"
        );
        match status.as_str() {
            "completed" => {
                assert!(out.message.is_none(), "{name}");
                written += 1;
            }
            "written_different" => assert!(
                out.message
                    .as_deref()
                    .unwrap()
                    .contains("read-back differs"),
                "{name}"
            ),
            "aborted" => assert!(
                out.message.as_deref().unwrap().contains("half written"),
                "{name}"
            ),
            _ => assert!(out.message.is_none(), "{name}"),
        }

        // the backup: a new file in the chosen folder with the image the radio held, stored before the first write frame
        let files = backups_in(&dir);
        if radio == Radio::Ftx1 {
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
                assert_eq!(out.backup_path.as_deref(), files[0].to_str(), "{name}");
            } else {
                assert!(files.is_empty() && out.backup_path.is_none(), "{name}");
            }
        } else {
            // the FT-3185 backup is the clone receive that precedes the write
            let read: Value = serde_json::from_slice(
                &std::fs::read(conformance().join("protocol/ft3185_read_ok.transcript.json"))
                    .unwrap(),
            )
            .unwrap();
            let image = read["outcome"]["image_sha256"].as_str().unwrap();
            assert_eq!(files.len(), 1, "{name}");
            assert_eq!(sha256(&std::fs::read(&files[0]).unwrap()), image, "{name}");
            assert!(files[0]
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("jayt-backup-ft3185-"));
            assert_eq!(out.backup_path.as_deref(), files[0].to_str(), "{name}");
        }

        // single use: the plan is gone
        let again = service
            .write(
                &WriteArgs {
                    plan_id: id,
                    confirmation: model(radio).into(),
                },
                &mut |_| {},
            )
            .unwrap_err();
        assert!(
            matches!(
                &again,
                CommandError::Refused {
                    reason: "unknown_plan",
                    ..
                }
            ),
            "{name}: {again}"
        );
        ran += 1;
    }
    assert_eq!(ran, 20, "the write corpus (ftx1: 14, ft3185: 6)");
    assert_eq!(plan_only, ["ftx1_write_dry_run.transcript.json"]);
    assert_eq!(
        plan_refused,
        ["ftx1_write_refused_link_change.transcript.json"]
    );
    assert_eq!(
        check_refused,
        [
            "ft3185_write_refused_model.transcript.json",
            "ftx1_write_rt_extra.transcript.json"
        ]
    );
    assert_eq!(
        not_expressible,
        ["ftx1_write_refused_backup_dir_missing.transcript.json"]
    );
    assert!(written >= 4, "writes that completed: {written}");
}

#[test]
fn a_wrong_confirmation_sends_nothing_even_on_a_radio_that_allows_writes() {
    let path = conformance().join("protocol/ftx1_write_ok.transcript.json");
    let t = Transcript::from_file(&path, false).unwrap();
    let service = service_for(Radio::Ftx1, &path);
    let dir = scratch("typed");
    service.set_backup_dir(&dir).unwrap();
    let plan = service
        .write_plan(
            &plan_args(&t.doc),
            "t.bin",
            t.image_arg("target").unwrap().clone(),
        )
        .unwrap();
    for typed in ["", "ftx1", "FT-3185", "FTX-1 ", "write"] {
        let e = service
            .write(
                &WriteArgs {
                    plan_id: plan.plan_id.clone().unwrap(),
                    confirmation: typed.into(),
                },
                &mut |_| panic!("no progress: nothing was sent"),
            )
            .unwrap_err();
        assert!(e.to_string().contains("nothing was sent"), "{typed:?}: {e}");
    }
    assert!(backups_in(&dir).is_empty());
    // the plan is still good: the right words write
    let out = service
        .write(
            &WriteArgs {
                plan_id: plan.plan_id.unwrap(),
                confirmation: "FTX-1".into(),
            },
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(out.status, "completed");
    assert_eq!(backups_in(&dir).len(), 1);
}
