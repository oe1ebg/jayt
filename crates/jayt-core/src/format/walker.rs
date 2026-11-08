//! The generic, spec-driven walker (ADR 0013, ADR 0014): `fields.json` says where every value of a record lives and what
//! it means; this module turns record bytes into radio-document values by those facts and knows nothing about any one
//! format. Documents are `serde_json::Value`s; a field's `doc_key` is a dotted path into the document.
//!
//! What it offers:
//!
//! * [`decode_record`] / [`decode_fields`]: the fields of a record (sub-records, counted arrays, masks, bits, flags,
//!   integers of every width and byte order, `bcd_le`, text, bitmaps, enums with a raw-number fallback, `scale`),
//!   written into a document by `doc_key`;
//! * [`residual_hex`]: the bits of a record that no decoded field covers, as the `unknown_hex` of an entry;
//! * region helpers: the regions of a format and layout in file order, the children of a region, the undecoded-range
//!   listing ([`segment`], [`unknown_entry`], [`undecoded_regions`]) and the grouping of equal records ([`runs`]);
//! * the `b64z` form of large raw blocks ([`b64z_encode`], [`b64z_decode`]) and small helpers ([`hex`], [`set_path`]).
//!
//! Format modules call these and add only what the spec says lives in code.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::OnceLock;

use base64::Engine;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::spec::{spec, Field, Region, Spec};

// ---------------------------------------------------------------------------------------------------- small helpers

/// Lower-case hex of `bytes`.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// Bytes of a hex string (`None` for odd length or a non-hex digit).
pub fn from_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.is_ascii() {
        return None;
    }
    (0..s.len() / 2)
        .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok())
        .collect()
}

/// SHA-256 of `bytes`, lower-case hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// `b64z` of the radio document: a zlib stream, base64-encoded. Any valid stream is accepted on import; the encoder
/// here uses the default deflate, whose output may differ between zlib builds, so compare decoded bytes, not text.
pub fn b64z_encode(raw: &[u8]) -> String {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    // writing to a Vec cannot fail
    let _ = z.write_all(raw);
    let packed = z.finish().unwrap_or_default();
    base64::engine::general_purpose::STANDARD.encode(packed)
}

/// Decode a `b64z` value.
pub fn b64z_decode(text: &str) -> Result<Vec<u8>> {
    let packed = base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|e| Error::Document(format!("b64z: not base64: {e}")))?;
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(packed.as_slice())
        .read_to_end(&mut raw)
        .map_err(|e| Error::Document(format!("b64z: not a zlib stream: {e}")))?;
    Ok(raw)
}

/// Set `value` at the dotted `path` of `doc`, creating the objects on the way. A non-object on the way is replaced.
pub fn set_path(doc: &mut Map<String, Value>, path: &str, value: Value) {
    match path.split_once('.') {
        None => {
            doc.insert(path.to_owned(), value);
        }
        Some((head, rest)) => {
            let child = doc
                .entry(head.to_owned())
                .or_insert_with(|| Value::Object(Map::new()));
            if !child.is_object() {
                *child = Value::Object(Map::new());
            }
            if let Value::Object(m) = child {
                set_path(m, rest, value);
            }
        }
    }
}

/// The value at the dotted `path` of `doc`.
pub fn get_path<'a>(doc: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(doc, |cur, part| cur.get(part))
}

/// The value at the dotted `path` of `doc`, mutable.
pub fn get_path_mut<'a>(doc: &'a mut Value, path: &str) -> Option<&'a mut Value> {
    path.split('.').try_fold(doc, |cur, part| cur.get_mut(part))
}

// ---------------------------------------------------------------------------------------------------- plans

/// Where a problem is: the absolute offset of the record and the key of the region (for error messages).
#[derive(Debug, Clone, Copy)]
pub struct At<'a> {
    pub offset: usize,
    pub region: &'a str,
}

impl<'a> At<'a> {
    pub fn new(offset: usize, region: &'a str) -> Self {
        At { offset, region }
    }

    fn plus(&self, d: usize) -> At<'a> {
        At {
            offset: self.offset + d,
            region: self.region,
        }
    }

    fn err(&self, message: impl Into<String>) -> Error {
        Error::parse(self.offset, self.region, message)
    }
}

/// Per-record tables derived once from `fields.json`: the non-derived fields in file order and the mask of the bits no
/// decoded field covers.
pub struct Plans {
    fields: HashMap<&'static str, Vec<&'static Field>>,
    residual: HashMap<&'static str, Vec<u8>>,
}

/// The tables of the embedded spec (built on first use).
pub fn plans() -> Result<&'static Plans> {
    static PLANS: OnceLock<std::result::Result<Plans, String>> = OnceLock::new();
    PLANS
        .get_or_init(|| Plans::build(spec().map_err(|e| e.to_string())?))
        .as_ref()
        .map_err(|e| Error::Spec(e.clone()))
}

impl Plans {
    fn build(spec: &'static Spec) -> std::result::Result<Plans, String> {
        let mut fields: HashMap<&'static str, Vec<&'static Field>> = HashMap::new();
        for f in spec.fields.iter().filter(|f| !f.derived) {
            fields.entry(f.record.as_str()).or_default().push(f);
        }
        let mut plans = Plans {
            fields,
            residual: HashMap::new(),
        };
        let mut residual = HashMap::new();
        for r in &spec.records {
            let mut covered = vec![0u8; r.size];
            plans.cover(spec, &r.key, 0, &mut covered)?;
            residual.insert(r.key.as_str(), covered.iter().map(|m| !m).collect());
        }
        plans.residual = residual;
        Ok(plans)
    }

    /// Mark the bits that decoded fields of `record` (sub-records included) cover, at `base`.
    fn cover(
        &self,
        spec: &Spec,
        record: &str,
        base: usize,
        covered: &mut [u8],
    ) -> std::result::Result<(), String> {
        for f in self.fields(record) {
            if f.ty == "record" {
                // switch bodies of variable records name no element: nothing to cover
                let Some(size) = f
                    .element
                    .as_deref()
                    .and_then(|el| spec.record(el))
                    .map(|r| r.size)
                else {
                    continue;
                };
                let el = f.element.as_deref().unwrap_or_default();
                for i in 0..f.count.unwrap_or(1) {
                    self.cover(spec, el, base + f.offset + i * size, covered)?;
                }
            } else if f.kind == "decoded" {
                let m = mask_of(f).map_err(|e| e.to_string())?;
                let at = base + f.offset;
                match m {
                    Some(m) => {
                        if let Some(b) = covered.get_mut(at) {
                            *b |= (m & 0xFF) as u8;
                        }
                    }
                    None => {
                        for b in covered.iter_mut().skip(at).take(f.size) {
                            *b = 0xFF;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// The non-derived fields of a record in `fields.json` order (empty for an unknown record).
    pub fn fields(&self, record: &str) -> &[&'static Field] {
        self.fields.get(record).map_or(&[], Vec::as_slice)
    }

    /// Per byte of the record, the bits that no decoded field covers.
    pub fn residual_mask(&self, record: &str) -> Option<&[u8]> {
        self.residual.get(record).map(Vec::as_slice)
    }
}

pub fn mask_of(f: &Field) -> Result<Option<u64>> {
    match &f.mask {
        None => Ok(None),
        Some(m) => u64::from_str_radix(m.trim_start_matches("0x"), 16)
            .map(Some)
            .map_err(|_| Error::Spec(format!("{}: bad mask {m}", f.key))),
    }
}

// ---------------------------------------------------------------------------------------------------- field values

/// A field whose bytes cannot be turned into a document value and are kept raw (`bcd_le` with a nibble above 9).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawField {
    /// The field key of `fields.json`.
    pub field: String,
    /// Absolute offset of the field.
    pub offset: usize,
    /// The bytes, hex.
    pub hex: String,
}

/// Decoded value of one field, or the raw bytes when the encoding does not apply.
#[derive(Debug, Clone, PartialEq)]
pub enum Decoded {
    Value(Value),
    Raw(String),
}

fn int_le(b: &[u8]) -> u64 {
    b.iter().rev().fold(0, |a, &x| (a << 8) | u64::from(x))
}

fn int_be(b: &[u8]) -> u64 {
    b.iter().fold(0, |a, &x| (a << 8) | u64::from(x))
}

fn sign_extend(v: u64, bytes: usize) -> i64 {
    let bits = bytes * 8;
    if bits >= 64 {
        v as i64
    } else if v & (1 << (bits - 1)) != 0 {
        (v | (u64::MAX << bits)) as i64
    } else {
        v as i64
    }
}

/// Integer type table: (signed, big endian, byte width).
pub fn int_shape(ty: &str) -> Option<(bool, bool, usize)> {
    Some(match ty {
        "u8" => (false, true, 1),
        "s8" => (true, true, 1),
        "u16be" => (false, true, 2),
        "s16be" => (true, true, 2),
        "u32be" => (false, true, 4),
        "u16le" => (false, false, 2),
        "s16le" => (true, false, 2),
        "u24le" => (false, false, 3),
        "u32le" => (false, false, 4),
        "s32le" => (true, false, 4),
        _ => return None,
    })
}

fn pad_char(f: &Field) -> Result<Option<char>> {
    match &f.padding {
        None => Ok(None),
        Some(p) => p
            .strip_prefix("U+")
            .and_then(|h| u32::from_str_radix(h, 16).ok())
            .and_then(char::from_u32)
            .map(Some)
            .ok_or_else(|| Error::Spec(format!("{}: bad padding {p}", f.key))),
    }
}

/// Text field: decode, then cut trailing pad characters (the pad rule of the field).
fn decode_text(f: &Field, bytes: &[u8], at: At) -> Result<Value> {
    let mut text: String = match f.ty.as_str() {
        "utf16be" | "utf16le" => {
            if !bytes.len().is_multiple_of(2) {
                return Err(at.err(format!("{}: odd byte count for UTF-16", f.key)));
            }
            let units: Vec<u16> = bytes
                .chunks(2)
                .map(|c| {
                    if f.ty == "utf16be" {
                        u16::from_be_bytes([c[0], c[1]])
                    } else {
                        u16::from_le_bytes([c[0], c[1]])
                    }
                })
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => String::from_utf8_lossy(bytes).into_owned(),
    };
    if let Some(p) = pad_char(f)? {
        text.truncate(text.trim_end_matches(p).len());
    }
    Ok(Value::String(text))
}

/// BCD, least significant byte first: two decimal digits per byte. `None` when a nibble is above 9.
fn bcd_le(bytes: &[u8]) -> Option<u64> {
    let mut v = 0u64;
    for &b in bytes.iter().rev() {
        let (hi, lo) = (u64::from(b >> 4), u64::from(b & 0x0F));
        if hi > 9 || lo > 9 {
            return None;
        }
        v = v * 100 + hi * 10 + lo;
    }
    Some(v)
}

fn enum_or_number(f: &Field, raw: i64) -> Result<Value> {
    if let Some(key) = &f.enum_key {
        let e = spec()?
            .enumeration(key)
            .ok_or_else(|| Error::Spec(format!("{}: unknown enum {key}", f.key)))?;
        if let Some(v) = e.values.iter().find(|v| v.value == raw) {
            return Ok(Value::String(v.name.clone()));
        }
    }
    Ok(Value::from(raw))
}

fn scaled(f: &Field, raw: i64) -> Value {
    match f.scale {
        Some(s) if s != 1 => Value::from(raw.wrapping_mul(s)),
        _ => Value::from(raw),
    }
}

/// Decode one element of a field from exactly its bytes `b`.
fn decode_one(f: &Field, b: &[u8], at: At) -> Result<Decoded> {
    let mask = mask_of(f)?;
    let shift = |m: u64| m.trailing_zeros();
    match f.ty.as_str() {
        "flag" | "bits" => {
            let byte = u64::from(*b.first().ok_or_else(|| at.err("empty field"))?);
            let (m, sh) = match mask {
                Some(m) => (m, shift(m)),
                None => (0xFF, 0),
            };
            let raw = ((byte & m) >> sh) as i64;
            Ok(Decoded::Value(if f.ty == "flag" {
                Value::Bool(raw != 0)
            } else {
                enum_or_number(f, raw).map(|v| match v {
                    Value::Number(_) => scaled(f, raw),
                    other => other,
                })?
            }))
        }
        "bcd_le" => Ok(match bcd_le(b) {
            Some(v) => Decoded::Value(scaled(f, v as i64)),
            None => Decoded::Raw(hex(b)),
        }),
        "utf16be" | "utf16le" | "ascii" | "utf8" => decode_text(f, b, at).map(Decoded::Value),
        "bitmap" => {
            if let Some(o) = &f.bit_order {
                if o != "lsb0" {
                    return Err(Error::Spec(format!("{}: unsupported bit_order {o}", f.key)));
                }
            }
            Ok(Decoded::Value(Value::Array(bitmap_bits(b))))
        }
        "bytes" => Ok(Decoded::Value(Value::String(hex(b)))),
        ty => {
            let (signed, big, width) = int_shape(ty)
                .ok_or_else(|| Error::Spec(format!("{}: unsupported type {ty}", f.key)))?;
            if b.len() < width {
                return Err(at.err(format!("{}: field shorter than its type", f.key)));
            }
            let mut v = if big {
                int_be(&b[..width])
            } else {
                int_le(&b[..width])
            };
            if let Some(m) = mask {
                v = (v & m) >> shift(m);
            }
            let raw = if signed && mask.is_none() {
                sign_extend(v, width)
            } else {
                v as i64
            };
            Ok(Decoded::Value(match &f.enum_key {
                Some(_) => enum_or_number(f, raw).map(|e| match e {
                    Value::Number(_) => scaled(f, raw),
                    other => other,
                })?,
                None => scaled(f, raw),
            }))
        }
    }
}

/// The indexes of the set bits of a bitmap, least significant bit first (bit g is bit `g % 8` of byte `g / 8`).
pub fn bitmap_bits(bytes: &[u8]) -> Vec<Value> {
    let mut out = Vec::new();
    for (i, b) in bytes.iter().enumerate() {
        for bit in 0..8 {
            if b & (1 << bit) != 0 {
                out.push(Value::from(i * 8 + bit));
            }
        }
    }
    out
}

/// Decode field `f` from the record bytes `rec` (`rec[f.offset..]` holds the field). A counted field (`count`) gives an
/// array of its elements.
pub fn decode_field(f: &Field, rec: &[u8], at: At) -> Result<Decoded> {
    let end = f.offset + f.size;
    let bytes = rec.get(f.offset..end).ok_or_else(|| {
        at.plus(f.offset)
            .err(format!("{}: record ends before the field", f.key))
    })?;
    match f.count {
        Some(n) if n > 1 && f.ty != "bitmap" && f.ty != "bytes" => {
            let each = f.size / n;
            let mut items = Vec::with_capacity(n);
            for i in 0..n {
                match decode_one(
                    f,
                    &bytes[i * each..(i + 1) * each],
                    at.plus(f.offset + i * each),
                )? {
                    Decoded::Value(v) => items.push(v),
                    Decoded::Raw(h) => return Ok(Decoded::Raw(h)),
                }
            }
            Ok(Decoded::Value(Value::Array(items)))
        }
        _ => decode_one(f, bytes, at.plus(f.offset)),
    }
}

/// Decode `fields` of a record (bytes `rec`, found at `at`) into `out` by `doc_key`; sub-record fields recurse (a
/// counted sub-record field with a `doc_key` becomes an array of objects; without a `doc_key` its fields write
/// their own keys). Returns the fields that had to stay raw.
pub fn decode_fields(
    fields: &[&Field],
    rec: &[u8],
    at: At,
    out: &mut Map<String, Value>,
) -> Result<Vec<RawField>> {
    let spec = spec()?;
    let mut raw = Vec::new();
    for f in fields {
        if f.ty == "record" {
            let el = f
                .element
                .as_deref()
                .ok_or_else(|| Error::Spec(format!("{}: record field without element", f.key)))?;
            let size = spec
                .record(el)
                .ok_or_else(|| Error::Spec(format!("{}: unknown record {el}", f.key)))?
                .size;
            let n = f.count.unwrap_or(1);
            let mut items = Vec::new();
            for i in 0..n {
                let off = f.offset + i * size;
                let sub = rec.get(off..off + size).ok_or_else(|| {
                    at.plus(off)
                        .err(format!("{}: record ends before the element", f.key))
                })?;
                let mut m = Map::new();
                let target = if f.doc_key.is_some() {
                    &mut m
                } else {
                    &mut *out
                };
                let r = decode_record_into(el, sub, at.plus(off), target)?;
                raw.extend(r);
                if f.doc_key.is_some() {
                    items.push(Value::Object(m));
                }
            }
            if let Some(k) = &f.doc_key {
                let v = if f.count.is_some() {
                    Value::Array(items)
                } else {
                    items.pop().unwrap_or(Value::Null)
                };
                set_path(out, k, v);
            }
        } else if let Some(k) = &f.doc_key {
            match decode_field(f, rec, at)? {
                Decoded::Value(v) => set_path(out, k, v),
                Decoded::Raw(h) => raw.push(RawField {
                    field: f.key.clone(),
                    offset: at.offset + f.offset,
                    hex: h,
                }),
            }
        }
    }
    Ok(raw)
}

fn decode_record_into(
    record: &str,
    buf: &[u8],
    at: At,
    out: &mut Map<String, Value>,
) -> Result<Vec<RawField>> {
    let p = plans()?;
    decode_fields(p.fields(record), buf, at, out)
}

/// Decode the record `record` from `buf` (at least the record's size) into `out`.
pub fn decode_record(
    record: &str,
    buf: &[u8],
    at: At,
    out: &mut Map<String, Value>,
) -> Result<Vec<RawField>> {
    let size = spec()?
        .record(record)
        .ok_or_else(|| Error::Spec(format!("unknown record {record}")))?
        .size;
    if buf.len() < size {
        return Err(at.err(format!("{record}: {} bytes, {size} needed", buf.len())));
    }
    decode_record_into(record, &buf[..size], at, out)
}

/// The bits of `buf` that no decoded field of `record` covers, as hex; `None` when all of them are 0.
pub fn residual_hex(record: &str, buf: &[u8]) -> Result<Option<String>> {
    let mask = plans()?
        .residual_mask(record)
        .ok_or_else(|| Error::Spec(format!("unknown record {record}")))?;
    let masked: Vec<u8> = mask.iter().zip(buf).map(|(m, b)| m & b).collect();
    Ok(masked.iter().any(|&b| b != 0).then(|| hex(&masked)))
}

// ---------------------------------------------------------------------------------------------------- regions

/// The regions of `format` valid in `layout` that have no parent, in file order.
pub fn top_regions(spec: &'static Spec, format: &str, layout: &str) -> Vec<&'static Region> {
    let mut v: Vec<_> = spec
        .regions
        .iter()
        .filter(|r| {
            r.format == format && r.parent.is_none() && r.layouts.iter().any(|l| l == layout)
        })
        .collect();
    v.sort_by_key(|r| r.offset);
    v
}

/// The sub-regions of `parent` valid in `layout`, in file order.
pub fn child_regions(spec: &'static Spec, parent: &str, layout: &str) -> Vec<&'static Region> {
    let mut v: Vec<_> = spec
        .regions
        .iter()
        .filter(|r| r.parent.as_deref() == Some(parent) && r.layouts.iter().any(|l| l == layout))
        .collect();
    v.sort_by_key(|r| r.offset);
    v
}

/// The top-level regions a container's document leaves undecoded: regions of kind `unknown` or `zero`, and regions
/// decoded elsewhere that list `container` in `raw_in` (the container program does not transfer them).
pub fn undecoded_regions(
    spec: &'static Spec,
    format: &str,
    layout: &str,
    container: &str,
) -> Vec<&'static Region> {
    top_regions(spec, format, layout)
        .into_iter()
        .filter(|r| {
            r.kind == "unknown" || r.kind == "zero" || r.raw_in.iter().any(|c| c == container)
        })
        .collect()
}

/// The `name` of the `unknown_hex` entries of a region: its `doc_name`, else the key after the format with the
/// `_<layout>` suffix removed and `_` written as `-`.
pub fn doc_name(r: &Region, layout: &str) -> String {
    if let Some(n) = &r.doc_name {
        return n.clone();
    }
    let short = r.key.split_once('.').map_or(r.key.as_str(), |(_, s)| s);
    let short = short.strip_suffix(&format!("_{layout}")).unwrap_or(short);
    short.replace('_', "-")
}

/// Split `buf[start..end]` into `(offset, length, is_zero)` pieces by the rule `rt_undecoded_listing`: a run of at
/// least `min_zero` zero bytes is a zero piece, a range that is zero all through is one zero piece.
pub fn segment(buf: &[u8], start: usize, end: usize, min_zero: usize) -> Vec<(usize, usize, bool)> {
    if end <= start {
        return Vec::new();
    }
    if buf[start..end].iter().all(|&b| b == 0) {
        return vec![(start, end - start, true)];
    }
    let mut zero_runs = Vec::new();
    let mut i = start;
    while i < end {
        if buf[i] == 0 {
            let mut j = i;
            while j < end && buf[j] == 0 {
                j += 1;
            }
            if j - i >= min_zero {
                zero_runs.push((i, j));
            }
            i = j;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::new();
    let mut pos = start;
    for (a, b) in zero_runs {
        if a > pos {
            out.push((pos, a - pos, false));
        }
        out.push((a, b - a, true));
        pos = b;
    }
    if pos < end {
        out.push((pos, end - pos, false));
    }
    out
}

/// One `unknown_hex` entry of the radio document: `{name, offset, length, zero, sha256}` for a zero piece (the hash of
/// the zero bytes), `{name, offset, length, unknown_hex}` otherwise.
pub fn unknown_entry(name: &str, offset: usize, chunk: &[u8], is_zero: bool) -> Value {
    let mut e = Map::new();
    e.insert("name".into(), name.into());
    e.insert("offset".into(), offset.into());
    e.insert("length".into(), chunk.len().into());
    if is_zero {
        e.insert("zero".into(), true.into());
        e.insert("sha256".into(), sha256_hex(chunk).into());
    } else {
        e.insert("unknown_hex".into(), hex(chunk).into());
    }
    Value::Object(e)
}

/// A run of consecutive items with equal content: `(first index, count)`; the content is in the first item.
pub fn runs<T: PartialEq>(items: impl IntoIterator<Item = (usize, T)>) -> Vec<(usize, usize, T)> {
    let mut out: Vec<(usize, usize, T)> = Vec::new();
    for (i, item) in items {
        match out.last_mut() {
            Some((first, count, content)) if *first + *count == i && *content == item => {
                *count += 1
            }
            _ => out.push((i, 1, item)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn field(v: Value) -> Field {
        let mut base = json!({"key": "t.f", "record": "t", "offset": 0, "size": 1, "type": "u8", "kind": "decoded"});
        for (k, x) in v.as_object().unwrap() {
            base[k] = x.clone();
        }
        serde_json::from_value(base).unwrap()
    }

    fn val(f: &Field, bytes: &[u8]) -> Value {
        match decode_field(f, bytes, At::new(0, "t")).unwrap() {
            Decoded::Value(v) => v,
            Decoded::Raw(h) => panic!("raw {h}"),
        }
    }

    #[test]
    fn integers_of_every_width_and_order() {
        let cases: &[(&str, usize, &[u8], i64)] = &[
            ("u8", 1, &[0xFE], 254),
            ("s8", 1, &[0xFE], -2),
            ("u16be", 2, &[0x01, 0x02], 0x0102),
            ("s16be", 2, &[0xFF, 0xFE], -2),
            ("u32be", 4, &[0, 0, 1, 0], 256),
            ("u16le", 2, &[0x02, 0x01], 0x0102),
            ("s16le", 2, &[0xFE, 0xFF], -2),
            ("u24le", 3, &[1, 2, 3], 0x030201),
            ("u32le", 4, &[1, 0, 0, 0], 1),
            ("s32le", 4, &[0xFF, 0xFF, 0xFF, 0xFF], -1),
        ];
        for (ty, size, bytes, want) in cases {
            let f = field(json!({"type": ty, "size": size}));
            assert_eq!(val(&f, bytes), json!(want), "{ty}");
        }
    }

    #[test]
    fn scale_multiplies_the_raw_value() {
        let f = field(json!({"type": "u16be", "size": 2, "scale": 10}));
        assert_eq!(val(&f, &[0x00, 0x96]), json!(1500));
    }

    #[test]
    fn masks_flags_and_bits() {
        let flag = field(json!({"type": "flag", "mask": "0x80"}));
        assert_eq!(val(&flag, &[0x80]), json!(true));
        assert_eq!(val(&flag, &[0x7F]), json!(false));
        let bits = field(json!({"type": "bits", "mask": "0x1C"}));
        assert_eq!(val(&bits, &[0b0001_0100]), json!(5));
        let masked_int = field(json!({"type": "u8", "mask": "0x0F"}));
        assert_eq!(val(&masked_int, &[0xAB]), json!(0x0B));
    }

    #[test]
    fn enums_name_known_values_and_keep_unknown_numbers() {
        let f = field(json!({"type": "bits", "mask": "0x1F", "enum": "ftx1.mode"}));
        assert_eq!(val(&f, &[0x01]), json!("USB"));
        assert_eq!(
            val(&f, &[0x1F]),
            json!(31),
            "outside the table: the raw number"
        );
        let u = field(json!({"type": "u8", "enum": "ftx1.ctcss"}));
        assert_eq!(val(&u, &[12]), json!("100.0"));
        assert_eq!(val(&u, &[200]), json!(200));
        let missing = field(json!({"type": "u8", "enum": "no.such"}));
        assert!(matches!(
            decode_field(&missing, &[0], At::new(0, "t")),
            Err(Error::Spec(_))
        ));
    }

    #[test]
    fn bcd_little_endian_and_raw_fallback() {
        let f = field(json!({"type": "bcd_le", "size": 4, "scale": 10}));
        assert_eq!(val(&f, &[0x00, 0x50, 0x57, 0x14]), json!(145_750_000));
        assert_eq!(
            decode_field(&f, &[0x00, 0x5A, 0x57, 0x14], At::new(0, "t")).unwrap(),
            Decoded::Raw("005a5714".into()),
            "a nibble above 9 keeps the bytes raw"
        );
        let mut out = Map::new();
        let f2 = field(json!({"type": "bcd_le", "size": 4, "doc_key": "x.y"}));
        let raw = decode_fields(&[&f2], &[0xFF, 0, 0, 0], At::new(40, "t"), &mut out).unwrap();
        assert!(out.is_empty());
        assert_eq!(
            raw,
            vec![RawField {
                field: "t.f".into(),
                offset: 40,
                hex: "ff000000".into()
            }]
        );
    }

    #[test]
    fn text_is_cut_at_the_pad_character() {
        let f = field(json!({"type": "utf16be", "size": 12, "chars": 6, "padding": "U+0020"}));
        let mut b = Vec::new();
        for c in "AB\u{c4}  ".encode_utf16() {
            b.extend(c.to_be_bytes());
        }
        b.extend([0, 0x20]);
        assert_eq!(val(&f, &b), json!("AB\u{c4}"));
        let all_pad = vec![0, 0x20, 0, 0x20, 0, 0x20, 0, 0x20, 0, 0x20, 0, 0x20];
        assert_eq!(val(&f, &all_pad), json!(""));
        let a = field(json!({"type": "ascii", "size": 6, "padding": "U+0000"}));
        assert_eq!(val(&a, b"AB\0\0\0\0"), json!("AB"));
        let le = field(json!({"type": "utf16le", "size": 4, "padding": "U+0000"}));
        assert_eq!(val(&le, &[0x41, 0, 0, 0]), json!("A"));
        assert!(decode_field(&le, &[0x41], At::new(0, "t")).is_err());
    }

    #[test]
    fn bitmaps_list_the_set_bits_lsb_first() {
        let f = field(json!({"type": "bitmap", "size": 3, "bit_order": "lsb0"}));
        assert_eq!(val(&f, &[0b0000_0101, 0, 0b1000_0000]), json!([0, 2, 23]));
        assert_eq!(val(&f, &[0, 0, 0]), json!([]));
        let bad = field(json!({"type": "bitmap", "size": 1, "bit_order": "msb0"}));
        assert!(decode_field(&bad, &[0], At::new(0, "t")).is_err());
    }

    #[test]
    fn counted_values_become_arrays() {
        let f = field(json!({"type": "u8", "size": 3, "count": 3}));
        assert_eq!(val(&f, &[1, 2, 3]), json!([1, 2, 3]));
        let s = field(json!({"type": "ascii", "size": 4, "count": 2, "padding": "U+0000"}));
        assert_eq!(val(&s, b"A\0BC"), json!(["A", "BC"]));
    }

    #[test]
    fn a_short_record_is_a_parse_error_with_offset_and_region() {
        let f = field(json!({"type": "u16be", "size": 2, "offset": 3}));
        let e = decode_field(&f, &[0, 0, 0, 0], At::new(100, "r.x")).unwrap_err();
        let loc = e.location().unwrap();
        assert_eq!((loc.offset, loc.region.as_str()), (103, "r.x"));
        assert!(decode_record(
            "ftx1.channel_record",
            &[0; 3],
            At::new(7, "r"),
            &mut Map::new()
        )
        .is_err());
        assert!(decode_record("no.such", &[0; 3], At::new(7, "r"), &mut Map::new()).is_err());
    }

    #[test]
    fn a_channel_record_decodes_by_doc_key_and_leaves_residual_bits() {
        let mut rec = vec![0u8; 89];
        rec[0] = 0x80 | 0x40 | 6; // tag, ipo AMP1 (2 << 5 would be AMP2), mode FM
        rec[55..59].copy_from_slice(&145_500_000u32.to_be_bytes());
        rec[1] |= 0x10; // an unnamed bit
        let mut out = Map::new();
        let raw = decode_record("ftx1.channel_record", &rec, At::new(0, "r"), &mut out).unwrap();
        assert!(raw.is_empty());
        let doc = Value::Object(out);
        assert_eq!(doc["tag"], json!(true));
        assert_eq!(doc["mode"], json!("FM"));
        assert_eq!(doc["freq_hz"], json!(145_500_000));
        assert!(doc["modes"]["SSB"].get("agc").is_some());
        assert!(doc["modes"]["FM"].is_object());
        let res = residual_hex("ftx1.channel_record", &rec).unwrap().unwrap();
        assert_eq!(res.len(), 178);
        assert_eq!(&res[2..4], "10", "only the unnamed bit is residual");
        assert_eq!(
            residual_hex("ftx1.channel_record", &[0u8; 89]).unwrap(),
            None
        );
        assert!(residual_hex("no.such", &[]).is_err());
        assert!(plans()
            .unwrap()
            .residual_mask("ftx1.channel_record")
            .is_some());
        assert!(plans().unwrap().fields("no.such").is_empty());
    }

    #[test]
    fn counted_sub_records_with_a_doc_key_become_an_array_of_objects() {
        let spec = spec().unwrap();
        let f = spec
            .fields
            .iter()
            .find(|f| f.key == "ftx1.qmb.channels")
            .unwrap();
        let mut rec = vec![0u8; f.offset + f.size];
        rec[f.offset + 55..f.offset + 59].copy_from_slice(&7_000_000u32.to_be_bytes());
        let mut out = Map::new();
        decode_fields(&[f], &rec, At::new(0, "r"), &mut out).unwrap();
        let qmb = out["qmb"].as_array().unwrap();
        assert_eq!(qmb.len(), 10);
        assert_eq!(qmb[0]["freq_hz"], json!(7_000_000));
        // the record ending before the elements is an error
        assert!(decode_fields(&[f], &rec[..100], At::new(0, "r"), &mut Map::new()).is_err());
    }

    #[test]
    fn paths_set_and_get() {
        let mut m = Map::new();
        set_path(&mut m, "a.b.c", json!(1));
        set_path(&mut m, "a.b.d", json!(2));
        set_path(&mut m, "a.x", json!(3));
        set_path(&mut m, "a.x.y", json!(4)); // replaces the non-object
        let mut v = Value::Object(m);
        assert_eq!(get_path(&v, "a.b.d"), Some(&json!(2)));
        assert_eq!(get_path(&v, "a.x.y"), Some(&json!(4)));
        assert_eq!(get_path(&v, "a.q"), None);
        *get_path_mut(&mut v, "a.b.c").unwrap() = json!(9);
        assert_eq!(v["a"]["b"]["c"], json!(9));
        assert!(get_path_mut(&mut v, "z").is_none());
    }

    #[test]
    fn hex_round_trips() {
        assert_eq!(hex(&[0, 0xAB, 0xFF]), "00abff");
        assert_eq!(from_hex("00abff"), Some(vec![0, 0xAB, 0xFF]));
        assert_eq!(from_hex("0"), None);
        assert_eq!(from_hex("zz"), None);
        assert_eq!(from_hex("é"), None);
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn b64z_round_trips_by_decoded_bytes() {
        let raw: Vec<u8> = (0..5000u32).map(|i| (i / 40) as u8).collect();
        let text = b64z_encode(&raw);
        assert!(text.len() < raw.len());
        assert_eq!(b64z_decode(&text).unwrap(), raw);
        assert!(matches!(b64z_decode("!!"), Err(Error::Document(_))));
        assert!(matches!(b64z_decode("AAAA"), Err(Error::Document(_))));
    }

    #[test]
    fn segments_follow_the_zero_run_rule() {
        // all zero: one zero piece
        assert_eq!(segment(&[0; 10], 2, 8, 4), vec![(2, 6, true)]);
        // empty range
        assert!(segment(&[1; 4], 3, 3, 4).is_empty());
        // short zero runs stay inside a non-zero piece, long ones split
        let mut b = vec![1u8; 20];
        b[3..5].fill(0); // 2 zeros: stays
        b[10..16].fill(0); // 6 zeros: splits
        assert_eq!(
            segment(&b, 0, 20, 4),
            vec![(0, 10, false), (10, 6, true), (16, 4, false)]
        );
        // a zero run at the start and at the end
        let mut c = vec![0u8; 12];
        c[5] = 9;
        assert_eq!(
            segment(&c, 0, 12, 3),
            vec![(0, 5, true), (5, 1, false), (6, 6, true)]
        );
    }

    #[test]
    fn unknown_entries_have_the_two_shapes() {
        let z = unknown_entry("adj", 10, &[0, 0], true);
        assert_eq!(z["zero"], json!(true));
        assert_eq!(z["sha256"].as_str().unwrap().len(), 64);
        assert!(z.get("unknown_hex").is_none());
        let u = unknown_entry("adj", 10, &[1, 2], false);
        assert_eq!(u["unknown_hex"], json!("0102"));
        assert_eq!(u["length"], json!(2));
        assert!(u.get("zero").is_none());
    }

    #[test]
    fn equal_neighbours_group_into_runs() {
        let items = vec![(0, "a"), (1, "a"), (2, "b"), (4, "b"), (5, "b"), (6, "a")];
        assert_eq!(
            runs(items),
            vec![(0, 2, "a"), (2, 1, "b"), (4, 2, "b"), (6, 1, "a")]
        );
        assert!(runs(Vec::<(usize, u8)>::new()).is_empty());
    }

    #[test]
    fn region_names_and_listing() {
        let s = spec().unwrap();
        let r = s.region("ftx1_image.status_new").unwrap();
        assert_eq!(doc_name(r, "new"), "status");
        let r = s.region("ftx1_image.model_select").unwrap();
        assert_eq!(doc_name(r, "new"), "model-select");
        let listed: Vec<_> = undecoded_regions(s, "ftx1_image", "new", "ftx1_adms")
            .iter()
            .map(|r| doc_name(r, "new"))
            .collect();
        assert_eq!(listed.first().map(String::as_str), Some("mgmt"));
        assert!(listed.contains(&"band-stack".to_string()));
        assert!(!listed.contains(&"home".to_string()));
        assert!(child_regions(s, "ftx1_image.mem_ch_new", "new").len() == 5);
        assert!(top_regions(s, "ftx1_image", "new")
            .windows(2)
            .all(|w| w[0].offset < w[1].offset));
        let named: Region =
            serde_json::from_value(json!({"key": "a.b", "format": "a", "layouts": ["x"],
            "offset": 0, "size": 1, "kind": "zero", "name": "n", "doc_name": "custom"}))
            .unwrap();
        assert_eq!(doc_name(&named, "x"), "custom");
    }
}
