//! Captures: every frame of a session, both ways, with time stamps, in the transcript format of `conformance/protocol/`
//! (`spec/schema/protocol_transcript.schema.json`; an event may carry `t_ms`, the milliseconds since the port was opened).
//! And the decoder that lists the frames of a capture or transcript with the gate's verdict on every host frame.

use std::collections::BTreeSet;
use std::time::Duration;

use jayt_core::protocol::gate::{Gate, Path};
use serde_json::{json, Map, Value};

use crate::hex;

pub use crate::hex::sha256 as sha256_hex;
use crate::transcript::Transcript;

/// One frame (or the end of the line) of a session.
#[derive(Debug, Clone, PartialEq)]
pub struct CapEvent {
    pub host: bool,
    /// Time on the transport's clock.
    pub t: Duration,
    pub data: Vec<u8>,
    /// The gate entry that admitted a host frame.
    pub entry: Option<String>,
    /// A host write that failed because the radio had gone.
    pub lost: bool,
    pub disconnect: bool,
}

/// The recorder the driver writes to.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Capture {
    events: Vec<CapEvent>,
}

impl Capture {
    pub fn new() -> Capture {
        Capture::default()
    }

    pub fn events(&self) -> &[CapEvent] {
        &self.events
    }

    /// A frame the host wrote, admitted by `entry`.
    pub fn host(&mut self, t: Duration, data: &[u8], entry: &str) {
        self.events.push(CapEvent {
            host: true,
            t,
            data: data.to_vec(),
            entry: Some(entry.to_owned()),
            lost: false,
            disconnect: false,
        });
    }

    /// A host write that failed.
    pub fn host_lost(&mut self, t: Duration, data: &[u8], entry: &str) {
        self.events.push(CapEvent {
            host: true,
            t,
            data: data.to_vec(),
            entry: Some(entry.to_owned()),
            lost: true,
            disconnect: false,
        });
    }

    /// Bytes that arrived.
    pub fn radio(&mut self, t: Duration, data: &[u8]) {
        self.events.push(CapEvent {
            host: false,
            t,
            data: data.to_vec(),
            entry: None,
            lost: false,
            disconnect: false,
        });
    }

    /// The radio went away.
    pub fn disconnect(&mut self, t: Duration) {
        self.events.push(CapEvent {
            host: false,
            t,
            data: Vec::new(),
            entry: None,
            lost: false,
            disconnect: true,
        });
    }

    /// sha256 of the concatenation of all host-to-radio bytes, and of all radio-to-host bytes, in event order.
    pub fn digests(&self) -> (String, String) {
        let cat = |host: bool| {
            let all: Vec<u8> = self
                .events
                .iter()
                .filter(|e| e.host == host)
                .flat_map(|e| e.data.iter().copied())
                .collect();
            hex::sha256(&all)
        };
        (cat(true), cat(false))
    }
}

/// What the capture is a capture of.
#[derive(Debug, Clone, PartialEq)]
pub struct Meta {
    pub radio: String,
    /// The sequence key (`jayt_read`).
    pub sequence: String,
    /// `read` or `write`: the path the host frames were gated on.
    pub path: String,
    pub opt_ins: Vec<String>,
    /// The arguments of the call.
    pub args: Value,
}

/// How the session ended (the `outcome` of the transcript format).
#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    pub status: String,
    pub reason: Option<String>,
    pub image_sha256: Option<String>,
    pub details: Value,
}

fn ms(t: Duration) -> f64 {
    (t.as_secs_f64() * 1_000_000.0).round() / 1000.0
}

impl Capture {
    /// The capture as a transcript document with time stamps.
    pub fn to_document(&self, meta: &Meta, outcome: &Outcome) -> Value {
        let events: Vec<Value> = self
            .events
            .iter()
            .map(|e| {
                let mut o = Map::new();
                o.insert("dir".into(), json!(if e.host { "h2r" } else { "r2h" }));
                o.insert(
                    "label".into(),
                    json!(match (&e.entry, e.disconnect) {
                        (Some(entry), _) => entry.as_str(),
                        (None, true) => "disconnect",
                        (None, false) => "rx",
                    }),
                );
                if let Some(entry) = &e.entry {
                    o.insert("entry".into(), json!(entry));
                }
                if e.disconnect {
                    o.insert("event".into(), json!("disconnect"));
                } else {
                    o.insert("hex".into(), json!(hex::encode(&e.data)));
                }
                if e.lost {
                    o.insert("lost".into(), json!(true));
                }
                o.insert("t_ms".into(), json!(ms(e.t)));
                Value::Object(o)
            })
            .collect();
        let (h2r, r2h) = self.digests();
        json!({
            "scenario": "capture",
            "radio": meta.radio,
            "sequence": meta.sequence,
            "path": meta.path,
            "opt_ins": meta.opt_ins,
            "doc": "Recorded by jayt-serial: every frame both ways; t_ms is the time since the port was opened.",
            "images": {},
            "host": {"call": "read", "args": meta.args},
            "radio_config": {},
            "events": events,
            "outcome": {
                "status": outcome.status,
                "reason": outcome.reason,
                "image_sha256": outcome.image_sha256,
                "radio_image_sha256": outcome.image_sha256,
                "details": outcome.details,
            },
            "frames_sha256": {"h2r": h2r, "r2h": r2h},
        })
    }
}

// ---- decoding ------------------------------------------------------------------------------------------------------

/// The gate's verdict on a host frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Admitted by this entry (`R4`, `W1`, ...).
    Admitted(String),
    /// Refused, with the gate's words.
    Refused(String),
    /// Not judged: the frame is an FT-3185 clone data frame of a write and the gate needs the target image to compare
    /// it with (`equals_target`), which the decoder was not given. The text says what is missing.
    NotCheckable(String),
}

/// One event of a capture or transcript, decoded.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedFrame {
    pub index: usize,
    pub host: bool,
    pub t_ms: Option<f64>,
    pub label: String,
    pub data: Vec<u8>,
    pub lost: bool,
    pub disconnect: bool,
    /// Host frames only (and not those whose bytes are unavailable).
    pub verdict: Option<Verdict>,
    /// The entry the document records for a host frame.
    pub recorded_entry: Option<String>,
    pub unavailable: Option<String>,
}

impl DecodedFrame {
    /// The recorded entry and the gate's entry disagree (or the gate refuses a frame the document says was admitted).
    pub fn disagrees(&self) -> bool {
        match (&self.verdict, &self.recorded_entry) {
            (Some(Verdict::Admitted(e)), Some(r)) => e != r,
            (Some(Verdict::Refused(_)), Some(_)) => true,
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Decoded {
    pub radio: String,
    pub path: String,
    pub opt_ins: Vec<String>,
    pub frames: Vec<DecodedFrame>,
    /// A fact the reader of the listing needs (for example that the clone target image was not available).
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("capture: {0}")]
pub struct DecodeError(pub String);

/// Decode a transcript or capture: build the gate it names and judge every host frame with it.
pub fn decode_document(t: &Transcript) -> Result<Decoded, DecodeError> {
    decode_document_with(t, None)
}

/// As [`decode_document`], with the radio image the write was made for when the file does not carry it (`jayt capture
/// decode --target`). The file's own target wins. Without any target, the data frames of an FT-3185 write are
/// [`Verdict::NotCheckable`] and every other frame is judged as usual.
pub fn decode_document_with(t: &Transcript, target: Option<&[u8]>) -> Result<Decoded, DecodeError> {
    let path = match t.path() {
        "read" => Path::Read,
        "write" => Path::Write,
        other => return Err(DecodeError(format!("path {other:?} is not read or write"))),
    };
    let opt_ins: BTreeSet<String> = t.opt_ins();
    let target = t.image_arg("target").map(Vec::as_slice).or(target);
    let mut notes = Vec::new();
    let clone_write = t.radio() == "ft3185" && path == Path::Write;
    if clone_write && target.is_none() {
        notes.push(
            "the clone target image is not available: data frames cannot be matched against it (give --target FILE)"
                .to_owned(),
        );
    }
    let gate =
        Gate::load(t.radio(), path, &opt_ins, target).map_err(|e| DecodeError(e.to_string()))?;
    let frames = t
        .events
        .iter()
        .enumerate()
        .map(|(index, e)| {
            let verdict = (e.host && e.unavailable.is_none()).then(|| match gate.check(&e.data) {
                Ok(entry) => Verdict::Admitted(entry),
                // a clone data frame (opcode 0x52) cannot be judged without the image it must equal
                Err(_)
                    if clone_write
                        && target.is_none()
                        && e.data.first() == Some(&jayt_core::protocol::gate::HOST_DATA_OPCODE) =>
                {
                    Verdict::NotCheckable("not checkable without --target".to_owned())
                }
                Err(r) => Verdict::Refused(r.to_string()),
            });
            DecodedFrame {
                index,
                host: e.host,
                t_ms: e.t_ms,
                label: e.label.clone(),
                data: e.data.clone(),
                lost: e.lost,
                disconnect: e.disconnect,
                verdict,
                recorded_entry: e.entry.clone(),
                unavailable: e.unavailable.clone(),
            }
        })
        .collect();
    Ok(Decoded {
        radio: t.radio().to_owned(),
        path: t.path().to_owned(),
        opt_ins: opt_ins.into_iter().collect(),
        frames,
        notes,
    })
}

impl Decoded {
    /// Host frames the gate refuses (or admits under another entry than recorded).
    pub fn problems(&self) -> usize {
        self.frames
            .iter()
            .filter(|f| matches!(f.verdict, Some(Verdict::Refused(_))) || f.disagrees())
            .count()
    }

    pub fn to_json(&self) -> Value {
        let frames: Vec<Value> = self
            .frames
            .iter()
            .map(|f| {
                let mut o = Map::new();
                o.insert("index".into(), json!(f.index));
                o.insert("dir".into(), json!(if f.host { "h2r" } else { "r2h" }));
                if let Some(t) = f.t_ms {
                    o.insert("t_ms".into(), json!(t));
                }
                o.insert("label".into(), json!(f.label));
                o.insert("length".into(), json!(f.data.len()));
                o.insert("hex".into(), json!(hex::encode(&f.data)));
                o.insert("ascii".into(), json!(ascii(&f.data)));
                if f.lost {
                    o.insert("lost".into(), json!(true));
                }
                if f.disconnect {
                    o.insert("disconnect".into(), json!(true));
                }
                match &f.verdict {
                    Some(Verdict::Admitted(e)) => {
                        o.insert("gate".into(), json!({"verdict": "admitted", "entry": e}));
                    }
                    Some(Verdict::Refused(r)) => {
                        o.insert("gate".into(), json!({"verdict": "refused", "reason": r}));
                    }
                    Some(Verdict::NotCheckable(r)) => {
                        o.insert(
                            "gate".into(),
                            json!({"verdict": "not_checkable", "reason": r}),
                        );
                    }
                    None => {}
                }
                if let Some(e) = &f.recorded_entry {
                    o.insert("recorded_entry".into(), json!(e));
                }
                if let Some(u) = &f.unavailable {
                    o.insert("unavailable".into(), json!(u));
                }
                Value::Object(o)
            })
            .collect();
        json!({
            "radio": self.radio,
            "path": self.path,
            "opt_ins": self.opt_ins,
            "frames": frames,
            "refused_or_mismatched": self.problems(),
            "notes": self.notes,
        })
    }
}

/// Printable ASCII of the bytes, `.` for the rest.
pub fn ascii(data: &[u8]) -> String {
    data.iter()
        .map(|&b| {
            if (0x20..0x7f).contains(&b) {
                char::from(b)
            } else {
                '.'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta() -> Meta {
        Meta {
            radio: "ftx1".into(),
            sequence: "jayt_read".into(),
            path: "read".into(),
            opt_ins: vec![],
            args: json!({"plan": "none"}),
        }
    }

    fn outcome() -> Outcome {
        Outcome {
            status: "completed".into(),
            reason: None,
            image_sha256: None,
            details: json!({}),
        }
    }

    #[test]
    fn the_document_lists_every_event_with_a_time_stamp() {
        let mut c = Capture::new();
        c.host(Duration::from_millis(5), b"ID;", "R1");
        c.radio(Duration::from_micros(7_500), b"ID0840;");
        c.host_lost(Duration::from_secs(2), b"VE0;", "R2");
        c.disconnect(Duration::from_secs(3));
        assert_eq!(c.events().len(), 4);
        let d = c.to_document(&meta(), &outcome());
        let ev = d["events"].as_array().unwrap();
        assert_eq!(ev[0]["dir"], "h2r");
        assert_eq!(ev[0]["entry"], "R1");
        assert_eq!(ev[0]["label"], "R1");
        assert_eq!(ev[0]["hex"], "49 44 3b");
        assert_eq!(ev[0]["t_ms"], 5.0);
        assert_eq!(ev[1]["label"], "rx");
        assert_eq!(ev[1]["t_ms"], 7.5);
        assert_eq!(ev[2]["lost"], true);
        assert_eq!(ev[3]["event"], "disconnect");
        assert_eq!(ev[3]["label"], "disconnect");
        assert!(ev[3].get("hex").is_none());
        assert_eq!(d["scenario"], "capture");
        assert_eq!(d["outcome"]["status"], "completed");
        let (h, r) = c.digests();
        assert_eq!(d["frames_sha256"]["h2r"], h);
        assert_eq!(d["frames_sha256"]["r2h"], r);
        assert_ne!(h, r);
    }

    #[test]
    fn a_capture_decodes_back_with_verdicts() {
        let mut c = Capture::new();
        c.host(Duration::ZERO, b"ID;", "R1");
        c.radio(Duration::from_millis(3), b"ID0840;");
        c.host(Duration::from_millis(9), b"MD0;", "R1"); // a plausible-looking frame; the verdict is the gate's
        let doc = c.to_document(&meta(), &outcome());
        let t = Transcript::from_value(doc, None, false).unwrap();
        let d = decode_document(&t).unwrap();
        assert_eq!(d.frames.len(), 3);
        assert_eq!(d.frames[0].verdict, Some(Verdict::Admitted("R1".into())));
        assert!(!d.frames[0].disagrees());
        assert_eq!(d.frames[1].verdict, None);
        assert_eq!(d.frames[1].t_ms, Some(3.0));
        let j = d.to_json();
        assert_eq!(j["frames"][0]["gate"]["verdict"], "admitted");
        assert_eq!(j["frames"][1]["ascii"], "ID0840;");
        assert_eq!(j["refused_or_mismatched"], d.problems());
    }

    #[test]
    fn refused_frames_and_disagreements_count_as_problems() {
        let doc = json!({"radio": "ftx1", "path": "read", "opt_ins": [], "events": [
            // a set form of a CAT command is no read
            {"dir": "h2r", "label": "x", "entry": "R1", "hex": "46 41 31 3b"},
            {"dir": "h2r", "label": "y", "hex": "49 44 3b"},
            {"dir": "h2r", "label": "z", "entry": "ZZ", "hex": "49 44 3b"}]});
        let t = Transcript::from_value(doc, None, false).unwrap();
        let d = decode_document(&t).unwrap();
        assert!(matches!(d.frames[0].verdict, Some(Verdict::Refused(_))));
        assert!(d.frames[0].disagrees());
        assert!(matches!(d.frames[1].verdict, Some(Verdict::Admitted(_))));
        assert!(!d.frames[1].disagrees());
        assert!(d.frames[2].disagrees());
        assert_eq!(d.problems(), 2);
        let j = d.to_json();
        assert_eq!(j["frames"][0]["gate"]["verdict"], "refused");
        assert_eq!(j["frames"][2]["recorded_entry"], "ZZ");
    }

    #[test]
    fn unavailable_blocks_have_no_verdict_and_bad_documents_are_errors() {
        let doc = json!({"radio": "ftx1", "path": "write", "opt_ins": [], "images": {"a": {"path": "nope", "sha256": "0"}},
            "events": [{"dir": "h2r", "label": "blk", "entry": "W1", "block": {"frame": "a0w_request", "addr": 0, "len": 4, "key": 1, "data": "a"}}]});
        let t = Transcript::from_value(doc, None, true).unwrap();
        let d = decode_document(&t).unwrap();
        assert_eq!(d.frames[0].verdict, None);
        assert!(!d.frames[0].disagrees());
        assert!(d.to_json()["frames"][0]["unavailable"].is_string());

        let bad_path = json!({"radio": "ftx1", "path": "operate", "events": []});
        let t = Transcript::from_value(bad_path, None, false).unwrap();
        assert!(decode_document(&t).is_err());
        let bad_radio = json!({"radio": "ft991", "path": "read", "events": []});
        let t = Transcript::from_value(bad_radio, None, false).unwrap();
        assert!(decode_document(&t).is_err());
        let bad_opt = json!({"radio": "ftx1", "path": "read", "opt_ins": ["nope"], "events": []});
        let t = Transcript::from_value(bad_opt, None, false).unwrap();
        assert!(decode_document(&t).is_err());
    }

    #[test]
    fn a_clone_write_without_its_target_says_so() {
        let doc = json!({"radio": "ft3185", "path": "write", "opt_ins": [], "events": []});
        let t = Transcript::from_value(doc, None, false).unwrap();
        let d = decode_document(&t).unwrap();
        assert_eq!(d.notes.len(), 1);
    }

    #[test]
    fn ascii_masks_unprintable_bytes() {
        assert_eq!(ascii(b"A\x00\xffB;"), "A..B;");
    }
}
