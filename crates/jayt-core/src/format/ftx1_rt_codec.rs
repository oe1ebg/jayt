//! Field codec of the RT document: record bytes <-> document values by the facts of `fields.json` and `enums.json`.
//! It differs from the generic [`super::walker`] decoder where the RT corpus needs it: fixed byte fields that are not
//! printable ASCII become `{"hex": ...}`, parts of one document string (`doc_part`, `doc_join`) are joined, counted
//! record fields without a `doc_key` are skipped, and a record can be re-encoded from its document values (to decide
//! whether a `record_hex` is needed).

#![allow(clippy::chunks_exact_to_as_chunks)]

use std::collections::{BTreeMap, HashMap};
use std::sync::OnceLock;

use serde_json::{Map, Value};

use super::walker::{self, hex, int_shape, mask_of};
use crate::error::{Error, Result};
use crate::spec::{spec, Field};

/// The stored value of a field.
#[derive(Debug, Clone, PartialEq)]
pub enum Raw {
    Int(i64),
    List(Vec<i64>),
    Bytes(Vec<u8>),
}

/// Lookup tables built once from the spec.
pub struct Index {
    /// Non-derived fields per record, ordered by offset and, at one offset, by larger mask first.
    fields: HashMap<&'static str, Vec<&'static Field>>,
    by_key: HashMap<&'static str, &'static Field>,
    enum_by_name: HashMap<&'static str, HashMap<&'static str, i64>>,
    enum_by_value: HashMap<&'static str, HashMap<i64, &'static str>>,
}

/// The index of the embedded spec.
pub fn index() -> Result<&'static Index> {
    static IX: OnceLock<std::result::Result<Index, String>> = OnceLock::new();
    IX.get_or_init(|| build_index().map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| Error::Spec(e.clone()))
}

fn mask_value(f: &Field) -> u64 {
    mask_of(f).ok().flatten().unwrap_or(0xFF)
}

fn build_index() -> Result<Index> {
    let s = spec()?;
    let mut fields: HashMap<&'static str, Vec<&'static Field>> = HashMap::new();
    let mut by_key = HashMap::new();
    for f in s.fields.iter().filter(|f| !f.derived) {
        fields.entry(f.record.as_str()).or_default().push(f);
        by_key.insert(f.key.as_str(), f);
    }
    for list in fields.values_mut() {
        list.sort_by_key(|f| (f.offset, std::cmp::Reverse(mask_value(f))));
    }
    let mut enum_by_name = HashMap::new();
    let mut enum_by_value = HashMap::new();
    for e in &s.enums {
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
    Ok(Index {
        fields,
        by_key,
        enum_by_name,
        enum_by_value,
    })
}

impl Index {
    /// The non-derived fields of a record.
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
}

fn short(f: &Field, off: usize) -> Error {
    Error::parse(
        off,
        f.record.clone(),
        format!("{}: the data ends before the field", f.key),
    )
}

/// The stored value of field `f` of the record that starts at `base` of `buf`.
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
            let mut v: u64 = 0;
            if big {
                b.iter().for_each(|&x| v = (v << 8) | u64::from(x));
            } else {
                b.iter().rev().for_each(|&x| v = (v << 8) | u64::from(x));
            }
            Ok(if signed && width < 8 && v & (1 << (width * 8 - 1)) != 0 {
                (v | (u64::MAX << (width * 8))) as i64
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

fn pad_char(f: &Field) -> Option<char> {
    f.padding
        .as_deref()
        .and_then(|p| p.strip_prefix("U+"))
        .and_then(|h| u32::from_str_radix(h, 16).ok())
        .and_then(char::from_u32)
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

/// A stored enum value as document value: the name, or the number when the table has no such value.
pub fn enum_out(ix: &Index, f: &Field, raw: i64) -> Value {
    f.enum_key
        .as_deref()
        .and_then(|e| ix.enum_name(e, raw))
        .map_or_else(|| Value::from(raw), |n| Value::String(n.to_owned()))
}

/// The document value of a stored value (flag, enum name, scale, text).
pub fn doc_value(ix: &Index, f: &Field, raw: Raw) -> Result<Value> {
    Ok(match (f.ty.as_str(), raw) {
        ("flag", Raw::Int(v)) => Value::Bool(v != 0),
        ("ascii", Raw::Bytes(b)) => match f.count.filter(|&c| c > 0) {
            Some(cnt) => Value::Array(b.chunks(f.size / cnt).map(ascii_doc).collect()),
            None => ascii_doc(&b),
        },
        ("utf16be", Raw::Bytes(b)) => {
            let units: Vec<u16> = b
                .chunks_exact(2)
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            let mut s = String::from_utf16_lossy(&units);
            if let Some(p) = pad_char(f) {
                s.truncate(s.trim_end_matches(p).len());
            }
            Value::String(s)
        }
        (_, Raw::Bytes(b)) => Value::String(hex(&b)),
        (_, Raw::Int(v)) => match enum_out(ix, f, v) {
            Value::Number(_) => Value::from(f.scale.map_or(v, |s| v.wrapping_mul(s))),
            named => named,
        },
        (_, Raw::List(l)) => Value::Array(l.into_iter().map(Value::from).collect()),
    })
}

/// How Python's `str()` writes a document value that is joined into a string.
fn plain_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Decode record `record` (found at `base` of `buf`) into `out` by the `doc_key`s of its decoded fields.
pub fn decode_doc(
    ix: &Index,
    record: &str,
    buf: &[u8],
    base: usize,
    out: &mut Map<String, Value>,
) -> Result<()> {
    let s = spec()?;
    let mut parts: BTreeMap<(String, String), BTreeMap<usize, Value>> = BTreeMap::new();
    for f in ix.fields(record) {
        if f.ty == "record" {
            let Some(el) = f.element.as_deref() else {
                continue;
            };
            let size = s
                .record(el)
                .ok_or_else(|| Error::Spec(format!("{}: unknown record {el}", f.key)))?
                .size;
            match (f.count.filter(|&c| c > 0), &f.doc_key) {
                (Some(cnt), Some(k)) => {
                    let mut items = Vec::with_capacity(cnt);
                    for i in 0..cnt {
                        let mut m = Map::new();
                        decode_doc(ix, el, buf, base + f.offset + i * size, &mut m)?;
                        items.push(Value::Object(m));
                    }
                    walker::set_path(out, k, Value::Array(items));
                }
                (None, _) => decode_doc(ix, el, buf, base + f.offset, out)?,
                _ => {}
            }
            continue;
        }
        let (true, Some(k)) = (f.kind == "decoded", &f.doc_key) else {
            continue;
        };
        let v = doc_value(ix, f, raw_get(f, buf, base)?)?;
        match (f.doc_part, &f.doc_join) {
            (Some(p), Some(j)) => {
                parts
                    .entry((k.clone(), j.clone()))
                    .or_default()
                    .insert(p, v);
            }
            _ => walker::set_path(out, k, v),
        }
    }
    for ((key, join), ps) in parts {
        let text = ps.values().map(plain_text).collect::<Vec<_>>().join(&join);
        walker::set_path(out, &key, Value::String(text));
    }
    Ok(())
}

/// The bits of `buf` that no decoded field of `record` covers.
pub fn residual(record: &str, buf: &[u8]) -> Result<Vec<u8>> {
    let mask = walker::plans()?
        .residual_mask(record)
        .ok_or_else(|| Error::Spec(format!("unknown record {record}")))?;
    Ok(mask.iter().zip(buf).map(|(m, b)| m & b).collect())
}

/// The value at the dotted `path` of a document.
pub fn lookup<'a>(doc: &'a Value, path: &str) -> Result<&'a Value> {
    walker::get_path(doc, path)
        .ok_or_else(|| Error::Document(format!("the document has no key {path}")))
}

/// The stored integer of a document value (enum name, flag, scale).
pub fn to_raw(ix: &Index, f: &Field, v: &Value) -> Result<i64> {
    if let (Some(e), Value::String(name)) = (f.enum_key.as_deref(), v) {
        return ix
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

/// Record bytes from a document entry (the inverse of [`decode_doc`]); `res` ORs the unnamed bits back.
pub fn encode_doc(ix: &Index, record: &str, doc: &Value, res: Option<&[u8]>) -> Result<Vec<u8>> {
    let size = spec()?
        .record(record)
        .ok_or_else(|| Error::Spec(format!("unknown record {record}")))?
        .size;
    let mut buf = vec![0u8; size];
    encode_into(ix, record, doc, 0, &mut buf)?;
    if let Some(r) = res {
        for (b, x) in buf.iter_mut().zip(r) {
            *b |= x;
        }
    }
    Ok(buf)
}

fn encode_into(ix: &Index, record: &str, doc: &Value, base: usize, buf: &mut [u8]) -> Result<()> {
    for f in ix.fields(record) {
        if f.ty == "record" && f.element.is_some() {
            if f.count.is_none_or(|c| c == 0) {
                encode_into(
                    ix,
                    f.element.as_deref().unwrap_or_default(),
                    doc,
                    base + f.offset,
                    buf,
                )?;
            }
        } else if f.kind == "decoded" {
            let Some(k) = &f.doc_key else { continue };
            let v = lookup(doc, k)?;
            if f.ty == "utf16be" {
                let text = v
                    .as_str()
                    .ok_or_else(|| Error::Document(format!("{}: expected text", f.key)))?;
                let chars = f.chars.unwrap_or(f.size / 2);
                if text.chars().count() > chars {
                    return Err(Error::Document(format!(
                        "{}: {text:?} is longer than {chars} characters",
                        f.key
                    )));
                }
                let pad = pad_char(f).unwrap_or('\0');
                let mut units: Vec<u16> = text.encode_utf16().collect();
                units.resize(chars, pad as u16);
                let o = base + f.offset;
                let dst = buf.get_mut(o..o + f.size).ok_or_else(|| short(f, o))?;
                for (d, u) in dst.chunks_exact_mut(2).zip(units) {
                    d.copy_from_slice(&u.to_be_bytes());
                }
                continue;
            }
            raw_put(f, buf, base, to_raw(ix, f, v)?)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn f(key: &str) -> &'static Field {
        index().unwrap().field(key).unwrap()
    }

    #[test]
    fn raw_values_of_every_shape() {
        let rx = f("ftx1_rt.document_record.rx");
        let mut rec = vec![0u8; 295];
        raw_put(rx, &mut rec, 0, 145_500_000).unwrap();
        assert_eq!(&rec[1..5], &145_500_000u32.to_le_bytes());
        assert_eq!(raw_get(rx, &rec, 0).unwrap(), Raw::Int(145_500_000));
        // bit fields keep the other bits and refuse a value that is too wide
        let mode = f("ftx1_rt.document_record.mode");
        rec[14] = 0xC0;
        raw_put(mode, &mut rec, 0, 5).unwrap();
        assert_eq!(rec[14], 0xC5);
        assert!(raw_put(mode, &mut rec, 0, 64).is_err());
        assert!(raw_put(mode, &mut rec, 0, -1).is_err());
        // a counted field is a list; a field past the end is an error
        let pairs = f("ftx1_rt.common.frequency_pairs");
        let common: Vec<u8> = (0..82).collect();
        match raw_get(pairs, &common, 0).unwrap() {
            Raw::List(l) => assert_eq!(l.len(), 20),
            other => panic!("{other:?}"),
        }
        assert!(raw_get(rx, &rec[..3], 0).is_err());
        assert!(raw_put(rx, &mut rec, 0, 1 << 33).is_err());
        assert!(raw_put(rx, &mut rec, 0, -1).is_err());
        let banks = f("ftx1_rt.document_record.banks");
        raw_put(banks, &mut rec, 0, 0x030201).unwrap();
        assert_eq!(raw_get(banks, &rec, 0).unwrap(), Raw::Int(0x030201));
        assert!(raw_put(banks, &mut rec, 0, 1 << 24).is_err());
        let hdr = f("ftx1_rt.header.guid");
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
    fn ascii_text_rules() {
        assert_eq!(ascii_doc(b"AB\0\0"), json!("AB"));
        assert_eq!(ascii_doc(&[0x31, 0xDF, 0, 0]), json!("1\u{b0}"));
        assert_eq!(ascii_doc(&[0, 0]), json!(""));
        assert_eq!(ascii_doc(&[0x41, 0x01, 0]), json!({"hex": "410100"}));
        assert_eq!(text_bytes("A\u{b0}", 4).unwrap(), vec![0x41, 0xDF, 0, 0]);
        assert!(text_bytes("ABC", 2).is_err());
        assert!(text_bytes("\u{20ac}", 4).is_err());
        assert_eq!(utf16le_text(&[0x41, 0, 0x42, 0, 0, 0, 0x43, 0]), "AB");
    }

    #[test]
    fn header_and_common_decode_with_joined_versions() {
        let ix = index().unwrap();
        let mut common = vec![0u8; 82];
        common[5] = 6;
        common[6] = 1;
        common[7..9].copy_from_slice(&70u16.to_le_bytes());
        let mut out = Map::new();
        decode_doc(ix, "ftx1_rt.common", &common, 0, &mut out).unwrap();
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
        decode_doc(ix, "ftx1_rt.header", &hdr, 0, &mut out).unwrap();
        let h = &Value::Object(out)["vendor"]["rtsystems"]["header"];
        assert_eq!(h["radio_name"], json!("Yaesu FTX-1"));
        assert_eq!(h["guid_hex"], json!("00".repeat(16)));
    }

    #[test]
    fn a_channel_record_round_trips_through_its_document_values() {
        let ix = index().unwrap();
        let mut rec = vec![0u8; 89];
        rec[0] = 0x86;
        rec[55..59].copy_from_slice(&433_500_000u32.to_be_bytes());
        let mut out = Map::new();
        decode_doc(ix, "ftx1.channel_record", &rec, 0, &mut out).unwrap();
        let doc = Value::Object(out);
        assert_eq!(doc["freq_hz"], json!(433_500_000));
        assert_eq!(doc["mode"], json!("FM"));
        let res = residual("ftx1.channel_record", &rec).unwrap();
        assert_eq!(
            encode_doc(ix, "ftx1.channel_record", &doc, Some(&res)).unwrap(),
            rec
        );
        // a missing key and a text longer than its field are errors
        assert!(encode_doc(ix, "ftx1.channel_record", &json!({}), None).is_err());
        let mut long = doc.clone();
        long["name"] = json!("0123456789ABC");
        assert!(encode_doc(ix, "ftx1.channel_record", &long, None).is_err());
        assert!(residual("no.such", &[]).is_err());
        assert!(encode_doc(ix, "no.such", &doc, None).is_err());
    }

    #[test]
    fn document_values_become_raw_numbers() {
        let ix = index().unwrap();
        let mode = f("ftx1.channel_record.mode");
        assert_eq!(to_raw(ix, mode, &json!("FM")).unwrap(), 6);
        assert!(to_raw(ix, mode, &json!("nope")).is_err());
        let flag = f("ftx1.channel_record.tag");
        assert_eq!(to_raw(ix, flag, &json!(true)).unwrap(), 1);
        assert_eq!(to_raw(ix, flag, &json!(0)).unwrap(), 0);
        assert_eq!(to_raw(ix, flag, &json!(null)).unwrap(), 0);
        assert_eq!(to_raw(ix, flag, &json!("x")).unwrap(), 1);
        let freq = f("ftx1.channel_record.freq");
        assert!(to_raw(ix, freq, &json!("x")).is_err());
        assert_eq!(to_raw(ix, freq, &json!(7)).unwrap(), 7);
        assert!(lookup(&json!({"a": 1}), "a.b").is_err());
        assert!(ix.field("no.such").is_err());
        assert_eq!(ix.enum_names("ftx1.home_band").unwrap().len(), 5);
        assert!(ix.enum_names("no.such").is_err());
    }
}
