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

/// `vendor.adms19.container`: the facts of the stream.
fn container_doc(st: &Stream, img_off: usize, img_len: usize) -> Value {
    json!({
        "kind": KIND,
        "stream": {"root_id": st.root_id, "header_id": st.header_id, "major": st.major, "minor": st.minor},
        "library": st.library,
        "root_class": st.root_class,
        "memory_usage": st.memory_usage,
        "comments_dictionary": {"version": st.dict_version, "hash_size": st.hash_size},
        "image_offset": img_off,
        "image_length": img_len,
    })
}

/// `vendor.adms19.comments` and the number of non-empty comment texts.
fn comments_section(st: &Stream, at: usize) -> Result<(Map<String, Value>, usize)> {
    let mut comments = Map::new();
    let mut non_empty = 0;
    for key in COMMENT_KEYS {
        let (d, n) = comments_doc(&comment_items(st, key, at)?);
        non_empty += n;
        comments.insert(key.into(), d);
    }
    Ok((comments, non_empty))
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
        container_doc(&st, img_off, img_len),
    );
    let (comments, non_empty) = comments_section(&st, img_off + img_len)?;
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

// ------------------------------------------------------------------------------------------------------- build

// The NRBF grammar of the container (record type bytes, class and member names, the fixed object ids) restates the
// container rules of `spec/ksy/ftx1_adms.ksy`; they are facts of the stream, not byte offsets of the image.
const ASM: &str = "mscorlib, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089";
const R_HEADER: u8 = 0;
const R_CLASS_WITH_ID: u8 = 1;
const R_SYS_CLASS_TYPES: u8 = 4;
const R_CLASS_TYPES: u8 = 5;
const R_STRING: u8 = 6;
const R_ARRAY: u8 = 7;
const R_REF: u8 = 9;
const R_NULL: u8 = 10;
const R_END: u8 = 11;
const R_LIBRARY: u8 = 12;
const R_NULL256: u8 = 13;
const R_NULL_MULTI: u8 = 14;
const R_PRIM_ARRAY: u8 = 15;
const R_STR_ARRAY: u8 = 17;

fn str_t() -> String {
    format!("[System.String, {ASM}]")
}
fn dict_class() -> String {
    let s = str_t();
    format!("System.Collections.Generic.Dictionary`2[{s},[System.Collections.Generic.IEnumerable`1[{s}], {ASM}]]")
}
fn pair_class() -> String {
    let s = str_t();
    format!("System.Collections.Generic.KeyValuePair`2[{s},[System.Collections.Generic.IEnumerable`1[{s}], {ASM}]]")
}
fn comparer_class() -> String {
    format!(
        "System.Collections.Generic.GenericEqualityComparer`1[{}]",
        str_t()
    )
}

fn put_i32(out: &mut Vec<u8>, v: i32) {
    out.extend(v.to_le_bytes());
}

fn put_str(out: &mut Vec<u8>, s: &str) {
    let mut n = s.len();
    loop {
        let b = (n & 0x7F) as u8;
        n >>= 7;
        if n == 0 {
            out.push(b);
            break;
        }
        out.push(b | 0x80);
    }
    out.extend(s.as_bytes());
}

/// The values of the container the writer needs, from the document.
struct Params<'a> {
    root_id: i32,
    header_id: i32,
    major: i32,
    minor: i32,
    library: &'a str,
    root_class: &'a str,
    model_code: &'a str,
    memory_usage: u32,
    version: i32,
    hash_size: i32,
}

/// Stream header, library, FObject class, member values and the header of the byte array (541 bytes in every known
/// file).
fn write_prefix(p: &Params, image_len: usize) -> Result<Vec<u8>> {
    let len = i32::try_from(image_len)
        .map_err(|_| Error::Document("the image is too long for a byte array".into()))?;
    let mut o = vec![R_HEADER];
    for v in [p.root_id, p.header_id, p.major, p.minor] {
        put_i32(&mut o, v);
    }
    o.push(R_LIBRARY);
    put_i32(&mut o, 2);
    put_str(&mut o, p.library);
    o.push(R_CLASS_TYPES);
    put_i32(&mut o, p.root_id);
    put_str(&mut o, p.root_class);
    put_i32(&mut o, 4);
    for n in ["buffer", "modelCode", "memoryUsage", "comments"] {
        put_str(&mut o, n);
    }
    // member types: primitive array, string, primitive, system class; then the details of those that have some
    o.extend([7, 1, 0, 3]);
    o.extend([2, 15]);
    put_str(&mut o, &dict_class());
    put_i32(&mut o, 2);
    o.push(R_REF);
    put_i32(&mut o, 3);
    o.push(R_STRING);
    put_i32(&mut o, 4);
    put_str(&mut o, p.model_code);
    o.extend(p.memory_usage.to_le_bytes());
    o.push(R_REF);
    put_i32(&mut o, 5);
    o.push(R_PRIM_ARRAY);
    put_i32(&mut o, 3);
    put_i32(&mut o, len);
    o.push(2);
    Ok(o)
}

/// The comments dictionary graph and MessageEnd. Null runs of up to two items are single null records, up to 255 an
/// `ObjectNullMultiple256`, more an `ObjectNullMultiple`; the first empty string is a string record, later ones refer
/// to it.
fn write_trailer(p: &Params, comments: &[Vec<Option<String>>; 2]) -> Vec<u8> {
    let (dict, pair, cmp) = (dict_class(), pair_class(), comparer_class());
    let mut o = vec![R_SYS_CLASS_TYPES];
    put_i32(&mut o, 5);
    put_str(&mut o, &dict);
    put_i32(&mut o, 4);
    for n in ["Version", "Comparer", "HashSize", "KeyValuePairs"] {
        put_str(&mut o, n);
    }
    o.extend([0, 3, 0, 3]);
    o.push(8);
    put_str(&mut o, &cmp);
    o.push(8);
    put_str(&mut o, &format!("{pair}[]"));
    put_i32(&mut o, p.version);
    o.push(R_REF);
    put_i32(&mut o, 6);
    put_i32(&mut o, p.hash_size);
    o.push(R_REF);
    put_i32(&mut o, 7);
    o.push(R_SYS_CLASS_TYPES);
    put_i32(&mut o, 6);
    put_str(&mut o, &cmp);
    put_i32(&mut o, 0);
    o.push(R_ARRAY);
    put_i32(&mut o, 7);
    o.push(0);
    put_i32(&mut o, 1);
    put_i32(&mut o, COMMENT_KEYS.len() as i32);
    o.push(3);
    put_str(&mut o, &pair);
    o.push(R_SYS_CLASS_TYPES);
    put_i32(&mut o, -8);
    put_str(&mut o, &pair);
    put_i32(&mut o, 2);
    put_str(&mut o, "key");
    put_str(&mut o, "value");
    o.extend([1, 3]);
    put_str(&mut o, "System.String[]");
    o.push(R_STRING);
    put_i32(&mut o, 9);
    put_str(&mut o, COMMENT_KEYS[0]);
    o.push(R_REF);
    put_i32(&mut o, 10);
    o.push(R_CLASS_WITH_ID);
    put_i32(&mut o, -11);
    put_i32(&mut o, -8);
    o.push(R_STRING);
    put_i32(&mut o, 12);
    put_str(&mut o, COMMENT_KEYS[1]);
    o.push(R_REF);
    put_i32(&mut o, 13);
    let mut next = 14;
    let mut empty: Option<i32> = None;
    for (array_id, items) in [10, 13].into_iter().zip(comments) {
        o.push(R_STR_ARRAY);
        put_i32(&mut o, array_id);
        put_i32(&mut o, items.len() as i32);
        let mut i = 0;
        while i < items.len() {
            match &items[i] {
                None => {
                    let n = items[i..].iter().take_while(|x| x.is_none()).count();
                    match n {
                        0..=2 => o.extend(std::iter::repeat_n(R_NULL, n)),
                        3..=255 => o.extend([R_NULL256, n as u8]),
                        _ => {
                            o.push(R_NULL_MULTI);
                            put_i32(&mut o, n as i32);
                        }
                    }
                    i += n;
                    continue;
                }
                Some(t) if t.is_empty() && empty.is_some() => {
                    o.push(R_REF);
                    put_i32(&mut o, empty.unwrap_or_default());
                }
                Some(t) => {
                    if t.is_empty() {
                        empty = Some(next);
                    }
                    o.push(R_STRING);
                    put_i32(&mut o, next);
                    put_str(&mut o, t);
                    next += 1;
                }
            }
            i += 1;
        }
    }
    o.push(R_END);
    o
}

fn need<'a>(doc: &'a Value, path: &str) -> Result<&'a Value> {
    walker::get_path(doc, path).ok_or_else(|| {
        Error::TemplateRequired(format!(
            "the document has no {path}: name a template file (--template) that supplies the container"
        ))
    })
}

fn need_int(doc: &Value, path: &str) -> Result<i64> {
    need(doc, path)?
        .as_i64()
        .ok_or_else(|| Error::Document(format!("{path} must be an integer")))
}

fn need_str<'a>(doc: &'a Value, path: &str) -> Result<&'a str> {
    need(doc, path)?
        .as_str()
        .ok_or_else(|| Error::Document(format!("{path} must be text")))
}

fn need_i32(doc: &Value, path: &str) -> Result<i32> {
    i32::try_from(need_int(doc, path)?)
        .map_err(|_| Error::Document(format!("{path} does not fit 32 bits")))
}

/// The items of one comments array from its document form `{length, null_runs, text}`.
fn items_of(c: &Value, key: &str) -> Result<Vec<Option<String>>> {
    let bad = |m: &str| Error::Document(format!("vendor.adms19.comments.{key}: {m}"));
    let len = c
        .get("length")
        .and_then(Value::as_u64)
        .ok_or_else(|| bad("no length"))? as usize;
    let mut items: Vec<Option<String>> = vec![Some(String::new()); len];
    for run in c
        .get("null_runs")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice)
    {
        let (Some(start), Some(n)) = (
            run.get(0).and_then(Value::as_u64),
            run.get(1).and_then(Value::as_u64),
        ) else {
            return Err(bad("a null run is [start, count]"));
        };
        let (start, n) = (start as usize, n as usize);
        items
            .get_mut(start..start.saturating_add(n))
            .ok_or_else(|| bad("a null run is outside the array"))?
            .fill(None);
    }
    if let Some(text) = c.get("text").and_then(Value::as_object) {
        for (k, v) in text {
            let idx: usize = k.parse().map_err(|_| bad("text keys are item numbers"))?;
            let t = v.as_str().ok_or_else(|| bad("a comment must be text"))?;
            match items.get_mut(idx) {
                Some(slot @ Some(_)) => *slot = Some(t.to_owned()),
                Some(None) => return Err(bad("a comment is set on a null item")),
                None => return Err(bad("a comment is outside the array")),
            }
        }
    }
    Ok(items)
}

/// The container bytes of a document around `image`: `(prefix, trailer)`.
///
/// Rule (spec: `vendor.adms19.rebuild.note`): the raw bytes of `vendor.adms19.rebuild` are reused verbatim while they
/// still describe the document, i.e. the container facts, the model code and the comments that parsing them gives equal
/// the document's (`image_offset` and `image_length` are derived and not compared); otherwise the container is written
/// from the facts of `vendor.adms19.container`, `vendor.adms19.comments` and `model_code`.
fn container_bytes(doc: &Value, image_len: usize) -> Result<(Vec<u8>, Vec<u8>)> {
    if let Some(r) = walker::get_path(doc, "vendor.adms19.rebuild") {
        let decode = |k: &str| {
            r.get(k)
                .and_then(Value::as_str)
                .and_then(|t| base64::engine::general_purpose::STANDARD.decode(t).ok())
        };
        if let (Some(prefix), Some(trailer)) =
            (decode("nrbf_prefix_b64"), decode("nrbf_trailer_b64"))
        {
            if describes(doc, &prefix, &trailer, image_len) {
                return Ok((prefix, trailer));
            }
        }
    }
    let p = Params {
        root_id: need_i32(doc, "vendor.adms19.container.stream.root_id")?,
        header_id: need_i32(doc, "vendor.adms19.container.stream.header_id")?,
        major: need_i32(doc, "vendor.adms19.container.stream.major")?,
        minor: need_i32(doc, "vendor.adms19.container.stream.minor")?,
        library: need_str(doc, "vendor.adms19.container.library")?,
        root_class: need_str(doc, "vendor.adms19.container.root_class")?,
        model_code: doc
            .get("model_code")
            .and_then(Value::as_str)
            .ok_or_else(|| Error::TemplateRequired("the document has no model_code".into()))?,
        memory_usage: u32::try_from(need_int(doc, "vendor.adms19.container.memory_usage")?)
            .map_err(|_| Error::Document("memory_usage does not fit 32 bits".into()))?,
        version: need_i32(doc, "vendor.adms19.container.comments_dictionary.version")?,
        hash_size: need_i32(doc, "vendor.adms19.container.comments_dictionary.hash_size")?,
    };
    let mut comments = [Vec::new(), Vec::new()];
    for (slot, key) in comments.iter_mut().zip(COMMENT_KEYS) {
        *slot = items_of(need(doc, &format!("vendor.adms19.comments.{key}"))?, key)?;
    }
    Ok((write_prefix(&p, image_len)?, write_trailer(&p, &comments)))
}

/// Whether the raw container bytes `prefix`/`trailer` still describe `doc` (see [`container_bytes`]).
fn describes(doc: &Value, prefix: &[u8], trailer: &[u8], image_len: usize) -> bool {
    let mut probe = prefix.to_vec();
    probe.resize(prefix.len() + image_len, 0);
    probe.extend(trailer);
    let Ok(st) = read_stream(&probe) else {
        return false;
    };
    // bytes after MessageEnd (a file with trailing bytes) stay in the raw trailer, `check` reports them
    if st.image != Some((prefix.len(), image_len)) || st.end > probe.len() {
        return false;
    }
    let Ok((comments, _)) = comments_section(&st, probe.len()) else {
        return false;
    };
    let strip = |mut v: Value| {
        if let Some(m) = v.as_object_mut() {
            m.remove("image_offset");
            m.remove("image_length");
        }
        v
    };
    let want = |p: &str| walker::get_path(doc, p).cloned();
    want("vendor.adms19.container").map(strip)
        == Some(strip(container_doc(&st, prefix.len(), image_len)))
        && want("vendor.adms19.comments") == Some(Value::Object(comments))
        && doc.get("model_code").and_then(Value::as_str) == Some(st.model_code.as_str())
}

/// What a template file supplies to an import: its lossless document (the vendor-only parts) and its radio image (the
/// bytes the document does not list).
pub(crate) struct Template {
    pub doc: Option<Value>,
    pub image: Option<Vec<u8>>,
}

/// Read a template: a lossless JSON radio document, an ADMS-19 file, or a bare FTX-1 image.
pub(crate) fn template_of(bytes: &[u8]) -> Result<Template> {
    if bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'{') {
        let doc: Value = serde_json::from_slice(bytes)
            .map_err(|e| Error::Document(format!("the template is not a JSON document: {e}")))?;
        return Ok(Template {
            doc: Some(doc),
            image: None,
        });
    }
    let detected = crate::detect(bytes)?;
    match detected.format.as_str() {
        FORMAT => {
            let doc = crate::parse(bytes)?.export(crate::ExportOptions {
                mode: crate::ExportMode::Lossless,
                country: None,
            })?;
            let (off, len) = read_stream(bytes)?
                .image
                .ok_or_else(|| Error::parse(bytes.len(), IMAGE, "the stream holds no image"))?;
            Ok(Template {
                doc: Some(doc),
                image: Some(bytes[off..off + len].to_vec()),
            })
        }
        "ftx1_image" => Ok(Template {
            doc: None,
            image: Some(bytes.to_vec()),
        }),
        other => Err(Error::Document(format!(
            "a {other} file cannot be the template of an FTX-1 import"
        ))),
    }
}

/// Document keys a template supplies when the document lacks them (merge rule of the ADMS-19 import; the template
/// provides the vendor-only parts, `spec/README.md` "Template" and SPEC R9).
const MERGED_FROM_TEMPLATE: [&str; 6] = [
    "model_code",
    "vendor.adms19.container",
    "vendor.adms19.comments",
    "vendor.adms19.unused_slot_records",
    "vendor.adms19.rebuild",
    "layout",
];

/// The document with the keys of [`MERGED_FROM_TEMPLATE`] it lacks filled in from the template document.
pub(crate) fn merge_template(doc: &Value, tpl: Option<&Template>) -> Value {
    let mut merged = doc.clone();
    if let (Some(t), Some(m)) = (tpl.and_then(|t| t.doc.as_ref()), merged.as_object_mut()) {
        for key in MERGED_FROM_TEMPLATE {
            if walker::get_path(doc, key).is_none() {
                if let Some(v) = walker::get_path(t, key) {
                    walker::set_path(m, key, v.clone());
                }
            }
        }
    }
    merged
}

/// Build an ADMS-19 file from a radio document (R9 import): the image from [`ftx1_image::encode`], the container
/// from [`container_bytes`]. `template` is the bytes of a template file or document (keys the document lacks and
/// image bytes it does not list come from it).
pub fn import(doc: &Value, template: Option<&[u8]>) -> Result<Vec<u8>> {
    let tpl = template.map(template_of).transpose()?;
    let merged = merge_template(doc, tpl.as_ref());
    let image = ftx1_image::encode(&merged, tpl.as_ref().and_then(|t| t.image.as_deref()))?;
    build_file(&merged, &image)
}

/// The file bytes of a complete document and its image.
pub(crate) fn build_file(doc: &Value, image: &[u8]) -> Result<Vec<u8>> {
    let (prefix, trailer) = container_bytes(doc, image.len())?;
    let mut out = prefix;
    out.extend_from_slice(image);
    out.extend(trailer);
    Ok(out)
}

/// Build the file back from a parse (R8: parse -> build is byte-identical): the lossless document of the parse goes
/// through the same encoder as an import, with no template.
pub(crate) fn build(parsed: &Parsed) -> Result<Vec<u8>> {
    let d = parsed
        .decoded()
        .ok_or(Error::Unsupported("build of this format"))?;
    let mut doc = d.plain.clone();
    for (path, value) in &d.lossless_extra {
        if let Some(m) = doc.as_object_mut() {
            walker::set_path(m, path, value.clone());
        }
    }
    let image = ftx1_image::encode(&doc, None)?;
    build_file(&doc, &image)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_template_keys_are_the_ones_the_spec_lists() {
        assert_eq!(
            MERGED_FROM_TEMPLATE.to_vec(),
            crate::format::spec_template_keys("ftx1_adms")
        );
    }

    /// A document made from a decoded synthetic image (all slots blank except one channel and HOME defaults).
    fn doc_of_image(image: &[u8]) -> Value {
        let d = ftx1_image::decode(image, FORMAT).unwrap();
        let mut doc = d.doc;
        doc.insert("radio".into(), "FTX-1".into());
        doc.insert("model_code".into(), "AH084M".into());
        doc.insert("layout".into(), "new".into());
        walker::set_path(
            &mut doc,
            "vendor.adms19.unused_slot_records",
            Value::Array(d.unused_slot_records),
        );
        doc.insert("unknown_hex".into(), Value::Array(d.unknown));
        walker::set_path(
            &mut doc,
            "vendor.adms19.container",
            json!({
                "kind": KIND,
                "stream": {"root_id": 1, "header_id": -1, "major": 1, "minor": 0},
                "library": "ADMS19, Version=1.0.1.0, Culture=neutral, PublicKeyToken=null",
                "root_class": "ADMS19.FObject",
                "memory_usage": image.len(),
                "comments_dictionary": {"version": 3, "hash_size": 3},
                "image_offset": 541,
                "image_length": image.len(),
            }),
        );
        walker::set_path(
            &mut doc,
            "vendor.adms19.comments",
            json!({
                "MEM-CH": {"length": 1125, "null_runs": [[10, 1], [20, 2], [30, 5], [500, 625]],
                           "text": {"0": "first", "1": "first", "2": "\u{e4}\u{f6}\u{fc}"}},
                "HOME": {"length": 5, "null_runs": [], "text": {"4": "h"}},
            }),
        );
        Value::Object(doc)
    }

    fn blank_image() -> Vec<u8> {
        let mut img = vec![0u8; 129_011];
        for c in ftx1_image::categories("new").unwrap() {
            img[c.offset..c.offset + c.count * 89].fill(0xFF);
        }
        img
    }

    #[test]
    fn a_document_without_raw_bytes_is_written_and_read_back() {
        let doc = doc_of_image(&blank_image());
        let bytes = import(&doc, None).unwrap();
        assert!(bytes.len() > 129_011 + 541);
        let parsed = crate::parse(&bytes).unwrap();
        let lossless = parsed
            .export(crate::ExportOptions {
                mode: crate::ExportMode::Lossless,
                country: None,
            })
            .unwrap();
        assert_eq!(
            lossless["vendor"]["adms19"]["comments"],
            doc["vendor"]["adms19"]["comments"]
        );
        // the raw container bytes of a parse are reused verbatim and rebuild the same file
        assert_eq!(parsed.build().unwrap(), bytes);
        assert_eq!(import(&lossless, None).unwrap(), bytes);
        // edited comments: the stale raw bytes are not used
        let mut edited = lossless.clone();
        edited["vendor"]["adms19"]["comments"]["HOME"]["text"]["3"] = json!("new");
        let out = import(&edited, None).unwrap();
        assert_ne!(out, bytes);
        assert_eq!(
            crate::parse(&out)
                .unwrap()
                .export(Default::default())
                .unwrap()["vendor"]["adms19"]["comments"]["HOME"]["text"]["3"],
            json!("new")
        );
        // a changed model code is written, too
        let mut other = lossless;
        other["model_code"] = json!("ZZ999Z");
        let out = import(&other, None).unwrap();
        assert_eq!(
            crate::parse(&out).unwrap().info().unwrap()["model_code"],
            json!("ZZ999Z")
        );
    }

    #[test]
    fn comment_arrays_are_validated() {
        let ok = json!({"length": 3, "null_runs": [[2, 1]], "text": {"0": "a"}});
        assert_eq!(
            items_of(&ok, "K").unwrap(),
            vec![Some("a".to_owned()), Some(String::new()), None]
        );
        for bad in [
            json!({}),
            json!({"length": 2, "null_runs": [[1]]}),
            json!({"length": 2, "null_runs": [[1, 5]]}),
            json!({"length": 2, "text": {"x": "a"}}),
            json!({"length": 2, "text": {"5": "a"}}),
            json!({"length": 2, "text": {"0": 1}}),
            json!({"length": 2, "null_runs": [[0, 1]], "text": {"0": "a"}}),
        ] {
            assert!(items_of(&bad, "K").is_err(), "{bad}");
        }
    }

    #[test]
    fn a_template_gives_what_the_document_lacks() {
        let doc = doc_of_image(&blank_image());
        let full = import(&doc, None).unwrap();
        let mut bare = doc.clone();
        bare["vendor"]["adms19"] = json!({});
        bare.as_object_mut().unwrap().remove("model_code");
        assert!(matches!(
            import(&bare, None),
            Err(Error::TemplateRequired(_))
        ));
        assert_eq!(import(&bare, Some(&full)).unwrap().len(), full.len());
        // a JSON template and a bare image
        let tdoc = serde_json::to_vec(
            &crate::parse(&full)
                .unwrap()
                .export(Default::default())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(import(&bare, Some(&tdoc)).unwrap(), full);
        assert!(import(&bare, Some(b"{ not json")).is_err());
        let bare_image = full[541..541 + 129_011].to_vec();
        assert!(matches!(
            import(&bare, Some(&bare_image)),
            Err(Error::TemplateRequired(_))
        ));
        assert!(import(&doc, Some(&bare_image)).is_ok());
        // a file of another format is no template
        assert!(import(&doc, Some(&[0u8; 7])).is_err());
        let rt = vec![0u8; 129_011 + 7];
        assert!(import(&doc, Some(&rt)).is_err());
    }

    #[test]
    fn container_facts_are_checked() {
        let doc = doc_of_image(&blank_image());
        for (path, bad) in [
            ("vendor.adms19.container.stream.root_id", json!("x")),
            ("vendor.adms19.container.library", json!(5)),
            ("vendor.adms19.container.memory_usage", json!(-1)),
            (
                "vendor.adms19.container.comments_dictionary.hash_size",
                json!(1u64 << 40),
            ),
        ] {
            let mut d = doc.clone();
            let (parent, key) = path.rsplit_once('.').unwrap();
            walker::get_path_mut(&mut d, parent).unwrap()[key] = bad;
            assert!(import(&d, None).is_err(), "{path}");
        }
        let mut d = doc.clone();
        d.as_object_mut().unwrap().remove("model_code");
        assert!(matches!(import(&d, None), Err(Error::TemplateRequired(_))));
    }

    #[test]
    fn build_of_a_file_without_a_decoded_document_is_unsupported() {
        let bytes = import(&doc_of_image(&blank_image()), None).unwrap();
        let detected = crate::detect(&bytes).unwrap();
        let p = Parsed::new(detected, bytes);
        assert!(matches!(build(&p), Err(Error::Unsupported(_))));
    }
}
