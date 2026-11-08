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
//! * the stored integers of a field ([`raw_get`], [`raw_put`]: the whole stored unit, the mask of an integer type is
//!   not applied; [`stored_int`]/[`put_stored_at`] are the masked pair the document codec uses);
//! * the encoder, the inverse of the decoder for every field type: [`encode_field`] (one value), [`encode_fields`] /
//!   [`encode_record`] (a record from a document by `doc_key`, with [`Missing`] and [`EncodeOptions`]),
//!   [`apply_residual`] (the `unknown_hex` bits), [`encode_doc`] (the strict form RT uses), [`to_raw`],
//!   [`text_field_bytes`], [`bitmap_bytes`]; the enum tables and fields by key live in [`Plans`];
//! * the `b64z` form of large raw blocks ([`b64z_encode`], [`b64z_decode`]) and small helpers ([`hex`], [`set_path`]).
//!
//! Rules of the decoder that the formats share: a fixed byte field is text when it is printable ASCII (0xDF is the
//! degree sign), else `{"hex": ...}` of the whole field; fields that share a `doc_key` with a `doc_part` are parts of
//! one string, joined with their `doc_join`; a counted sub-record without a `doc_key` writes its fields' own keys.
//!
//! Format modules call these and add only what the spec says lives in code.

#![allow(clippy::chunks_exact_to_as_chunks)]

use std::collections::{BTreeMap, HashMap};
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

/// JSON text as Python's `json.dumps(v, sort_keys=True)` writes it (separators `, ` and `: `, non-ASCII escaped, UTF-16
/// surrogate pairs): the text the `radio_digest` of an RT override entry hashes.
pub fn py_dumps(v: &Value) -> String {
    let mut out = String::new();
    py_dumps_into(v, &mut out);
    out
}

fn py_dumps_into(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => py_string(s, out),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                py_dumps_into(x, out);
            }
            out.push(']');
        }
        Value::Object(m) => {
            out.push('{');
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                py_string(k, out);
                out.push_str(": ");
                py_dumps_into(&m[k], out);
            }
            out.push('}');
        }
    }
}

fn py_string(s: &str, out: &mut String) {
    use std::fmt::Write as _;
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            ' '..='~' => out.push(c),
            _ => {
                let mut b = [0u16; 2];
                for u in c.encode_utf16(&mut b) {
                    let _ = write!(out, "\\u{u:04x}");
                }
            }
        }
    }
    out.push('"');
}

/// `radio_digest` of an RT override entry (rule `rt_vendor_only_keys.digest`): the first 16 hex digits of the SHA-256
/// of the radio entry as Python JSON with sorted keys, without the derived keys `tx_hz` and `tx_derived_by`.
pub fn radio_digest(entry: &Map<String, Value>) -> String {
    let kept: Map<String, Value> = entry
        .iter()
        .filter(|(k, _)| k.as_str() != "tx_hz" && k.as_str() != "tx_derived_by")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    sha256_hex(py_dumps(&Value::Object(kept)).as_bytes())[..16].to_owned()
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
    /// Non-derived fields per record, ordered by offset and, at one offset, by larger mask first.
    fields: HashMap<&'static str, Vec<&'static Field>>,
    residual: HashMap<&'static str, Vec<u8>>,
    by_key: HashMap<&'static str, &'static Field>,
    enum_by_name: HashMap<&'static str, HashMap<&'static str, i64>>,
    enum_by_value: HashMap<&'static str, HashMap<i64, &'static str>>,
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
        let mut by_key = HashMap::new();
        for f in spec.fields.iter().filter(|f| !f.derived) {
            fields.entry(f.record.as_str()).or_default().push(f);
            by_key.insert(f.key.as_str(), f);
        }
        for list in fields.values_mut() {
            list.sort_by_key(|f| {
                (
                    f.offset,
                    std::cmp::Reverse(mask_of(f).ok().flatten().unwrap_or(0xFF)),
                )
            });
        }
        let mut enum_by_name = HashMap::new();
        let mut enum_by_value = HashMap::new();
        for e in &spec.enums {
            enum_by_name.insert(
                e.key.as_str(),
                e.values
                    .iter()
                    .map(|v| (v.name.as_str(), v.value))
                    .collect(),
            );
            enum_by_value.insert(
                e.key.as_str(),
                e.values
                    .iter()
                    .map(|v| (v.value, v.name.as_str()))
                    .collect(),
            );
        }
        let mut plans = Plans {
            fields,
            residual: HashMap::new(),
            by_key,
            enum_by_name,
            enum_by_value,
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

    /// The non-derived fields of a record ordered by offset (empty for an unknown record).
    pub fn fields(&self, record: &str) -> &[&'static Field] {
        self.fields.get(record).map_or(&[], Vec::as_slice)
    }

    /// A non-derived field by its key.
    pub fn field(&self, key: &str) -> Result<&'static Field> {
        self.by_key
            .get(key)
            .copied()
            .ok_or_else(|| Error::Spec(format!("fields.json has no field {key}")))
    }

    /// The code of the value `name` of enum `key`.
    pub fn enum_code(&self, key: &str, name: &str) -> Option<i64> {
        self.enum_by_name.get(key)?.get(name).copied()
    }

    /// The name of the value `code` of enum `key`.
    pub fn enum_name(&self, key: &str, code: i64) -> Option<&'static str> {
        self.enum_by_value.get(key)?.get(&code).copied()
    }

    /// The names of enum `key` in table order.
    pub fn enum_names(&self, key: &str) -> Result<Vec<&'static str>> {
        Ok(spec()?
            .enumeration(key)
            .ok_or_else(|| Error::Spec(format!("enums.json has no enum {key}")))?
            .values
            .iter()
            .map(|v| v.name.as_str())
            .collect())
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

/// Text of a fixed byte field: printable ASCII (0xDF is the degree sign) with trailing zeros removed, else
/// `{"hex": ...}` of the whole field.
pub fn ascii_doc(b: &[u8]) -> Value {
    let end = b.iter().rposition(|&c| c != 0).map_or(0, |p| p + 1);
    let t = &b[..end];
    if t.iter().all(|&c| (32..127).contains(&c) || c == 0xDF) {
        Value::String(
            t.iter()
                .map(|&c| if c == 0xDF { '\u{b0}' } else { c as char })
                .collect(),
        )
    } else {
        serde_json::json!({ "hex": hex(b) })
    }
}

/// Text field: decode, then cut trailing pad characters (the pad rule of the field).
fn decode_text(f: &Field, bytes: &[u8], at: At) -> Result<Value> {
    let mut text: String = match f.ty.as_str() {
        "ascii" => return Ok(ascii_doc(bytes)),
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

/// UTF-16 little endian text up to the first zero character.
pub fn utf16le_text(b: &[u8]) -> String {
    let units: Vec<u16> = b
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    String::from_utf16_lossy(&units)
        .split('\0')
        .next()
        .unwrap_or_default()
        .to_owned()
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

fn scaled(f: &Field, raw: i64) -> i64 {
    f.scale.map_or(raw, |s| raw.wrapping_mul(s))
}

/// A stored number as document value: the enum name if the field has an enum and the table has the value, else the
/// number times the field's `scale`.
fn number_doc(f: &Field, raw: i64) -> Result<Value> {
    if let Some(key) = &f.enum_key {
        let p = plans()?;
        if !p.enum_by_name.contains_key(key.as_str()) {
            return Err(Error::Spec(format!("{}: unknown enum {key}", f.key)));
        }
        if let Some(n) = p.enum_name(key, raw) {
            return Ok(Value::String(n.to_owned()));
        }
    }
    Ok(Value::from(scaled(f, raw)))
}

/// The stored integer of one element of a field from exactly its bytes `b`: a `flag` or `bits` value (masked and shifted
/// down), or an integer type (masked and shifted down when the field has a mask, else sign extended for the signed
/// types). `None` when `f` is of another type or `b` is too short.
pub fn stored_int(f: &Field, b: &[u8]) -> Result<Option<i64>> {
    let mask = mask_of(f)?;
    if f.ty == "flag" || f.ty == "bits" {
        let Some(&byte) = b.first() else {
            return Ok(None);
        };
        let (m, sh) = mask.map_or((0xFF, 0), |m| (m, m.trailing_zeros()));
        return Ok(Some(((u64::from(byte) & m) >> sh) as i64));
    }
    let Some((signed, big, width)) = int_shape(&f.ty) else {
        return Ok(None);
    };
    let Some(b) = b.get(..width) else {
        return Ok(None);
    };
    let mut v = if big { int_be(b) } else { int_le(b) };
    if let Some(m) = mask {
        v = (v & m) >> m.trailing_zeros();
    }
    Ok(Some(if signed && mask.is_none() {
        sign_extend(v, width)
    } else {
        v as i64
    }))
}

/// Decode one element of a field from exactly its bytes `b`.
fn decode_one(f: &Field, b: &[u8], at: At) -> Result<Decoded> {
    match f.ty.as_str() {
        "bcd_le" => Ok(match bcd_le(b) {
            Some(v) => Decoded::Value(Value::from(scaled(f, v as i64))),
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
            if int_shape(ty).is_none() && ty != "flag" && ty != "bits" {
                return Err(Error::Spec(format!("{}: unsupported type {ty}", f.key)));
            }
            let raw = stored_int(f, b)?.ok_or_else(|| {
                at.err(if b.is_empty() {
                    "empty field".to_owned()
                } else {
                    format!("{}: field shorter than its type", f.key)
                })
            })?;
            Ok(Decoded::Value(if ty == "flag" {
                Value::Bool(raw != 0)
            } else {
                number_doc(f, raw)?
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

/// How Python's `str()` writes a document value that is joined into a string.
fn plain_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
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
        Some(n) if n >= 1 && f.ty != "bitmap" && f.ty != "bytes" => {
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
    // parts of one string: (doc_key, doc_join) -> position -> text
    let mut parts: BTreeMap<(&str, &str), BTreeMap<usize, String>> = BTreeMap::new();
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
            match (decode_field(f, rec, at)?, f.doc_part) {
                (Decoded::Value(v), Some(part)) => {
                    let join = f.doc_join.as_deref().unwrap_or_default();
                    parts
                        .entry((k, join))
                        .or_default()
                        .insert(part, plain_text(&v));
                }
                (Decoded::Raw(h), Some(part)) => {
                    let join = f.doc_join.as_deref().unwrap_or_default();
                    parts.entry((k, join)).or_default().insert(part, h);
                }
                (Decoded::Value(v), None) => set_path(out, k, v),
                (Decoded::Raw(h), None) => raw.push(RawField {
                    field: f.key.clone(),
                    offset: at.offset + f.offset,
                    hex: h,
                }),
            }
        }
    }
    for ((key, join), ps) in parts {
        let text = ps.values().cloned().collect::<Vec<_>>().join(join);
        set_path(out, key, Value::String(text));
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

/// Decode record `record` found at `base` of `buf` into `out`; fields that stay raw (`bcd_le` with a nibble above 9)
/// are left out. The document-only form of [`decode_record`] for records inside a larger buffer.
pub fn decode_doc(
    record: &str,
    buf: &[u8],
    base: usize,
    out: &mut Map<String, Value>,
) -> Result<()> {
    let rec = buf.get(base..).unwrap_or_default();
    decode_record(record, rec, At::new(base, record), out).map(|_| ())
}

/// The document value of field `f` of the record at `base` of `buf`; bytes that stay raw give their hex.
pub fn field_doc(f: &Field, buf: &[u8], base: usize) -> Result<Value> {
    let rec = buf.get(base..).unwrap_or_default();
    Ok(match decode_field(f, rec, At::new(base, &f.record))? {
        Decoded::Value(v) => v,
        Decoded::Raw(h) => Value::String(h),
    })
}

/// A stored enum value as document value: the name, or the number when the table has no such value (no scale).
pub fn enum_out(f: &Field, raw: i64) -> Value {
    f.enum_key
        .as_deref()
        .and_then(|e| plans().ok()?.enum_name(e, raw))
        .map_or_else(|| Value::from(raw), |n| Value::String(n.to_owned()))
}

/// The bits of `buf` that no decoded field of `record` covers, as hex; `None` when all of them are 0.
pub fn residual_hex(record: &str, buf: &[u8]) -> Result<Option<String>> {
    let masked = residual(record, buf)?;
    Ok(masked.iter().any(|&b| b != 0).then(|| hex(&masked)))
}

/// The bits of `buf` that no decoded field of `record` covers (the bytes [`residual_hex`] writes as hex).
pub fn residual(record: &str, buf: &[u8]) -> Result<Vec<u8>> {
    let mask = plans()?
        .residual_mask(record)
        .ok_or_else(|| Error::Spec(format!("unknown record {record}")))?;
    Ok(mask.iter().zip(buf).map(|(m, b)| m & b).collect())
}

// ---------------------------------------------------------------------------------------------------- raw values

/// The stored value of a field.
#[derive(Debug, Clone, PartialEq)]
pub enum Raw {
    Int(i64),
    List(Vec<i64>),
    Bytes(Vec<u8>),
}

fn short(f: &Field, off: usize) -> Error {
    Error::parse(
        off,
        f.record.clone(),
        format!("{}: the data ends before the field", f.key),
    )
}

/// The stored value of field `f` of the record that starts at `base` of `buf` (no enum, scale or text rule applied;
/// the inverse of [`raw_put`]).
/// For the integer types this is the whole stored word: a `mask` is *not* applied (unlike [`stored_int`], which the
/// decoder uses); see [`put_stored_at`] for the masked inverse of the decoder.
pub fn raw_get(f: &Field, buf: &[u8], base: usize) -> Result<Raw> {
    let off = base + f.offset;
    let ty = f.ty.as_str();
    if ty == "flag" || ty == "bits" {
        let m = mask_of(f)?.ok_or_else(|| Error::Spec(format!("{}: no mask", f.key)))?;
        let b = u64::from(*buf.get(off).ok_or_else(|| short(f, off))?);
        return Ok(Raw::Int(((b & m) >> m.trailing_zeros()) as i64));
    }
    if let Some((signed, big, width)) = int_shape(ty) {
        let one = |i: usize| -> Result<i64> {
            let at = off + i * width;
            let b = buf.get(at..at + width).ok_or_else(|| short(f, at))?;
            let v = if big { int_be(b) } else { int_le(b) };
            Ok(if signed {
                sign_extend(v, width)
            } else {
                v as i64
            })
        };
        return match f.count.filter(|&c| c > 0) {
            Some(n) => Ok(Raw::List((0..n).map(one).collect::<Result<Vec<_>>>()?)),
            None => Ok(Raw::Int(one(0)?)),
        };
    }
    Ok(Raw::Bytes(
        buf.get(off..off + f.size)
            .ok_or_else(|| short(f, off))?
            .to_vec(),
    ))
}

/// Store `value` into field `f` of the record at `base` of `buf` (bit fields keep the other bits of the byte).
pub fn raw_put(f: &Field, buf: &mut [u8], base: usize, value: i64) -> Result<()> {
    let off = base + f.offset;
    let ty = f.ty.as_str();
    let bad = |what: &str| Error::Document(format!("{}: value {value} {what}", f.key));
    if ty == "flag" || ty == "bits" {
        let m = mask_of(f)?.ok_or_else(|| Error::Spec(format!("{}: no mask", f.key)))?;
        let sh = m.trailing_zeros();
        if value < 0 || ((value as u64) << sh) & !m != 0 {
            return Err(bad("does not fit the mask"));
        }
        let b = buf.get_mut(off).ok_or_else(|| short(f, off))?;
        *b = (*b & !(m as u8)) | ((value as u8) << sh);
        return Ok(());
    }
    let (signed, big, width) = int_shape(ty).ok_or_else(|| bad("cannot be stored as raw bytes"))?;
    if f.count.is_some_and(|c| c > 0) {
        return Err(bad("is not a list"));
    }
    let fits = if signed {
        let half = 1i128 << (width * 8 - 1);
        (-half..half).contains(&i128::from(value))
    } else {
        (0..(1i128 << (width * 8))).contains(&i128::from(value))
    };
    if !fits {
        return Err(bad(&format!("is out of range for {ty}")));
    }
    let bytes = (value as u64).to_le_bytes();
    let dst = buf.get_mut(off..off + width).ok_or_else(|| short(f, off))?;
    for (i, d) in dst.iter_mut().enumerate() {
        *d = if big { bytes[width - 1 - i] } else { bytes[i] };
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------- encoding

/// Bytes of a fixed text field from made-up text (the inverse of [`ascii_doc`] for printable text).
pub fn text_bytes(text: &str, size: usize) -> Result<Vec<u8>> {
    let mut b: Vec<u8> = text
        .chars()
        .map(|c| {
            if c == '\u{b0}' {
                Ok(0xDF)
            } else {
                u8::try_from(u32::from(c)).map_err(|_| ())
            }
        })
        .collect::<std::result::Result<_, _>>()
        .map_err(|_| Error::Document(format!("text {text:?} has a character above U+00FF")))?;
    if b.len() > size {
        return Err(Error::Document(format!(
            "text {text:?} is longer than {size} bytes"
        )));
    }
    b.resize(size, 0);
    Ok(b)
}

/// The value at the dotted `path` of a document, or a document error.
pub fn lookup<'a>(doc: &'a Value, path: &str) -> Result<&'a Value> {
    get_path(doc, path).ok_or_else(|| Error::Document(format!("the document has no key {path}")))
}

/// The stored integer of a document value (enum name, flag, scale): the inverse of the number rule of the decoder.
pub fn to_raw(f: &Field, v: &Value) -> Result<i64> {
    if let (Some(e), Value::String(name)) = (f.enum_key.as_deref(), v) {
        return plans()?
            .enum_code(e, name)
            .ok_or_else(|| Error::Document(format!("{}: {name:?} is not in enum {e}", f.key)));
    }
    if f.ty == "flag" {
        return Ok(i64::from(match v {
            Value::Bool(b) => *b,
            Value::Null => false,
            Value::Number(n) => n.as_f64() != Some(0.0),
            Value::String(s) => !s.is_empty(),
            _ => true,
        }));
    }
    let n = v
        .as_i64()
        .ok_or_else(|| Error::Document(format!("{}: expected an integer, got {v}", f.key)))?;
    let scale = f.scale.unwrap_or(1);
    if scale != 0 && n % scale != 0 {
        return Err(Error::Document(format!(
            "{}: {n} is not a multiple of {scale}",
            f.key
        )));
    }
    Ok(if scale == 0 { n } else { n / scale })
}

/// What an encoder does with a field whose `doc_key` the document lacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    /// A document error naming the key (a document must be complete unless a base supplies the bytes).
    Error,
    /// The bytes already in the buffer stay (a template or earlier content is the base).
    Keep,
}

/// Options of the document encoder ([`encode_fields`]).
#[derive(Debug, Clone, Copy)]
pub struct EncodeOptions {
    pub missing: Missing,
    /// Encode only fields of kind `decoded` (the rule of [`encode_doc`]); else every field that has a `doc_key`, so the
    /// fields of kind `zero` that the document still carries (reserved bitmaps) are written, too.
    pub decoded_only: bool,
}

impl EncodeOptions {
    /// Every key must be present; every field with a `doc_key` is written.
    pub const STRICT: EncodeOptions = EncodeOptions {
        missing: Missing::Error,
        decoded_only: false,
    };
    /// Keys the document lacks keep the bytes of the buffer.
    pub const KEEP: EncodeOptions = EncodeOptions {
        missing: Missing::Keep,
        decoded_only: false,
    };
}

fn missing_key(f: &Field, key: &str, opts: EncodeOptions) -> Result<()> {
    match opts.missing {
        Missing::Error => Err(Error::Document(format!(
            "the document has no key {key} (field {})",
            f.key
        ))),
        Missing::Keep => Ok(()),
    }
}

/// Store a stored integer into the element of field `f` that starts at the absolute offset `off` of `buf`: the exact
/// inverse of [`stored_int`].
///
/// **Masked integers (decision).** [`stored_int`] (the decoder) masks and shifts down the integer types, too, when a
/// field has a `mask` (a 16-bit word holding two sub-fields), and a `flag`/`bits` value is always masked. This function
/// is its inverse: it clears the mask bits, ORs in `value << shift` and leaves every other bit of the word alone, and a
/// value that does not fit the mask is refused. [`raw_get`]/[`raw_put`] are *not* part of that pair: they move the
/// whole stored unit of the field (mask ignored for the integer types) and stay that way because the RT converter
/// relies on it for whole-word fields. The document encoder never calls them.
pub fn put_stored_at(f: &Field, buf: &mut [u8], off: usize, value: i64) -> Result<()> {
    let ty = f.ty.as_str();
    let bad = |what: &str| Error::Document(format!("{}: value {value} {what}", f.key));
    let mask = mask_of(f)?;
    if ty == "flag" || ty == "bits" {
        let m = mask.ok_or_else(|| Error::Spec(format!("{}: no mask", f.key)))?;
        let sh = m.trailing_zeros();
        if value < 0 || ((value as u64) << sh) & !m != 0 || m > 0xFF {
            return Err(bad("does not fit the mask"));
        }
        let b = buf.get_mut(off).ok_or_else(|| short(f, off))?;
        *b = (*b & !(m as u8)) | ((value as u8) << sh);
        return Ok(());
    }
    let (signed, big, width) =
        int_shape(ty).ok_or_else(|| bad("cannot be stored as an integer"))?;
    let dst = buf.get_mut(off..off + width).ok_or_else(|| short(f, off))?;
    let word = if let Some(m) = mask {
        let sh = m.trailing_zeros();
        if value < 0 || ((value as u64) << sh) & !m != 0 {
            return Err(bad("does not fit the mask"));
        }
        let old = if big { int_be(dst) } else { int_le(dst) };
        (old & !m) | ((value as u64) << sh)
    } else {
        let fits = if signed {
            let half = 1i128 << (width * 8 - 1);
            (-half..half).contains(&i128::from(value))
        } else {
            (0..(1i128 << (width * 8))).contains(&i128::from(value))
        };
        if !fits {
            return Err(bad(&format!("is out of range for {ty}")));
        }
        value as u64
    };
    let bytes = word.to_le_bytes();
    for (i, d) in dst.iter_mut().enumerate() {
        *d = if big { bytes[width - 1 - i] } else { bytes[i] };
    }
    Ok(())
}

/// [`put_stored_at`] for the record that starts at `base`.
pub fn put_stored(f: &Field, buf: &mut [u8], base: usize, value: i64) -> Result<()> {
    put_stored_at(f, buf, base + f.offset, value)
}

/// Bytes of a fixed text field from a document string (the inverse of [`decode_text`]/[`ascii_doc`]): `{"hex": ...}`
/// gives the field's bytes as they are; text is encoded as the type says (ASCII with 0xDF for the degree sign, UTF-8,
/// UTF-16) and filled up to `size` with the pad character of the field (else zero). Text longer than the field is
/// refused, never cut.
pub fn text_field_bytes(f: &Field, v: &Value, size: usize) -> Result<Vec<u8>> {
    if let Some(h) = v.get("hex").and_then(Value::as_str) {
        let b = from_hex(h)
            .ok_or_else(|| Error::Document(format!("{}: {{\"hex\"}} is not hex", f.key)))?;
        if b.len() != size {
            return Err(Error::Document(format!(
                "{}: {{\"hex\"}} has {} bytes, the field {size}",
                f.key,
                b.len()
            )));
        }
        return Ok(b);
    }
    let text = v
        .as_str()
        .ok_or_else(|| Error::Document(format!("{}: expected text, got {v}", f.key)))?;
    let pad = pad_char(f)?;
    let too_long = |n: usize, unit: &str| {
        Error::Document(format!(
            "{}: {text:?} is longer than the field ({n} {unit})",
            f.key
        ))
    };
    let mut out: Vec<u8> = match f.ty.as_str() {
        "ascii" => {
            let mut b = Vec::with_capacity(size);
            for c in text.chars() {
                if c == '\u{b0}' {
                    b.push(0xDF);
                } else if (' '..='~').contains(&c) {
                    b.push(c as u8);
                } else {
                    return Err(Error::Document(format!(
                        "{}: {text:?} has a character that is not printable ASCII (use {{\"hex\"}})",
                        f.key
                    )));
                }
            }
            if b.len() > size {
                return Err(too_long(size, "bytes"));
            }
            b.resize(size, pad.map_or(0, |p| p as u8));
            b
        }
        "utf8" => {
            let mut b = text.as_bytes().to_vec();
            if b.len() > size {
                return Err(too_long(size, "bytes"));
            }
            b.resize(size, pad.map_or(0, |p| p as u8));
            b
        }
        ty @ ("utf16be" | "utf16le") => {
            let units_max = size / 2;
            let mut units: Vec<u16> = text.encode_utf16().collect();
            if units.len() > units_max {
                return Err(too_long(units_max, "characters"));
            }
            units.resize(units_max, pad.map_or(0, |p| p as u32 as u16));
            let mut b = Vec::with_capacity(size);
            for u in units {
                b.extend(if ty == "utf16be" {
                    u.to_be_bytes()
                } else {
                    u.to_le_bytes()
                });
            }
            b.resize(size, 0);
            b
        }
        other => {
            return Err(Error::Spec(format!(
                "{}: {other} is not a text type",
                f.key
            )))
        }
    };
    out.truncate(size);
    Ok(out)
}

/// The bytes of a `bitmap` value (a list of bit indexes, least significant bit first) of `size` bytes.
pub fn bitmap_bytes(f: &Field, v: &Value, size: usize) -> Result<Vec<u8>> {
    let list = v
        .as_array()
        .ok_or_else(|| Error::Document(format!("{}: expected a list of bit numbers", f.key)))?;
    let mut b = vec![0u8; size];
    for x in list {
        let n = x
            .as_u64()
            .ok_or_else(|| Error::Document(format!("{}: {x} is not a bit number", f.key)))?
            as usize;
        let byte = b.get_mut(n / 8).ok_or_else(|| {
            Error::Document(format!(
                "{}: bit {n} is outside the {} bits of the field",
                f.key,
                size * 8
            ))
        })?;
        *byte |= 1 << (n % 8);
    }
    Ok(b)
}

/// The bytes of a `bcd_le` value: `n / scale` in decimal digits, two per byte, least significant byte first.
fn bcd_bytes(f: &Field, v: &Value, size: usize) -> Result<Vec<u8>> {
    let raw = to_raw(f, v)?;
    let mut n =
        u64::try_from(raw).map_err(|_| Error::Document(format!("{}: {raw} is negative", f.key)))?;
    let mut b = vec![0u8; size];
    for x in b.iter_mut() {
        let lo = (n % 10) as u8;
        n /= 10;
        let hi = (n % 10) as u8;
        n /= 10;
        *x = (hi << 4) | lo;
    }
    if n != 0 {
        return Err(Error::Document(format!(
            "{}: {raw} has more digits than {size} bytes of BCD hold",
            f.key
        )));
    }
    Ok(b)
}

/// Write one element of field `f` (value `v`) at the absolute offset `off` of `buf`; `size` is the element's size.
fn encode_one(f: &Field, v: &Value, buf: &mut [u8], off: usize, size: usize) -> Result<()> {
    let put = |buf: &mut [u8], bytes: &[u8]| -> Result<()> {
        buf.get_mut(off..off + bytes.len())
            .ok_or_else(|| short(f, off))?
            .copy_from_slice(bytes);
        Ok(())
    };
    match f.ty.as_str() {
        "bitmap" => put(buf, &bitmap_bytes(f, v, size)?),
        "bytes" => {
            let b = v
                .as_str()
                .and_then(from_hex)
                .ok_or_else(|| Error::Document(format!("{}: expected hex text", f.key)))?;
            if b.len() != size {
                return Err(Error::Document(format!(
                    "{}: {} bytes, the field {size}",
                    f.key,
                    b.len()
                )));
            }
            put(buf, &b)
        }
        "ascii" | "utf8" | "utf16be" | "utf16le" => put(buf, &text_field_bytes(f, v, size)?),
        "bcd_le" => put(buf, &bcd_bytes(f, v, size)?),
        _ => put_stored_at(f, buf, off, to_raw(f, v)?),
    }
}

/// Encode the value `v` of field `f` into the record that starts at `base` of `buf`: the inverse of [`decode_field`]
/// (a counted field takes a list of exactly `count` elements). Enum names, `scale`, flags, masks, `bcd_le`, text with
/// its pad rule and the `{"hex"}` fallback, bitmaps and hex byte strings are all handled by the field's `type`.
pub fn encode_field(f: &Field, v: &Value, buf: &mut [u8], base: usize) -> Result<()> {
    let off = base + f.offset;
    match f.count {
        Some(n) if n >= 1 && f.ty != "bitmap" && f.ty != "bytes" => {
            let list = v.as_array().filter(|a| a.len() == n).ok_or_else(|| {
                Error::Document(format!("{}: expected a list of {n} values", f.key))
            })?;
            let each = f.size / n;
            for (i, x) in list.iter().enumerate() {
                encode_one(f, x, buf, off + i * each, each)?;
            }
            Ok(())
        }
        _ => encode_one(f, v, buf, off, f.size),
    }
}

/// Encode `fields` of a record found at `base` of `buf` from `doc` by `doc_key`: the inverse of [`decode_fields`].
/// Sub-record fields recurse (a counted one with a `doc_key` takes a list of objects; one without a `doc_key` reads
/// its fields' own keys from `doc`; a counted one without any key cannot be told apart in a document and is skipped),
/// fields that share a `doc_key` are parts of one joined string and are split again, and derived fields (not in
/// `fields`) are never written. The bits and bytes no field names are left alone: see [`apply_residual`].
pub fn encode_fields(
    fields: &[&Field],
    doc: &Value,
    buf: &mut [u8],
    base: usize,
    opts: EncodeOptions,
) -> Result<()> {
    let spec = spec()?;
    // parts of one string: (doc_key, doc_join) -> (part, field)
    let mut parts: BTreeMap<(&str, &str), BTreeMap<usize, &Field>> = BTreeMap::new();
    for f in fields {
        if f.ty == "record" {
            let Some(el) = f.element.as_deref() else {
                continue;
            };
            let size = spec
                .record(el)
                .ok_or_else(|| Error::Spec(format!("{}: unknown record {el}", f.key)))?
                .size;
            let sub = plans()?.fields(el);
            match (&f.doc_key, f.count) {
                (Some(k), Some(n)) => match get_path(doc, k) {
                    None => missing_key(f, k, opts)?,
                    Some(v) => {
                        let list = v.as_array().filter(|a| a.len() == n).ok_or_else(|| {
                            Error::Document(format!("{k}: expected a list of {n} entries"))
                        })?;
                        for (i, item) in list.iter().enumerate() {
                            encode_fields(sub, item, buf, base + f.offset + i * size, opts)?;
                        }
                    }
                },
                (Some(k), None) => match get_path(doc, k) {
                    None => missing_key(f, k, opts)?,
                    Some(v) => encode_fields(sub, v, buf, base + f.offset, opts)?,
                },
                (None, None) => encode_fields(sub, doc, buf, base + f.offset, opts)?,
                (None, Some(_)) => {}
            }
        } else if let Some(k) = &f.doc_key {
            if opts.decoded_only && f.kind != "decoded" {
                continue;
            }
            if let Some(part) = f.doc_part {
                let join = f.doc_join.as_deref().unwrap_or_default();
                parts.entry((k, join)).or_default().insert(part, f);
                continue;
            }
            match get_path(doc, k) {
                None => missing_key(f, k, opts)?,
                Some(v) => encode_field(f, v, buf, base)?,
            }
        }
    }
    for ((key, join), group) in parts {
        let Some(v) = get_path(doc, key) else {
            for f in group.values() {
                missing_key(f, key, opts)?;
            }
            continue;
        };
        let text = match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let pieces: Vec<&str> = if join.is_empty() {
            vec![text.as_str()]
        } else {
            text.split(join).collect()
        };
        if pieces.len() != group.len() {
            return Err(Error::Document(format!(
                "{key}: {text:?} has {} parts joined with {join:?}, the file stores {}",
                pieces.len(),
                group.len()
            )));
        }
        for (piece, f) in pieces.into_iter().zip(group.values()) {
            let val = if int_shape(&f.ty).is_some() && f.enum_key.is_none() {
                Value::from(piece.parse::<i64>().map_err(|_| {
                    Error::Document(format!("{key}: part {piece:?} is not a number"))
                })?)
            } else {
                Value::String(piece.to_owned())
            };
            encode_field(f, &val, buf, base)?;
        }
    }
    Ok(())
}

/// Encode record `record` from `doc` into the record that starts at `base` of `buf` ([`encode_fields`] over the fields of
/// the record).
pub fn encode_record(
    record: &str,
    doc: &Value,
    buf: &mut [u8],
    base: usize,
    opts: EncodeOptions,
) -> Result<()> {
    let p = plans()?;
    if spec()?.record(record).is_none() {
        return Err(Error::Spec(format!("unknown record {record}")));
    }
    encode_fields(p.fields(record), doc, buf, base, opts)
}

/// The image bytes of the `unknown_hex` entries of a document, written at `offset - shift` of `buf` (`zero` or
/// `unknown_hex` hex; the `sha256` of a zero piece is derived and ignored). Entries below `shift` or beyond `buf` are
/// refused.
pub(crate) fn apply_unknown_hex(buf: &mut [u8], list: Option<&Value>, shift: usize) -> Result<()> {
    let Some(list) = list else {
        return Ok(());
    };
    let list = list
        .as_array()
        .ok_or_else(|| Error::Document("unknown_hex must be a list".into()))?;
    for (i, e) in list.iter().enumerate() {
        let at = |what: &str| Error::Document(format!("unknown_hex[{i}]: {what}"));
        let off = e
            .get("offset")
            .and_then(Value::as_u64)
            .ok_or_else(|| at("no offset"))? as usize;
        let len = e
            .get("length")
            .and_then(Value::as_u64)
            .ok_or_else(|| at("no length"))? as usize;
        let start = off
            .checked_sub(shift)
            .ok_or_else(|| at("the range lies before the file part"))?;
        let dst = buf
            .get_mut(start..start.saturating_add(len))
            .ok_or_else(|| at("the range is outside the file"))?;
        if e.get("zero").and_then(Value::as_bool) == Some(true) {
            dst.fill(0);
        } else {
            let bytes = e
                .get("unknown_hex")
                .and_then(Value::as_str)
                .and_then(from_hex)
                .filter(|b| b.len() == len)
                .ok_or_else(|| at("needs zero or unknown_hex of exactly length bytes"))?;
            dst.copy_from_slice(&bytes);
        }
    }
    Ok(())
}

/// Put the bits of `unknown` (the `unknown_hex` of an entry; `None` = all zero) into the bits of `buf` that no decoded
/// field of `record` covers (see [`residual`]) and clear those bits first, so the result is what the decoder
/// would have read. Bits of `unknown` inside a decoded field are a document error.
pub fn apply_residual(record: &str, buf: &mut [u8], unknown: Option<&str>) -> Result<()> {
    let mask = plans()?
        .residual_mask(record)
        .ok_or_else(|| Error::Spec(format!("unknown record {record}")))?;
    let bits = match unknown {
        None => vec![0u8; mask.len()],
        Some(h) => from_hex(h)
            .filter(|b| b.len() == mask.len())
            .ok_or_else(|| {
                Error::Document(format!(
                    "unknown_hex of {record} must be {} bytes of hex",
                    mask.len()
                ))
            })?,
    };
    for (i, (b, (m, u))) in buf.iter_mut().zip(mask.iter().zip(&bits)).enumerate() {
        if u & !m != 0 {
            return Err(Error::Document(format!(
                "unknown_hex of {record}: byte {i} has bits that a named field owns"
            )));
        }
        *b = (*b & !m) | u;
    }
    Ok(())
}

/// Record bytes from a document entry (the inverse of [`decode_record`] for the fields of kind `decoded` that have a
/// `doc_key`; every key must be present); `res` ORs the bits no field names back (see [`residual`]).
pub fn encode_doc(record: &str, doc: &Value, res: Option<&[u8]>) -> Result<Vec<u8>> {
    let size = spec()?
        .record(record)
        .ok_or_else(|| Error::Spec(format!("unknown record {record}")))?
        .size;
    let mut buf = vec![0u8; size];
    encode_record(
        record,
        doc,
        &mut buf,
        0,
        EncodeOptions {
            missing: Missing::Error,
            decoded_only: true,
        },
    )?;
    if let Some(r) = res {
        for (b, x) in buf.iter_mut().zip(r) {
            *b |= x;
        }
    }
    Ok(buf)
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

    // ---- features merged from the RT field codec

    fn pf(key: &str) -> &'static Field {
        plans().unwrap().field(key).unwrap()
    }

    #[test]
    fn raw_values_of_every_shape() {
        let rx = pf("ftx1_rt.document_record.rx");
        let mut rec = vec![0u8; 295];
        raw_put(rx, &mut rec, 0, 145_500_000).unwrap();
        assert_eq!(&rec[1..5], &145_500_000u32.to_le_bytes());
        assert_eq!(raw_get(rx, &rec, 0).unwrap(), Raw::Int(145_500_000));
        // bit fields keep the other bits and refuse a value that is too wide
        let mode = pf("ftx1_rt.document_record.mode");
        rec[14] = 0xC0;
        raw_put(mode, &mut rec, 0, 5).unwrap();
        assert_eq!(rec[14], 0xC5);
        assert!(raw_put(mode, &mut rec, 0, 64).is_err());
        assert!(raw_put(mode, &mut rec, 0, -1).is_err());
        // a counted field is a list; a field past the end is an error
        let pairs = pf("ftx1_rt.common.frequency_pairs");
        let common: Vec<u8> = (0..82).collect();
        match raw_get(pairs, &common, 0).unwrap() {
            Raw::List(l) => assert_eq!(l.len(), 20),
            other => panic!("{other:?}"),
        }
        assert!(raw_get(rx, &rec[..3], 0).is_err());
        assert!(raw_put(rx, &mut rec, 0, 1 << 33).is_err());
        assert!(raw_put(rx, &mut rec, 0, -1).is_err());
        let banks = pf("ftx1_rt.document_record.banks");
        raw_put(banks, &mut rec, 0, 0x030201).unwrap();
        assert_eq!(raw_get(banks, &rec, 0).unwrap(), Raw::Int(0x030201));
        assert!(raw_put(banks, &mut rec, 0, 1 << 24).is_err());
        let hdr = pf("ftx1_rt.header.guid");
        assert!(matches!(raw_get(hdr, &[0u8; 94], 0).unwrap(), Raw::Bytes(b) if b.len() == 16));
        assert!(raw_put(hdr, &mut [0u8; 94], 0, 1).is_err());
    }

    #[test]
    fn signed_and_big_endian_integers_round_trip() {
        let s16 = spec()
            .unwrap()
            .fields
            .iter()
            .find(|x| x.ty == "s16be")
            .unwrap();
        let mut b = vec![0u8; s16.offset + 2];
        raw_put(s16, &mut b, 0, -2).unwrap();
        assert_eq!(&b[s16.offset..], &[0xFF, 0xFE]);
        assert_eq!(raw_get(s16, &b, 0).unwrap(), Raw::Int(-2));
        assert!(raw_put(s16, &mut b, 0, 40_000).is_err());
    }

    #[test]
    fn stored_ints_follow_mask_and_width() {
        let bits = field(json!({"type": "bits", "mask": "0x1C"}));
        assert_eq!(stored_int(&bits, &[0b0001_0100]).unwrap(), Some(5));
        assert_eq!(stored_int(&bits, &[]).unwrap(), None);
        let s16 = field(json!({"type": "s16le", "size": 2}));
        assert_eq!(stored_int(&s16, &[0xFE, 0xFF]).unwrap(), Some(-2));
        assert_eq!(stored_int(&s16, &[0xFE]).unwrap(), None);
        let masked = field(json!({"type": "u8", "mask": "0xF0"}));
        assert_eq!(stored_int(&masked, &[0xAB]).unwrap(), Some(0xA));
        assert_eq!(
            stored_int(&field(json!({"type": "ascii"})), &[1]).unwrap(),
            None
        );
        assert!(stored_int(&field(json!({"type": "u8", "mask": "zz"})), &[1]).is_err());
    }

    #[test]
    fn ascii_text_rules() {
        assert_eq!(ascii_doc(b"AB\0\0"), json!("AB"));
        assert_eq!(ascii_doc(&[0x31, 0xDF, 0, 0]), json!("1\u{b0}"));
        assert_eq!(ascii_doc(&[0, 0]), json!(""));
        assert_eq!(ascii_doc(&[0x41, 0x01, 0]), json!({"hex": "410100"}));
        assert_eq!(text_bytes("A\u{b0}", 4).unwrap(), vec![0x41, 0xDF, 0, 0]);
        assert!(text_bytes("ABC", 2).is_err());
        assert!(text_bytes("\u{20ac}", 4).is_err());
        assert_eq!(utf16le_text(&[0x41, 0, 0x42, 0, 0, 0, 0x43, 0]), "AB");
        // a decoded ascii field follows the same rule
        let a = field(json!({"type": "ascii", "size": 3}));
        assert_eq!(val(&a, &[0x41, 0x01, 0]), json!({"hex": "410100"}));
    }

    #[test]
    fn parts_of_one_string_are_joined_by_position() {
        let mut common = vec![0u8; 82];
        common[5] = 6;
        common[6] = 1;
        common[7..9].copy_from_slice(&70u16.to_le_bytes());
        let mut out = Map::new();
        decode_doc("ftx1_rt.common", &common, 0, &mut out).unwrap();
        let doc = Value::Object(out);
        assert_eq!(
            doc["vendor"]["rtsystems"]["common"]["new"]["version"],
            json!("6.1.70")
        );
        assert_eq!(
            doc["vendor"]["rtsystems"]["common"]["frequency_pairs"]
                .as_array()
                .unwrap()
                .len(),
            20
        );
        let mut hdr = vec![0u8; 94];
        hdr[0] = 94;
        hdr[1..12].copy_from_slice(b"Yaesu FTX-1");
        let mut out = Map::new();
        decode_doc("ftx1_rt.header", &hdr, 0, &mut out).unwrap();
        let h = &Value::Object(out)["vendor"]["rtsystems"]["header"];
        assert_eq!(h["radio_name"], json!("Yaesu FTX-1"));
        assert_eq!(h["guid_hex"], json!("00".repeat(16)));
    }

    #[test]
    fn a_channel_record_round_trips_through_its_document_values() {
        let mut rec = vec![0u8; 89];
        rec[0] = 0x86;
        rec[55..59].copy_from_slice(&433_500_000u32.to_be_bytes());
        let mut out = Map::new();
        decode_doc("ftx1.channel_record", &rec, 0, &mut out).unwrap();
        let doc = Value::Object(out);
        assert_eq!(doc["freq_hz"], json!(433_500_000));
        assert_eq!(doc["mode"], json!("FM"));
        let res = residual("ftx1.channel_record", &rec).unwrap();
        assert_eq!(
            encode_doc("ftx1.channel_record", &doc, Some(&res)).unwrap(),
            rec
        );
        // a missing key and a text longer than its field are errors
        assert!(encode_doc("ftx1.channel_record", &json!({}), None).is_err());
        let mut long = doc.clone();
        long["name"] = json!("0123456789ABC");
        assert!(encode_doc("ftx1.channel_record", &long, None).is_err());
        assert!(residual("no.such", &[]).is_err());
        assert!(encode_doc("no.such", &doc, None).is_err());
        // a record inside a larger buffer, and past its end
        let mut big = vec![0u8; 3];
        big.extend(&rec);
        let mut shifted = Map::new();
        decode_doc("ftx1.channel_record", &big, 3, &mut shifted).unwrap();
        assert_eq!(Value::Object(shifted), doc);
        assert!(decode_doc("ftx1.channel_record", &big, 90, &mut Map::new()).is_err());
    }

    #[test]
    fn document_values_become_raw_numbers() {
        let mode = pf("ftx1.channel_record.mode");
        assert_eq!(to_raw(mode, &json!("FM")).unwrap(), 6);
        assert!(to_raw(mode, &json!("nope")).is_err());
        let flag = pf("ftx1.channel_record.tag");
        assert_eq!(to_raw(flag, &json!(true)).unwrap(), 1);
        assert_eq!(to_raw(flag, &json!(0)).unwrap(), 0);
        assert_eq!(to_raw(flag, &json!(null)).unwrap(), 0);
        assert_eq!(to_raw(flag, &json!("x")).unwrap(), 1);
        let freq = pf("ftx1.channel_record.freq");
        assert!(to_raw(freq, &json!("x")).is_err());
        assert_eq!(to_raw(freq, &json!(7)).unwrap(), 7);
        assert!(lookup(&json!({"a": 1}), "a.b").is_err());
        let p = plans().unwrap();
        assert!(p.field("no.such").is_err());
        assert_eq!(p.enum_names("ftx1.home_band").unwrap().len(), 5);
        assert!(p.enum_names("no.such").is_err());
        assert_eq!(enum_out(mode, 6), json!("FM"));
        assert_eq!(enum_out(mode, 31), json!(31));
        assert_eq!(
            field_doc(mode, &[6], 0).unwrap(),
            json!("FM"),
            "the document value of a field at an offset"
        );
    }

    #[test]
    fn counted_fields_of_one_element_are_arrays() {
        let f = field(json!({"type": "u8", "size": 1, "count": 1}));
        assert_eq!(val(&f, &[7]), json!([7]));
    }

    #[test]
    fn python_json_text_for_the_digest() {
        let s = py_dumps(
            &json!({"b": [1, true, null, "x\"\n\u{e9}\u{1f600}"], "a": {"z": 0, "y": -1}}),
        );
        assert_eq!(
            s,
            "{\"a\": {\"y\": -1, \"z\": 0}, \"b\": [1, true, null, \"x\\\"\\n\\u00e9\\ud83d\\ude00\"]}"
        );
        assert_eq!(
            py_dumps(&json!("\u{8}\u{c}\r\t\\ \u{7f}")),
            r#""\b\f\r\t\\ \u007f""#
        );
        // the digest leaves out the derived keys and is 16 hex digits
        let mut m = Map::new();
        m.insert("a".into(), json!(1));
        let plain = radio_digest(&m);
        m.insert("tx_hz".into(), json!(5));
        m.insert("tx_derived_by".into(), json!("x"));
        assert_eq!(radio_digest(&m), plain);
        assert_eq!(plain.len(), 16);
        m.insert("b".into(), json!(2));
        assert_ne!(radio_digest(&m), plain);
    }

    // ---- the encoding half: every case is the inverse of a decoder case above

    fn enc(f: &Field, v: Value, size: usize) -> Vec<u8> {
        let mut buf = vec![0u8; size];
        encode_field(f, &v, &mut buf, 0).unwrap();
        buf
    }

    #[test]
    fn integers_encode_in_every_width_and_order() {
        let cases: &[(&str, usize, i64, &[u8])] = &[
            ("u8", 1, 254, &[0xFE]),
            ("s8", 1, -2, &[0xFE]),
            ("u16be", 2, 0x0102, &[0x01, 0x02]),
            ("s16be", 2, -2, &[0xFF, 0xFE]),
            ("u32be", 4, 256, &[0, 0, 1, 0]),
            ("u16le", 2, 0x0102, &[0x02, 0x01]),
            ("s16le", 2, -2, &[0xFE, 0xFF]),
            ("u24le", 3, 0x030201, &[1, 2, 3]),
            ("u32le", 4, 1, &[1, 0, 0, 0]),
            ("s32le", 4, -1, &[0xFF, 0xFF, 0xFF, 0xFF]),
        ];
        for (ty, size, v, bytes) in cases {
            let f = field(json!({"type": ty, "size": size}));
            assert_eq!(enc(&f, json!(v), *size), *bytes, "{ty}");
            // and back through the decoder
            assert_eq!(val(&f, bytes), json!(v), "{ty}");
        }
        let f = field(json!({"type": "u8"}));
        let mut b = [0u8];
        assert!(encode_field(&f, &json!(256), &mut b, 0).is_err());
        assert!(encode_field(&f, &json!(-1), &mut b, 0).is_err());
        assert!(encode_field(&f, &json!("x"), &mut b, 0).is_err());
        let s = field(json!({"type": "s8"}));
        assert!(encode_field(&s, &json!(128), &mut b, 0).is_err());
        let mut short = [];
        assert!(encode_field(&f, &json!(1), &mut short, 0).is_err());
    }

    #[test]
    fn scale_divides_and_refuses_what_it_cannot_store() {
        let f = field(json!({"type": "u16be", "size": 2, "scale": 10}));
        assert_eq!(enc(&f, json!(1500), 2), [0x00, 0x96]);
        let mut b = [0u8; 2];
        assert!(encode_field(&f, &json!(1505), &mut b, 0).is_err());
    }

    #[test]
    fn masked_fields_keep_the_other_bits_of_the_word() {
        // the decoder masks and shifts the integer types, too; the encoder is its inverse
        let f = field(json!({"type": "u8", "mask": "0x0F"}));
        let mut b = [0xA0u8];
        encode_field(&f, &json!(0x0B), &mut b, 0).unwrap();
        assert_eq!(b, [0xAB]);
        assert_eq!(val(&f, &b), json!(0x0B));
        assert!(encode_field(&f, &json!(16), &mut b, 0).is_err());
        assert!(encode_field(&f, &json!(-1), &mut b, 0).is_err());
        let w = field(json!({"type": "u16be", "size": 2, "mask": "0x0FF0"}));
        let mut b = [0xF0u8, 0x0F];
        encode_field(&w, &json!(0x12), &mut b, 0).unwrap();
        assert_eq!(b, [0xF1, 0x2F]);
        assert_eq!(val(&w, &b), json!(0x12));
        let flag = field(json!({"type": "flag", "mask": "0x80"}));
        assert_eq!(enc(&flag, json!(true), 1), [0x80]);
        assert_eq!(enc(&flag, json!(false), 1), [0x00]);
        let bits = field(json!({"type": "bits", "mask": "0x1C"}));
        assert_eq!(enc(&bits, json!(5), 1), [0b0001_0100]);
        let mut b = [0u8];
        assert!(encode_field(&bits, &json!(8), &mut b, 0).is_err());
        let nomask = field(json!({"type": "flag"}));
        assert!(matches!(
            encode_field(&nomask, &json!(true), &mut b, 0),
            Err(Error::Spec(_))
        ));
        // whole-unit raw access is not the masked pair
        let mut raw = [0u8];
        raw_put(&f, &mut raw, 0, 0xAB).unwrap();
        assert_eq!(raw_get(&f, &raw, 0).unwrap(), Raw::Int(0xAB));
        assert_eq!(stored_int(&f, &raw).unwrap(), Some(0x0B));
    }

    #[test]
    fn enums_encode_names_and_raw_numbers() {
        let f = field(json!({"type": "bits", "mask": "0x1F", "enum": "ftx1.mode"}));
        assert_eq!(enc(&f, json!("USB"), 1), [0x01]);
        assert_eq!(
            enc(&f, json!(31), 1),
            [0x1F],
            "a raw number outside the table"
        );
        let mut b = [0u8];
        assert!(encode_field(&f, &json!("NOPE"), &mut b, 0).is_err());
    }

    #[test]
    fn bcd_text_bitmaps_bytes_and_counted_values_encode() {
        let f = field(json!({"type": "bcd_le", "size": 4, "scale": 10}));
        assert_eq!(enc(&f, json!(145_750_000), 4), [0x00, 0x50, 0x57, 0x14]);
        let mut b = [0u8; 4];
        assert!(encode_field(&f, &json!(-10), &mut b, 0).is_err());
        assert!(encode_field(&f, &json!(10_000_000_000i64), &mut b, 0).is_err());

        let a = field(json!({"type": "ascii", "size": 6, "padding": "U+0000"}));
        assert_eq!(enc(&a, json!("AB"), 6), *b"AB\0\0\0\0");
        assert_eq!(enc(&a, json!("\u{b0}"), 6)[0], 0xDF);
        assert_eq!(
            enc(&a, json!({"hex": "ff0102030405"}), 6),
            [0xFF, 1, 2, 3, 4, 5]
        );
        let mut b6 = [0u8; 6];
        assert!(encode_field(&a, &json!("TOO LONG!"), &mut b6, 0).is_err());
        assert!(encode_field(&a, &json!("\u{e9}"), &mut b6, 0).is_err());
        assert!(encode_field(&a, &json!({"hex": "zz"}), &mut b6, 0).is_err());
        assert!(encode_field(&a, &json!({"hex": "ff"}), &mut b6, 0).is_err());
        assert!(encode_field(&a, &json!(5), &mut b6, 0).is_err());
        let dash = field(json!({"type": "ascii", "size": 4, "padding": "U+002D"}));
        assert_eq!(enc(&dash, json!("A"), 4), *b"A---");
        let u8t = field(json!({"type": "utf8", "size": 4}));
        assert_eq!(enc(&u8t, json!("\u{e9}"), 4), [0xC3, 0xA9, 0, 0]);
        assert!(encode_field(&u8t, &json!("\u{e9}\u{e9}\u{e9}"), &mut [0u8; 4], 0).is_err());

        let name = field(json!({"type": "utf16be", "size": 12, "chars": 6, "padding": "U+0020"}));
        let b = enc(&name, json!("AB\u{c4}"), 12);
        assert_eq!(&b[..6], [0, 0x41, 0, 0x42, 0, 0xC4]);
        assert_eq!(&b[6..], [0, 0x20, 0, 0x20, 0, 0x20]);
        assert_eq!(val(&name, &b), json!("AB\u{c4}"));
        assert!(encode_field(&name, &json!("SEVEN!!"), &mut [0u8; 12], 0).is_err());
        let le = field(json!({"type": "utf16le", "size": 4, "padding": "U+0000"}));
        assert_eq!(enc(&le, json!("A"), 4), [0x41, 0, 0, 0]);
        let nottext = field(json!({"type": "u8"}));
        assert!(text_field_bytes(&nottext, &json!("x"), 1).is_err());

        let bm = field(json!({"type": "bitmap", "size": 3, "bit_order": "lsb0"}));
        assert_eq!(enc(&bm, json!([0, 2, 23]), 3), [0b101, 0, 0b1000_0000]);
        let mut b3 = [0u8; 3];
        assert!(encode_field(&bm, &json!([24]), &mut b3, 0).is_err());
        assert!(encode_field(&bm, &json!(["x"]), &mut b3, 0).is_err());
        assert!(encode_field(&bm, &json!(5), &mut b3, 0).is_err());

        let by = field(json!({"type": "bytes", "size": 2}));
        assert_eq!(enc(&by, json!("beef"), 2), [0xBE, 0xEF]);
        assert!(encode_field(&by, &json!("be"), &mut [0u8; 2], 0).is_err());
        assert!(encode_field(&by, &json!(1), &mut [0u8; 2], 0).is_err());

        let counted = field(json!({"type": "u16be", "size": 4, "count": 2}));
        assert_eq!(enc(&counted, json!([1, 2]), 4), [0, 1, 0, 2]);
        assert!(encode_field(&counted, &json!([1]), &mut [0u8; 4], 0).is_err());
        assert!(encode_field(&counted, &json!(1), &mut [0u8; 4], 0).is_err());
    }

    #[test]
    fn a_field_at_an_offset_of_a_larger_buffer_is_written_there() {
        let f = field(json!({"type": "u8", "offset": 2}));
        let mut b = [0u8; 8];
        encode_field(&f, &json!(9), &mut b, 4).unwrap();
        assert_eq!(b, [0, 0, 0, 0, 0, 0, 9, 0]);
    }

    #[test]
    fn records_round_trip_through_the_decoder_and_the_encoder() {
        // a channel record with every kind of field: bits, enums, flags, text, sub-records, counted values
        let mut rec = vec![0u8; 89];
        for (i, b) in rec.iter_mut().enumerate() {
            *b = (i * 37 % 251) as u8;
        }
        // the name field holds UTF-16 text
        for (i, c) in "TEST ".encode_utf16().enumerate() {
            rec[59 + 2 * i..61 + 2 * i].copy_from_slice(&c.to_be_bytes());
        }
        for i in 5..12 {
            rec[59 + 2 * i..61 + 2 * i].copy_from_slice(&0x20u16.to_be_bytes());
        }
        rec[0] = 0x8C; // tag, ipo 0, mode FM (6)
        let mut doc = Map::new();
        decode_record("ftx1.channel_record", &rec, At::new(0, "t"), &mut doc).unwrap();
        let doc = Value::Object(doc);
        let mut out = vec![0u8; 89];
        encode_record(
            "ftx1.channel_record",
            &doc,
            &mut out,
            0,
            EncodeOptions::STRICT,
        )
        .unwrap();
        let res = residual("ftx1.channel_record", &rec).unwrap();
        apply_residual("ftx1.channel_record", &mut out, Some(hex(&res).as_str())).unwrap();
        assert_eq!(out, rec);
        // encode_doc is the same for the fields of kind decoded
        assert_eq!(
            encode_doc("ftx1.channel_record", &doc, Some(&res)).unwrap(),
            rec
        );
        // a missing key is an error in strict mode and keeps the bytes in keep mode
        let mut cut = doc.clone();
        cut.as_object_mut().unwrap().remove("freq_hz");
        let mut o = vec![0u8; 89];
        assert!(encode_record(
            "ftx1.channel_record",
            &cut,
            &mut o,
            0,
            EncodeOptions::STRICT
        )
        .is_err());
        let mut o = rec.clone();
        encode_record("ftx1.channel_record", &cut, &mut o, 0, EncodeOptions::KEEP).unwrap();
        assert_eq!(o[55..59], rec[55..59]);
        let mut cut = doc.clone();
        cut.as_object_mut().unwrap().remove("modes");
        assert!(encode_record(
            "ftx1.channel_record",
            &cut,
            &mut [0u8; 89],
            0,
            EncodeOptions::STRICT
        )
        .is_err());
        assert!(encode_record("no.such", &doc, &mut [0u8; 1], 0, EncodeOptions::STRICT).is_err());
        assert!(encode_doc("no.such", &doc, None).is_err());
    }

    #[test]
    fn unnamed_bits_come_back_only_into_bits_no_field_owns() {
        let rec_size = 89;
        let mut buf = vec![0u8; rec_size];
        // byte 1 bit 0x10 is unnamed, 0x80 (sdx) is a field
        let mut ok = vec![0u8; rec_size];
        ok[1] = 0x10;
        apply_residual("ftx1.channel_record", &mut buf, Some(&hex(&ok))).unwrap();
        assert_eq!(buf[1], 0x10);
        apply_residual("ftx1.channel_record", &mut buf, None).unwrap();
        assert_eq!(buf[1], 0, "absent unknown_hex clears the unnamed bits");
        let mut bad = vec![0u8; rec_size];
        bad[1] = 0x80;
        assert!(apply_residual("ftx1.channel_record", &mut buf, Some(&hex(&bad))).is_err());
        assert!(apply_residual("ftx1.channel_record", &mut buf, Some("00")).is_err());
        assert!(apply_residual("no.such", &mut buf, None).is_err());
    }

    #[test]
    fn parts_of_one_string_are_split_again() {
        let mk = |part: usize, off: usize, ty: &str, size: usize, key: &str| -> Field {
            field(json!({"key": key, "offset": off, "size": size, "type": ty,
                "doc_key": "v.version", "doc_part": part, "doc_join": "."}))
        };
        let (a, b, c) = (
            mk(0, 0, "u8", 1, "t.a"),
            mk(1, 1, "u8", 1, "t.b"),
            mk(2, 2, "u16le", 2, "t.c"),
        );
        let fields = [&a, &b, &c];
        let mut buf = [0u8; 4];
        let doc = json!({"v": {"version": "6.1.69"}});
        encode_fields(&fields, &doc, &mut buf, 0, EncodeOptions::STRICT).unwrap();
        assert_eq!(buf, [6, 1, 69, 0]);
        let mut out = Map::new();
        decode_fields(&fields, &buf, At::new(0, "t"), &mut out).unwrap();
        assert_eq!(Value::Object(out), doc);
        assert!(encode_fields(
            &fields,
            &json!({"v": {"version": "6.1"}}),
            &mut buf,
            0,
            EncodeOptions::STRICT
        )
        .is_err());
        assert!(encode_fields(
            &fields,
            &json!({"v": {"version": "6.x.1"}}),
            &mut buf,
            0,
            EncodeOptions::STRICT
        )
        .is_err());
        assert!(encode_fields(&fields, &json!({}), &mut buf, 0, EncodeOptions::STRICT).is_err());
        encode_fields(&fields, &json!({}), &mut buf, 0, EncodeOptions::KEEP).unwrap();
    }

    #[test]
    fn sub_records_counted_with_a_key_take_a_list_of_objects() {
        // the memory-channel record has no counted sub-record; use the FTX-1 RT file header if the spec has one
        let spec = spec().unwrap();
        let counted = spec.fields.iter().find(|f| {
            f.ty == "record" && f.count.is_some() && f.doc_key.is_some() && f.element.is_some()
        });
        let Some(f) = counted else {
            return;
        };
        let el = f.element.as_deref().unwrap();
        let size = spec.record(el).unwrap().size;
        let n = f.count.unwrap();
        let buf = vec![
            0x5Au8;
            spec.record(&f.record)
                .unwrap()
                .size
                .max(f.offset + n * size)
        ];
        let mut doc = Map::new();
        decode_fields(&[f], &buf, At::new(0, "t"), &mut doc).unwrap();
        let doc = Value::Object(doc);
        let mut out = vec![0u8; buf.len()];
        encode_fields(&[f], &doc, &mut out, 0, EncodeOptions::KEEP).unwrap();
        let r = f.offset..f.offset + n * size;
        let res = plans().unwrap();
        // the named bits of the records round-trip; the unnamed ones are not in the document
        let mask = res.residual_mask(el).unwrap();
        for i in 0..n {
            for (j, m) in mask.iter().enumerate() {
                let at = f.offset + i * size + j;
                assert_eq!(out[at] & !m, buf[at] & !m, "{}", f.key);
            }
        }
        assert!(r.end <= out.len());
        let wrong = json!({});
        assert!(encode_fields(&[f], &wrong, &mut out, 0, EncodeOptions::STRICT).is_err());
    }
}
