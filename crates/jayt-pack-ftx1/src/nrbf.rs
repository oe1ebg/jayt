//! The NRBF (MS-NRBF, .NET BinaryFormatter) record grammar of the ADMS-19 container, as pack code: the stream is read
//! as the flat record sequence prefix, image, trailer and written back from its facts. The `.ksy` file of the format
//! is the authority. The record type bytes, class and member names and object ids are facts of the stream, not byte
//! offsets of the image.

use std::collections::{HashMap, VecDeque};

use rigpack_codec::{Error, Result};

use crate::spec::pack_spec;

pub(crate) const PREFIX: &str = "ftx1_adms.prefix";
pub(crate) const IMAGE: &str = "ftx1_adms.image";
pub(crate) const TRAILER: &str = "ftx1_adms.trailer";
/// The keys of the comments dictionary.
pub(crate) const COMMENT_KEYS: [&str; 2] = ["MEM-CH", "HOME"];

/// Offset in the prefix of the field reached by a chain of record fields (the offsets add up).
pub(crate) fn chain(keys: &[&str]) -> Result<usize> {
    let spec = pack_spec();
    let mut at = spec
        .region(PREFIX)
        .ok_or_else(|| Error::Spec(format!("region {PREFIX} missing")))?
        .offset;
    for k in keys {
        at += spec
            .field(k)
            .ok_or_else(|| Error::Spec(format!("field {k} missing")))?
            .offset;
    }
    Ok(at)
}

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

/// What a stream holds.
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
    /// `(offset, length)` of the radio image.
    pub(crate) image: Option<(usize, usize)>,
    /// The offset after MessageEnd.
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

/// The comments of the dictionary key `key`; `at` is the offset an error names.
pub(crate) fn comment_items(st: &Stream, key: &str, at: usize) -> Result<Vec<Option<String>>> {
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

// ------------------------------------------------------------------------------------------------------- write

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

/// The values of the container the writer needs.
pub(crate) struct Params<'a> {
    pub(crate) root_id: i32,
    pub(crate) header_id: i32,
    pub(crate) major: i32,
    pub(crate) minor: i32,
    pub(crate) library: &'a str,
    pub(crate) root_class: &'a str,
    pub(crate) model_code: &'a str,
    pub(crate) memory_usage: u32,
    pub(crate) version: i32,
    pub(crate) hash_size: i32,
}

/// Stream header, library, FObject class, member values and the header of the byte array (541 bytes in every known
/// file).
pub(crate) fn write_prefix(p: &Params, image_len: usize) -> Result<Vec<u8>> {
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
pub(crate) fn write_trailer(p: &Params, comments: &[Vec<Option<String>>; 2]) -> Vec<u8> {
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
