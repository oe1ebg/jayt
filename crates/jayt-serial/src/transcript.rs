//! Reading a transcript or a capture (`spec/schema/protocol_transcript.schema.json`) into events with their bytes.
//!
//! A frame is `hex`, or a `block` the reader rebuilds from a named image with the keyed-frame rules of the spec (so a
//! 1035-byte block is not repeated as hex). Named images are files under `conformance/` (checked against their digest)
//! or patches of another image.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use jayt_core::protocol::frames::Ftx1Frames;
use serde_json::Value;

use crate::hex;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("transcript: {0}")]
pub struct TranscriptError(pub String);

fn bad(what: impl Into<String>) -> TranscriptError {
    TranscriptError(what.into())
}

/// One event of a transcript, bytes expanded.
#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    /// `h2r` (host to radio); else `r2h`.
    pub host: bool,
    pub label: String,
    /// The gate entry the transcript names for a host frame.
    pub entry: Option<String>,
    pub data: Vec<u8>,
    /// A host write that failed because the radio had gone.
    pub lost: bool,
    /// A radio event without bytes: the radio goes away.
    pub disconnect: bool,
    /// Milliseconds since the port was opened (captures only).
    pub t_ms: Option<f64>,
    /// Why `data` is empty although the event is a block (the image could not be loaded; lenient reading only).
    pub unavailable: Option<String>,
}

/// A parsed transcript: the document, its named images and its events.
#[derive(Debug, Clone)]
pub struct Transcript {
    pub doc: Value,
    pub images: BTreeMap<String, Vec<u8>>,
    pub events: Vec<Event>,
}

/// Resolve the named images of `doc`. Images that cannot be loaded are reported in the second list.
fn load_images(
    doc: &Value,
    conformance: Option<&Path>,
) -> (BTreeMap<String, Vec<u8>>, BTreeMap<String, String>) {
    fn get(
        defs: &Value,
        name: &str,
        conformance: Option<&Path>,
        out: &mut BTreeMap<String, Vec<u8>>,
        depth: usize,
    ) -> Result<(), String> {
        if out.contains_key(name) {
            return Ok(());
        }
        if depth > 16 {
            return Err(format!("image {name}: derivation loop"));
        }
        let d = defs
            .get(name)
            .ok_or_else(|| format!("image {name} is not defined"))?;
        let bytes = if let Some(p) = d.get("path").and_then(Value::as_str) {
            let root =
                conformance.ok_or_else(|| format!("image {name}: no conformance directory"))?;
            fs::read(root.join(p)).map_err(|e| format!("image {name}: {p}: {e}"))?
        } else {
            let base = d
                .get("from")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("image {name}: neither path nor from"))?;
            get(defs, base, conformance, out, depth + 1)?;
            let mut b = out[base].clone();
            for patch in d
                .get("patches")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let raw =
                    hex::decode(patch.get("hex").and_then(Value::as_str).unwrap_or_default())?;
                let at = patch
                    .get("offset")
                    .and_then(Value::as_u64)
                    .and_then(|n| usize::try_from(n).ok())
                    .ok_or_else(|| format!("image {name}: patch without offset"))?;
                let end = at
                    .checked_add(raw.len())
                    .filter(|e| *e <= b.len())
                    .ok_or_else(|| format!("image {name}: patch beyond the image"))?;
                b[at..end].copy_from_slice(&raw);
            }
            b
        };
        let want = d.get("sha256").and_then(Value::as_str).unwrap_or_default();
        if hex::sha256(&bytes) != want {
            return Err(format!("image {name}: digest differs from the transcript"));
        }
        out.insert(name.to_owned(), bytes);
        Ok(())
    }
    let mut images = BTreeMap::new();
    let mut errors = BTreeMap::new();
    if let Some(defs) = doc.get("images").and_then(Value::as_object) {
        for name in defs.keys() {
            if let Err(e) = get(
                doc.get("images").unwrap_or(&Value::Null),
                name,
                conformance,
                &mut images,
                0,
            ) {
                errors.insert(name.clone(), e);
            }
        }
    }
    (images, errors)
}

fn block_bytes(
    ev: &Value,
    images: &BTreeMap<String, Vec<u8>>,
    errors: &BTreeMap<String, String>,
) -> Result<Vec<u8>, String> {
    let b = ev.get("block").ok_or("no block")?;
    let num = |k: &str| b.get(k).and_then(Value::as_u64);
    let (addr, len, key) = (
        num("addr").ok_or("block without addr")?,
        num("len").ok_or("block without len")?,
        num("key").ok_or("block without key")?,
    );
    let name = b
        .get("data")
        .and_then(Value::as_str)
        .ok_or("block without data")?;
    let mut image = match (images.get(name), errors.get(name)) {
        (Some(i), _) => i.clone(),
        (None, Some(e)) => return Err(e.clone()),
        (None, None) => return Err(format!("image {name} is not defined")),
    };
    let f = Ftx1Frames::load().map_err(|e| e.to_string())?;
    if image.len() < f.end_limit {
        image.resize(f.end_limit, 0xFF);
    }
    let (addr, len) = (
        usize::try_from(addr).map_err(|_| "addr")?,
        usize::try_from(len).map_err(|_| "len")?,
    );
    let data = image
        .get(addr..addr.saturating_add(len))
        .ok_or("block beyond the image")?;
    let key = u8::try_from(key).map_err(|_| "key")?;
    match b.get("frame").and_then(Value::as_str) {
        Some("a0r_answer") => Ok(f.a0r_answer(
            u32::try_from(addr).map_err(|_| "addr")?,
            u16::try_from(len).map_err(|_| "len")?,
            data,
            key,
            true,
        )),
        Some("a0w_request") => {
            Ok(f.a0w_request(u32::try_from(addr).map_err(|_| "addr")?, data, key))
        }
        other => Err(format!("block frame {other:?}")),
    }
}

impl Transcript {
    /// Read a document. `conformance` is the directory image paths are relative to. With `lenient`, a block whose image
    /// cannot be loaded becomes an event without bytes (and `unavailable` set) instead of an error.
    pub fn from_value(
        doc: Value,
        conformance: Option<&Path>,
        lenient: bool,
    ) -> Result<Transcript, TranscriptError> {
        for k in ["radio", "path", "events"] {
            if doc.get(k).is_none() {
                return Err(bad(format!("no {k:?}")));
            }
        }
        let (images, errors) = load_images(&doc, conformance);
        let mut events = Vec::new();
        for (i, e) in doc["events"]
            .as_array()
            .ok_or_else(|| bad("events is not a list"))?
            .iter()
            .enumerate()
        {
            let disconnect = e.get("event").and_then(Value::as_str) == Some("disconnect");
            let mut unavailable = None;
            let data = if disconnect {
                Vec::new()
            } else if let Some(h) = e.get("hex").and_then(Value::as_str) {
                hex::decode(h).map_err(|m| bad(format!("event {i}: {m}")))?
            } else {
                match block_bytes(e, &images, &errors) {
                    Ok(d) => d,
                    Err(m) if lenient => {
                        unavailable = Some(m);
                        Vec::new()
                    }
                    Err(m) => return Err(bad(format!("event {i}: {m}"))),
                }
            };
            events.push(Event {
                host: e.get("dir").and_then(Value::as_str) == Some("h2r"),
                label: e
                    .get("label")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                entry: e.get("entry").and_then(Value::as_str).map(str::to_owned),
                data,
                lost: e.get("lost").and_then(Value::as_bool).unwrap_or(false),
                disconnect,
                t_ms: e.get("t_ms").and_then(Value::as_f64),
                unavailable,
            });
        }
        Ok(Transcript {
            doc,
            images,
            events,
        })
    }

    /// Read the file at `path`; the conformance directory is the parent of the directory that holds the file
    /// (`conformance/protocol/x.transcript.json`).
    pub fn from_file(path: &Path, lenient: bool) -> Result<Transcript, TranscriptError> {
        let bytes = fs::read(path).map_err(|e| bad(format!("{}: {e}", path.display())))?;
        let doc: Value =
            serde_json::from_slice(&bytes).map_err(|e| bad(format!("{}: {e}", path.display())))?;
        let conformance = path
            .canonicalize()
            .ok()
            .and_then(|p| p.parent()?.parent().map(Path::to_path_buf));
        Transcript::from_value(doc, conformance.as_deref(), lenient)
    }

    pub fn radio(&self) -> &str {
        self.doc["radio"].as_str().unwrap_or_default()
    }

    /// `read` or `write`: the path every host frame is gated on.
    pub fn path(&self) -> &str {
        self.doc["path"].as_str().unwrap_or_default()
    }

    pub fn opt_ins(&self) -> BTreeSet<String> {
        self.doc
            .get("opt_ins")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|o| o.as_str().map(str::to_owned))
            .collect()
    }

    /// The bytes of the image a host argument names (`{"$image": name}`).
    pub fn image_arg(&self, key: &str) -> Option<&Vec<u8>> {
        let name = self
            .doc
            .pointer(&format!("/host/args/{key}/$image"))?
            .as_str()?;
        self.images.get(name)
    }

    /// The one-byte keys the host used in the block frames of a recorded FTX-1 write, in order: the keys of the block
    /// writes (`A0W`) and, after `PS9`, those of the read-back reads (`A0R`). A replay that is to send the recorded
    /// frames must use these keys.
    pub fn recorded_write_keys(&self) -> Vec<u8> {
        let mut keys = Vec::new();
        let mut powered = false;
        for e in self.events.iter().filter(|e| e.host) {
            if e.data.starts_with(b"A0W") {
                keys.extend(e.data.get(3));
            } else if e.label == "PS9" {
                powered = true;
            } else if powered && e.data.starts_with(b"A0R") {
                keys.extend(e.data.get(3));
            }
        }
        keys
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sha(b: &[u8]) -> String {
        hex::sha256(b)
    }

    #[test]
    fn hex_and_disconnect_events() {
        let doc = json!({"radio": "ftx1", "path": "read", "opt_ins": ["p105"], "events": [
            {"dir": "h2r", "label": "ID", "entry": "R1", "hex": "49 44 3b", "t_ms": 1.5},
            {"dir": "h2r", "label": "ID", "hex": "49 44 3b", "lost": true},
            {"dir": "r2h", "label": "gone", "event": "disconnect"}]});
        let t = Transcript::from_value(doc, None, false).unwrap();
        assert_eq!(
            (t.radio(), t.path(), t.opt_ins().len()),
            ("ftx1", "read", 1)
        );
        assert_eq!(t.events[0].data, b"ID;");
        assert_eq!(t.events[0].t_ms, Some(1.5));
        assert_eq!(t.events[0].entry.as_deref(), Some("R1"));
        assert!(t.events[1].lost && t.events[1].host);
        assert!(t.events[2].disconnect && !t.events[2].host);
    }

    #[test]
    fn malformed_documents() {
        assert!(Transcript::from_value(json!({}), None, false).is_err());
        let d = json!({"radio": "ftx1", "path": "read", "events": 5});
        assert!(Transcript::from_value(d, None, false).is_err());
        let d = json!({"radio": "ftx1", "path": "read", "events": [{"dir": "h2r", "hex": "4"}]});
        assert!(Transcript::from_value(d, None, false).is_err());
    }

    fn block_doc(sha256: &str, with_path: bool) -> Value {
        let img = if with_path {
            json!({"path": "nonexistent/base.bin", "sha256": sha256})
        } else {
            json!({"from": "base", "patches": [{"offset": 0, "hex": "01"}], "sha256": sha256})
        };
        json!({"radio": "ftx1", "path": "read", "images": {"base": img, "p": {"from": "base", "patches": [{"offset": 1, "hex": "02"}], "sha256": sha256}},
               "events": [{"dir": "r2h", "label": "blk", "block": {"frame": "a0r_answer", "addr": 0, "len": 4, "key": 7, "data": "p"}}],
               "host": {"call": "read", "args": {"target": {"$image": "p"}}}})
    }

    #[test]
    fn an_unloadable_image_is_an_error_or_a_gap() {
        let d = block_doc(&sha(b"x"), true);
        assert!(Transcript::from_value(d.clone(), None, false).is_err());
        let t = Transcript::from_value(d, None, true).unwrap();
        assert!(t.events[0].data.is_empty());
        assert!(t.events[0].unavailable.as_ref().unwrap().contains("base"));
        assert!(t.image_arg("target").is_none());
    }

    #[test]
    fn images_derive_by_patching_and_blocks_expand() {
        // base is a file; write one into a temporary conformance directory
        let dir = std::env::temp_dir().join(format!("jayt-serial-tr-{}", std::process::id()));
        fs::create_dir_all(dir.join("x")).unwrap();
        let base = vec![0u8; 8];
        fs::write(dir.join("x/base.bin"), &base).unwrap();
        let mut p = base.clone();
        p[1] = 2;
        let doc = json!({"radio": "ftx1", "path": "read",
            "images": {"base": {"path": "x/base.bin", "sha256": sha(&base)},
                        "p": {"from": "base", "patches": [{"offset": 1, "hex": "02"}], "sha256": sha(&p)}},
            "events": [{"dir": "r2h", "label": "blk", "block": {"frame": "a0r_answer", "addr": 0, "len": 4, "key": 7, "data": "p"}},
                       {"dir": "h2r", "label": "blk", "block": {"frame": "a0w_request", "addr": 0, "len": 4, "key": 7, "data": "p"}}],
            "host": {"call": "read", "args": {"target": {"$image": "p"}}}});
        let t = Transcript::from_value(doc.clone(), Some(&dir), false).unwrap();
        assert_eq!(t.image_arg("target"), Some(&p));
        assert!(t.events[0].data.starts_with(b"A0R"));
        assert!(t.events[1].data.starts_with(b"A0W"));
        // a wrong digest, a patch beyond the image, a missing base and a loop are refused
        let mut bad_sha = doc.clone();
        bad_sha["images"]["p"]["sha256"] = json!(sha(b"other"));
        assert!(Transcript::from_value(bad_sha, Some(&dir), false).is_err());
        let mut beyond = doc.clone();
        beyond["images"]["p"]["patches"][0]["offset"] = json!(100);
        assert!(Transcript::from_value(beyond, Some(&dir), false).is_err());
        let mut lp = doc.clone();
        lp["images"]["base"] = json!({"from": "p", "patches": [], "sha256": sha(&base)});
        assert!(Transcript::from_value(lp, Some(&dir), false).is_err());
        let mut nobase = doc.clone();
        nobase["images"]["p"]["from"] = json!("ghost");
        assert!(Transcript::from_value(nobase, Some(&dir), false).is_err());
        let mut neither = doc.clone();
        neither["images"]["p"] = json!({"sha256": sha(&p)});
        assert!(Transcript::from_value(neither, Some(&dir), false).is_err());
        let mut nopatch_offset = doc.clone();
        nopatch_offset["images"]["p"]["patches"][0] = json!({"hex": "02"});
        assert!(Transcript::from_value(nopatch_offset, Some(&dir), false).is_err());
        for (k, v) in [
            ("frame", json!("zzz")),
            ("addr", json!(1_000_000)),
            ("data", json!("ghost")),
            ("key", json!(300)),
        ] {
            let mut d = doc.clone();
            d["events"][0]["block"][k] = v;
            assert!(Transcript::from_value(d, Some(&dir), false).is_err(), "{k}");
        }
        for k in ["addr", "len", "key", "data"] {
            let mut d = doc.clone();
            d["events"][0]["block"].as_object_mut().unwrap().remove(k);
            assert!(Transcript::from_value(d, Some(&dir), false).is_err(), "{k}");
        }
        let mut d = doc.clone();
        d["events"][0].as_object_mut().unwrap().remove("block");
        assert!(Transcript::from_value(d, Some(&dir), false).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn from_file_reports_unreadable_and_invalid_files() {
        let dir = std::env::temp_dir().join(format!("jayt-serial-tf-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        assert!(Transcript::from_file(&dir.join("missing.json"), false).is_err());
        fs::write(dir.join("x.json"), b"not json").unwrap();
        assert!(Transcript::from_file(&dir.join("x.json"), false).is_err());
        let doc = json!({"radio": "ft3185", "path": "read", "events": []});
        fs::write(dir.join("y.json"), doc.to_string()).unwrap();
        let t = Transcript::from_file(&dir.join("y.json"), false).unwrap();
        assert_eq!(t.radio(), "ft3185");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_keys_of_a_recorded_write_are_the_block_keys_in_order() {
        // A0W frames carry their key at offset 3; A0R reads count only after PS9 (the read-back)
        let doc = json!({"radio": "ftx1", "path": "write", "opt_ins": [], "events": [
            {"dir": "h2r", "label": "backup read", "hex": "41 30 52 11 00 00 00 00"},
            {"dir": "h2r", "label": "block", "hex": "41 30 57 21 00 00 00 00"},
            {"dir": "h2r", "label": "block", "hex": "41 30 57 22 00 00 00 00"},
            {"dir": "r2h", "label": "ack", "hex": "41 30 57 99"},
            {"dir": "h2r", "label": "PS9", "hex": "50 53 39 3b"},
            {"dir": "h2r", "label": "read-back", "hex": "41 30 52 31 00 00 00 00"},
            {"dir": "h2r", "label": "ID request", "hex": "49 44 3b"}
        ]});
        let t = Transcript::from_value(doc, None, false).unwrap();
        assert_eq!(t.recorded_write_keys(), [0x21, 0x22, 0x31]);
    }
}
