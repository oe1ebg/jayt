//! Integration tier for the protocol layer (SPEC R22): the shared conformance corpus of `conformance/protocol/` against
//! the frame codecs and the protocol gate.
//!
//! * `frames.json`: every example frame parses and builds back identically, and the gate says what the fixture says.
//! * the transcripts: every host frame of every transcript passes the gate of the transcript's path and opt-ins, and the
//!   gate names the entry the transcript names; the frames rebuilt by the codecs hash to the recorded digests.
//! * `gate_decisions.json`: a fixed-seed corpus of random and mutated frames; the Rust gate decides exactly as the
//!   reference gate recorded (admit with the same entry id, or refuse).
//!
//! Run with `cargo test -p jayt-core --features integration`.
#![cfg(feature = "integration")]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use jayt_core::protocol::frames::{Ft3185Frames, Ftx1Frames};
use jayt_core::protocol::gate::{Gate, Path as GatePath};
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

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn path_of(s: &str) -> GatePath {
    match s {
        "read" => GatePath::Read,
        "write" => GatePath::Write,
        other => panic!("path {other}"),
    }
}

fn opt_set(v: &Value) -> BTreeSet<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|o| o.as_str().unwrap().to_owned())
        .collect()
}

// ---- frames.json -----------------------------------------------------------------------------------------------------

fn field(f: &Value, name: &str) -> u64 {
    f["fields"][name]
        .as_u64()
        .unwrap_or_else(|| panic!("fields.{name}"))
}

/// The target image a clone data fixture is checked against: zeros with the frame's data at its address.
fn clone_target(t: &Ft3185Frames, frame: &[u8]) -> Vec<u8> {
    let d = t.parse_data(frame).unwrap();
    let mut image = vec![0; t.image_size];
    image[usize::from(d.address)..usize::from(d.address) + d.data.len()].copy_from_slice(&d.data);
    image
}

#[test]
fn frame_fixtures_parse_build_and_pass_the_gate_as_recorded() {
    let doc = read_json(&conformance().join("protocol/frames.json"));
    let fx = Ftx1Frames::load().unwrap();
    let ft = Ft3185Frames::load().unwrap();
    let mut seen = BTreeSet::new();
    for f in doc["frames"].as_array().unwrap() {
        let bytes = hex(f["hex"].as_str().unwrap());
        let radio = f["radio"].as_str().unwrap();
        let kind = f["kind"].as_str().unwrap();
        let valid = f["valid"].as_bool().unwrap();
        seen.insert(format!("{radio}/{kind}/{valid}"));
        let what = format!("{radio} {kind}");
        match (radio, kind) {
            ("ftx1", "a0r_request") => {
                let b = fx.parse_a0r_request(&bytes).unwrap();
                assert_eq!(
                    (u64::from(b.key), u64::from(b.address), u64::from(b.length)),
                    (field(f, "key"), field(f, "address"), field(f, "length")),
                    "{what}"
                );
                assert_eq!(b.valid, valid, "{what}");
                if valid {
                    assert_eq!(fx.a0r_request(b.address, b.length, b.key), bytes, "{what}");
                }
            }
            ("ftx1", "a0w_request") => {
                let b = fx.parse_a0w_request(&bytes).unwrap();
                assert_eq!(
                    (u64::from(b.key), u64::from(b.address), u64::from(b.length)),
                    (field(f, "key"), field(f, "address"), field(f, "length")),
                    "{what}"
                );
                assert_eq!(b.valid, valid, "{what}");
                assert_eq!(
                    fx.a0w_request(b.address, &b.data[..usize::from(b.length)], b.key),
                    bytes,
                    "{what}"
                );
            }
            ("ftx1", "a0w_answer") => {
                let key = fx.parse_a0w_ack(&bytes).unwrap();
                assert_eq!(u64::from(key), field(f, "key"), "{what}");
                assert_eq!(u64::from(fx.ack_plain), field(f, "ack"), "{what}");
                assert_eq!(fx.a0w_ack(key), bytes, "{what}");
            }
            ("ftx1", "a1_request") => assert_eq!(bytes, fx.a1_request, "{what}"),
            ("ftx1", "a2_request") => assert_eq!(bytes, fx.a2_request, "{what}"),
            ("ftx1", "a1_answer") => {
                let usage = fx.parse_a1(&bytes).unwrap();
                assert_eq!(u64::from(usage), field(f, "usage"), "{what}");
                assert_eq!(fx.a1_answer(usage, field(f, "key") as u8), bytes, "{what}");
            }
            ("ftx1", "a2_answer") => {
                let (model, mtx) = fx.parse_a2(&bytes).unwrap();
                assert_eq!(model, f["fields"]["model"].as_str().unwrap(), "{what}");
                assert_eq!(u64::from(mtx), field(f, "mtx_ptn"), "{what}");
                assert_eq!(
                    fx.a2_answer(&model, mtx, field(f, "key") as u8),
                    bytes,
                    "{what}"
                );
            }
            ("ft3185", "start") => assert_eq!(bytes, ft.start, "{what}"),
            ("ft3185", "end") => assert_eq!(bytes, ft.end, "{what}"),
            ("ft3185", "ack") => assert_eq!(bytes, ft.ack, "{what}"),
            ("ft3185", "data") | ("ft3185", "host_data") => {
                let d = ft.parse_data(&bytes).unwrap();
                assert_eq!(
                    (u64::from(d.address), d.data.len() as u64),
                    (field(f, "address"), field(f, "length")),
                    "{what}"
                );
                assert_eq!(d.valid, valid, "{what}");
                if valid {
                    assert_eq!(ft.data_frame(d.address, &d.data, d.opcode), bytes, "{what}");
                }
            }
            ("ft3185", "request") => {
                let r = ft.parse_request(&bytes).unwrap();
                assert_eq!(
                    (u64::from(r.address), u64::from(r.count)),
                    (field(f, "address"), field(f, "count")),
                    "{what}"
                );
                assert_eq!(ft.request(r.address, r.count), bytes, "{what}");
            }
            other => panic!("unknown fixture kind {other:?}"),
        }
        // the gate decision of both paths
        for (name, path) in [("read", GatePath::Read), ("write", GatePath::Write)] {
            let target =
                (radio == "ft3185" && kind == "host_data").then(|| clone_target(&ft, &bytes));
            let gate = Gate::load(radio, path, &BTreeSet::new(), target.as_deref()).unwrap();
            let got = gate.check(&bytes).ok();
            assert_eq!(
                got.as_deref(),
                f["gate"][name].as_str(),
                "{what} on the {name} path"
            );
        }
    }
    assert!(seen.len() >= 14, "{seen:?}");
}

// ---- transcripts -----------------------------------------------------------------------------------------------------

fn load_images(defs: &Value) -> std::collections::HashMap<String, Vec<u8>> {
    fn get(
        name: &str,
        defs: &Value,
        out: &mut std::collections::HashMap<String, Vec<u8>>,
    ) -> Vec<u8> {
        if let Some(b) = out.get(name) {
            return b.clone();
        }
        let d = &defs[name];
        let data = if let Some(p) = d["path"].as_str() {
            fs::read(conformance().join(p)).unwrap()
        } else {
            let mut b = get(d["from"].as_str().unwrap(), defs, out);
            for p in d["patches"].as_array().unwrap() {
                let raw = hex(p["hex"].as_str().unwrap());
                let at = p["offset"].as_u64().unwrap() as usize;
                b[at..at + raw.len()].copy_from_slice(&raw);
            }
            b
        };
        assert_eq!(
            hex_of(&Sha256::digest(&data)),
            d["sha256"].as_str().unwrap(),
            "image {name}"
        );
        out.insert(name.to_owned(), data.clone());
        data
    }
    let mut out = std::collections::HashMap::new();
    for name in defs.as_object().unwrap().keys() {
        get(name, defs, &mut out);
    }
    out
}

/// The bytes of a transcript event: its hex, or the block frame rebuilt from the named image.
fn event_bytes(
    e: &Value,
    fx: &Ftx1Frames,
    images: &std::collections::HashMap<String, Vec<u8>>,
) -> Vec<u8> {
    if let Some(h) = e["hex"].as_str() {
        return hex(h);
    }
    let b = &e["block"];
    let img = &images[b["data"].as_str().unwrap()];
    let addr = b["addr"].as_u64().unwrap() as usize;
    let n = b["len"].as_u64().unwrap() as usize;
    let key = b["key"].as_u64().unwrap() as u8;
    // beyond the image the radio's memory reads as 0xff
    let mut padded = img.clone();
    padded.resize(padded.len().max(fx.end_limit), 0xff);
    let data = &padded[addr..addr + n];
    match b["frame"].as_str().unwrap() {
        "a0r_answer" => fx.a0r_answer(addr as u32, n as u16, data, key, true),
        "a0w_request" => fx.a0w_request(addr as u32, data, key),
        other => panic!("block frame {other}"),
    }
}

#[test]
fn every_host_frame_of_every_transcript_passes_the_gate_with_the_recorded_entry() {
    let fx = Ftx1Frames::load().unwrap();
    let mut names: Vec<PathBuf> = fs::read_dir(conformance().join("protocol"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().ends_with(".transcript.json"))
        .collect();
    names.sort();
    assert!(names.len() >= 30, "{} transcripts", names.len());
    let (mut host_frames, mut radio_frames) = (0usize, 0usize);
    for p in names {
        let t = read_json(&p);
        let name = t["scenario"].as_str().unwrap();
        let radio = t["radio"].as_str().unwrap();
        let images = load_images(&t["images"]);
        let target = t["host"]["args"]["target"]["$image"]
            .as_str()
            .filter(|_| radio == "ft3185")
            .map(|n| images[n].clone());
        let gate = Gate::load(
            radio,
            path_of(t["path"].as_str().unwrap()),
            &opt_set(&t["opt_ins"]),
            target.as_deref(),
        )
        .unwrap();
        let (mut h2r, mut r2h) = (Sha256::new(), Sha256::new());
        for (i, e) in t["events"].as_array().unwrap().iter().enumerate() {
            if e.get("event").is_some() {
                continue;
            }
            let bytes = event_bytes(e, &fx, &images);
            let lost = e["lost"].as_bool().unwrap_or(false);
            if e["dir"] == "h2r" {
                // a lost host frame was still sent by the host, so it went through the gate
                let id = gate
                    .check(&bytes)
                    .unwrap_or_else(|r| panic!("{name} event {i} ({}): {r}", e["label"]));
                assert_eq!(
                    Some(id.as_str()),
                    e["entry"].as_str(),
                    "{name} event {i} ({})",
                    e["label"]
                );
                host_frames += 1;
                if !lost {
                    h2r.update(&bytes);
                }
            } else {
                radio_frames += 1;
                if !lost {
                    r2h.update(&bytes);
                }
                // the codecs read what the radio sent
                if let Some(b) = e.get("block") {
                    let parsed = fx.parse_a0r_answer(&bytes).unwrap();
                    assert!(parsed.valid, "{name} event {i}");
                    assert_eq!(u64::from(parsed.address), b["addr"].as_u64().unwrap());
                    assert_eq!(u64::from(parsed.length), b["len"].as_u64().unwrap());
                    assert_eq!(u64::from(parsed.key), b["key"].as_u64().unwrap());
                }
            }
        }
        assert_eq!(
            hex_of(&h2r.finalize()),
            t["frames_sha256"]["h2r"].as_str().unwrap(),
            "{name}: host frames"
        );
        assert_eq!(
            hex_of(&r2h.finalize()),
            t["frames_sha256"]["r2h"].as_str().unwrap(),
            "{name}: radio frames"
        );
    }
    assert!(
        host_frames > 5000 && radio_frames > 5000,
        "{host_frames} {radio_frames}"
    );
}

// ---- differential corpus -----------------------------------------------------------------------------------------------

#[test]
fn the_rust_gate_decides_as_the_reference_gate_recorded() {
    let doc = read_json(&conformance().join("protocol/gate_decisions.json"));
    let ft = Ft3185Frames::load().unwrap();
    assert!(doc["target_recipe"]["ramp_7_3"].as_str().is_some());
    let ramp: Vec<u8> = (0..ft.image_size).map(|i| (i * 7 + 3) as u8).collect();
    let (mut total, mut admitted) = (0usize, 0usize);
    for radio in ["ftx1", "ft3185"] {
        let section = &doc[radio];
        let gates: Vec<Gate> = section["configs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                let target = c["target"].as_str().map(|r| {
                    assert_eq!(r, "ramp_7_3");
                    ramp.as_slice()
                });
                Gate::load(
                    radio,
                    path_of(c["path"].as_str().unwrap()),
                    &opt_set(&c["opt_ins"]),
                    target,
                )
                .unwrap()
            })
            .collect();
        let frames = section["frames"].as_array().unwrap();
        assert!(frames.len() >= 1000, "{radio}: {} frames", frames.len());
        for (n, f) in frames.iter().enumerate() {
            let bytes = hex(f["hex"].as_str().unwrap());
            for (g, expected) in gates.iter().zip(f["admit"].as_array().unwrap()) {
                let got = g.check(&bytes).ok();
                assert_eq!(
                    got.as_deref(),
                    expected.as_str(),
                    "{radio} frame {n} {} on {:?}",
                    f["hex"]
                        .as_str()
                        .unwrap()
                        .chars()
                        .take(80)
                        .collect::<String>(),
                    g
                );
                total += 1;
                admitted += usize::from(got.is_some());
            }
        }
    }
    assert!(
        total > 40000 && admitted > 5000,
        "{total} decisions, {admitted} admitted"
    );
}
