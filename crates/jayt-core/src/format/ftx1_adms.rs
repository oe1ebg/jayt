//! Format `ftx1_adms`: the ADMS-19 `.FTX-1` file, a .NET BinaryFormatter (MS-NRBF) stream around the FTX-1 radio
//! image. The stream is read as the flat record sequence `spec/ksy/ftx1_adms.ksy` describes (prefix, image,
//! trailer); the image goes to [`super::ftx1_image::decode`], the facts of the container and the comments dictionary
//! become `vendor.adms19`.
//!
//! What lives in code, not in the dictionary (each marked where used): the NRBF record grammar (the `.ksy` is its
//! authority), the names of the members the document needs (`memoryUsage`, `modelCode`, `Version`, `HashSize`,
//! `key`, `value`), the container kind label and the text of the lossless `rebuild.note`.

use std::collections::{HashMap, VecDeque};

use base64::Engine;
use serde_json::{json, Map, Value};

use super::{ftx1_image, walker};
use crate::detect::Detected;
use crate::document::{Decoded, Parsed};
use crate::error::{Error, Result};

const FORMAT: &str = "ftx1_adms";
const PREFIX: &str = "ftx1_adms.prefix";
pub(crate) const IMAGE: &str = "ftx1_adms.image";
const TRAILER: &str = "ftx1_adms.trailer";
/// Container kind label of `vendor.adms19.container.kind`.
const KIND: &str = "NRBF (.NET BinaryFormatter)";
/// Text of `vendor.adms19.rebuild.note`.
const REBUILD_NOTE: &str = "raw container bytes around the image; reused verbatim by the builder while the container fields above are unchanged";
/// The comments dictionary keys.
const COMMENT_KEYS: [&str; 2] = ["MEM-CH", "HOME"];

#[derive(Debug, Clone)]
enum Item {
    Text(String),
    Ref(i32),
    Null(usize),
}

#[derive(Debug, Clone)]
struct Member {
    name: String,
    primitive: Option<u8>,
}

#[derive(Debug, Default)]
pub(crate) struct Stream {
    pub(crate) root_id: i32,
    pub(crate) header_id: i32,
    pub(crate) major: i32,
    pub(crate) minor: i32,
    pub(crate) library: String,
    pub(crate) root_class: String,
    pub(crate) model_code: String,
    pub(crate) memory_usage: u64,
    pub(crate) dict_version: i64,
    pub(crate) hash_size: i64,
    pub(crate) image: Option<(usize, usize)>,
    pub(crate) end: usize,
    strings: HashMap<i32, String>,
    pairs: Vec<(String, i32)>,
    arrays: HashMap<i32, Vec<Item>>,
}

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
    in_trailer: bool,
}

impl Reader<'_> {
    fn region(&self) -> &'static str {
        if self.in_trailer {
            TRAILER
        } else {
            PREFIX
        }
    }

    fn fail(&self, msg: impl Into<String>) -> Error {
        Error::parse(self.pos, self.region(), msg)
    }

    fn take(&mut self, n: usize) -> Result<&[u8]> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.b.len());
        match end {
            Some(e) => {
                let s = &self.b[self.pos..e];
                self.pos = e;
                Ok(s)
            }
            None => Err(self.fail("the stream ends inside a record")),
        }
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn i32(&mut self) -> Result<i32> {
        let b = self.take(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    /// Length-prefixed UTF-8 string (7-bit varint length).
    fn string(&mut self) -> Result<String> {
        let (mut len, mut shift) = (0usize, 0u32);
        loop {
            let b = self.u8()?;
            len |= usize::from(b & 0x7F) << shift;
            if b & 0x80 == 0 {
                break;
            }
            shift += 7;
            if shift > 28 {
                return Err(self.fail("string length prefix too long"));
            }
        }
        let start = self.pos;
        let raw = self.take(len)?;
        std::str::from_utf8(raw)
            .map(str::to_owned)
            .map_err(|_| Error::parse(start, self.region(), "string is not UTF-8"))
    }

    fn count(&mut self, what: &str) -> Result<usize> {
        let n = self.i32()?;
        usize::try_from(n).map_err(|_| self.fail(format!("negative {what}")))
    }
}

/// Size of an inline primitive value (NRBF primitive type numbers); `char` is variable and not supported.
fn primitive_size(t: u8) -> Option<usize> {
    Some(match t {
        1 | 2 | 10 => 1,
        7 | 14 => 2,
        8 | 11 | 15 => 4,
        6 | 9 | 12 | 13 | 16 => 8,
        _ => return None,
    })
}

fn read_class(r: &mut Reader, with_library: bool) -> Result<(i32, String, Vec<Member>)> {
    let id = r.i32()?;
    let name = r.string()?;
    let n = r.count("member count")?;
    let names = (0..n).map(|_| r.string()).collect::<Result<Vec<_>>>()?;
    let types = r.take(n)?.to_vec();
    let mut members = Vec::with_capacity(n);
    for (name, bt) in names.into_iter().zip(types) {
        let mut primitive = None;
        match bt {
            0 | 7 => primitive = Some(r.u8()?),
            3 => {
                r.string()?;
            }
            4 => {
                r.string()?;
                r.i32()?;
            }
            _ => {}
        }
        members.push(Member {
            name,
            primitive: if bt == 0 { primitive } else { None },
        });
    }
    if with_library {
        r.i32()?;
    }
    Ok((id, name, members))
}

/// Read the whole stream: prefix, the image (skipped), trailer, up to and including MessageEnd.
pub(crate) fn read_stream(bytes: &[u8]) -> Result<Stream> {
    let mut r = Reader {
        b: bytes,
        pos: 0,
        in_trailer: false,
    };
    let mut st = Stream::default();
    let mut classes: HashMap<i32, (String, Vec<Member>)> = HashMap::new();
    let mut pending: VecDeque<Member> = VecDeque::new();
    let mut key_text = String::new();
    let (mut array_id, mut items_left) = (0i32, 0usize);
    let mut first_class = true;
    loop {
        if items_left > 0 {
            // an item of a string array: a string, a reference or a run of nulls
            let t = r.u8()?;
            let (item, n) = match t {
                6 => {
                    let id = r.i32()?;
                    let text = r.string()?;
                    st.strings.insert(id, text.clone());
                    (Item::Text(text), 1)
                }
                9 => (Item::Ref(r.i32()?), 1),
                10 => (Item::Null(1), 1),
                13 => {
                    let n = usize::from(r.u8()?);
                    (Item::Null(n), n)
                }
                14 => {
                    let n = r.count("null run")?;
                    (Item::Null(n), n)
                }
                other => {
                    return Err(Error::parse(
                        r.pos - 1,
                        r.region(),
                        format!("record type {other} is not a string array item"),
                    ))
                }
            };
            if n == 0 || n > items_left {
                return Err(r.fail("array item run does not fit the array length"));
            }
            items_left -= n;
            st.arrays.entry(array_id).or_default().push(item);
            continue;
        }
        // inline primitive member values come before the next record
        while let Some(m) = pending.front().cloned() {
            let Some(ptype) = m.primitive else { break };
            let size = primitive_size(ptype)
                .ok_or_else(|| r.fail(format!("unsupported primitive type {ptype}")))?;
            let raw = r.take(size)?;
            let v = raw.iter().rev().fold(0u64, |a, &b| (a << 8) | u64::from(b));
            match m.name.as_str() {
                "memoryUsage" => st.memory_usage = v,
                "Version" => st.dict_version = v as i32 as i64,
                "HashSize" => st.hash_size = v as i32 as i64,
                _ => {}
            }
            pending.pop_front();
        }
        let t = r.u8()?;
        let member = pending.pop_front();
        match t {
            0 => {
                st.root_id = r.i32()?;
                st.header_id = r.i32()?;
                st.major = r.i32()?;
                st.minor = r.i32()?;
            }
            12 => {
                r.i32()?;
                let name = r.string()?;
                if st.library.is_empty() {
                    st.library = name;
                }
            }
            4 | 5 => {
                let (id, name, members) = read_class(&mut r, t == 5)?;
                if first_class {
                    st.root_class = name.clone();
                    first_class = false;
                }
                pending = members.iter().cloned().collect();
                classes.insert(id, (name, members));
            }
            1 => {
                r.i32()?;
                let meta = r.i32()?;
                let (_, members) = classes.get(&meta).ok_or_else(|| {
                    r.fail(format!("class with id refers to unknown class {meta}"))
                })?;
                pending = members.iter().cloned().collect();
            }
            6 => {
                let id = r.i32()?;
                let text = r.string()?;
                match member.as_ref().map(|m| m.name.as_str()) {
                    Some("modelCode") => st.model_code = text.clone(),
                    Some("key") => key_text = text.clone(),
                    _ => {}
                }
                st.strings.insert(id, text);
            }
            9 => {
                let id = r.i32()?;
                if member.as_ref().is_some_and(|m| m.name == "value") {
                    st.pairs.push((key_text.clone(), id));
                }
            }
            10 => {}
            7 => {
                // binary array: id, type, rank, lengths, [lower bounds], element type, element type info
                r.i32()?;
                let kind = r.u8()?;
                let rank = r.count("array rank")?;
                for _ in 0..rank {
                    r.i32()?;
                }
                if (3..=5).contains(&kind) {
                    for _ in 0..rank {
                        r.i32()?;
                    }
                }
                let et = r.u8()?;
                match et {
                    0 | 7 => {
                        r.u8()?;
                    }
                    3 => {
                        r.string()?;
                    }
                    4 => {
                        r.string()?;
                        r.i32()?;
                    }
                    _ => {}
                }
            }
            15 => {
                r.i32()?;
                let len = r.count("array length")?;
                let et = r.u8()?;
                if et != 2 {
                    return Err(r.fail("the primitive array is not a byte array"));
                }
                if st.image.is_some() {
                    return Err(r.fail("a second byte array"));
                }
                let start = r.pos;
                if start + len > bytes.len() {
                    return Err(Error::parse(
                        bytes.len(),
                        IMAGE,
                        "the file ends inside the radio image",
                    ));
                }
                st.image = Some((start, len));
                r.pos = start + len;
                r.in_trailer = true;
            }
            17 => {
                array_id = r.i32()?;
                items_left = r.count("array length")?;
                st.arrays.insert(array_id, Vec::new());
            }
            11 => {
                st.end = r.pos;
                return Ok(st);
            }
            other => {
                return Err(Error::parse(
                    r.pos - 1,
                    r.region(),
                    format!("record type {other} is not accepted"),
                ))
            }
        }
    }
}

fn comment_items(st: &Stream, key: &str, at: usize) -> Result<Vec<Option<String>>> {
    let id = st
        .pairs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, id)| *id)
        .ok_or_else(|| {
            Error::parse(
                at,
                TRAILER,
                format!("the comments dictionary has no key {key}"),
            )
        })?;
    let items = st.arrays.get(&id).ok_or_else(|| {
        Error::parse(
            at,
            TRAILER,
            format!("the comments of {key} (object {id}) are not in the stream"),
        )
    })?;
    let mut out = Vec::new();
    for it in items {
        match it {
            Item::Text(t) => out.push(Some(t.clone())),
            Item::Ref(r) => out.push(Some(st.strings.get(r).cloned().ok_or_else(|| {
                Error::parse(
                    at,
                    TRAILER,
                    format!("reference to unknown string object {r}"),
                )
            })?)),
            Item::Null(n) => out.extend(std::iter::repeat_n(None, *n)),
        }
    }
    Ok(out)
}

/// `{length, null_runs, text}` of one comments array.
fn comments_doc(items: &[Option<String>]) -> (Value, usize) {
    let runs: Vec<Value> = {
        let mut v = Vec::new();
        let mut i = 0;
        while i < items.len() {
            if items[i].is_none() {
                let start = i;
                while i < items.len() && items[i].is_none() {
                    i += 1;
                }
                v.push(json!([start, i - start]));
            } else {
                i += 1;
            }
        }
        v
    };
    let mut text = Map::new();
    for (i, t) in items.iter().enumerate() {
        if let Some(t) = t.as_ref().filter(|t| !t.is_empty()) {
            text.insert(i.to_string(), t.clone().into());
        }
    }
    let n = text.len();
    (
        json!({"length": items.len(), "null_runs": runs, "text": text}),
        n,
    )
}

/// Parse a file detected as `ftx1_adms`.
pub fn parse(detected: &Detected, bytes: &[u8]) -> Result<Parsed> {
    let st = read_stream(bytes)?;
    let (img_off, img_len) = st
        .image
        .ok_or_else(|| Error::parse(bytes.len(), IMAGE, "the stream holds no radio image"))?;
    let image = &bytes[img_off..img_off + img_len];
    let layout = ftx1_image::layout_of_len(img_len)?;
    let dec = ftx1_image::decode(image, FORMAT)?;

    let mut doc = dec.doc;
    doc.insert("radio".into(), detected.radio.clone().into());
    doc.insert("model_code".into(), st.model_code.clone().into());
    doc.insert("layout".into(), layout.name.clone().into());
    doc.insert(
        "source".into(),
        json!({"format": FORMAT, "file": {"size": bytes.len(), "sha256": walker::sha256_hex(bytes)}}),
    );
    walker::set_path(
        &mut doc,
        "vendor.adms19.container",
        json!({
            "kind": KIND,
            "stream": {"root_id": st.root_id, "header_id": st.header_id, "major": st.major, "minor": st.minor},
            "library": st.library,
            "root_class": st.root_class,
            "memory_usage": st.memory_usage,
            "comments_dictionary": {"version": st.dict_version, "hash_size": st.hash_size},
            "image_offset": img_off,
            "image_length": img_len,
        }),
    );
    let mut comments = Map::new();
    let mut non_empty = 0;
    for key in COMMENT_KEYS {
        let (d, n) = comments_doc(&comment_items(&st, key, img_off + img_len)?);
        non_empty += n;
        comments.insert(key.into(), d);
    }
    walker::set_path(&mut doc, "vendor.adms19.comments", Value::Object(comments));
    walker::set_path(
        &mut doc,
        "vendor.adms19.unused_slot_records",
        Value::Array(dec.unused_slot_records),
    );
    doc.insert("unknown_hex".into(), Value::Array(dec.unknown));

    let b64 = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let rebuild = json!({
        "nrbf_prefix_b64": b64(&bytes[..img_off]),
        "nrbf_trailer_b64": b64(&bytes[img_off + img_len..]),
        "note": REBUILD_NOTE,
    });
    let mut slots = Map::new();
    for (k, v) in &dec.counts {
        slots.insert(k.clone(), (*v).into());
    }
    let info = json!({
        "format": FORMAT, "radio": detected.radio, "layout": layout.name, "model_code": st.model_code,
        "file_size": bytes.len(), "image_offset": img_off, "image_length": img_len,
        "slots_used": slots, "home_count": dec.home_count, "comments_non_empty": non_empty,
    });
    let _ = st.end;
    Ok(
        Parsed::new(detected.clone(), bytes.to_vec()).with_decoded(Decoded {
            plain: Value::Object(doc),
            lossless_extra: vec![("vendor.adms19.rebuild".into(), rebuild)],
            info,
            shifts: dec.shifts,
        }),
    )
}
