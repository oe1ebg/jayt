//! The walker as the format modules use it: free functions over the pack's spec, each a call of the kit's [`Codec`].

use rigpack_codec::format::walker::Codec;
use rigpack_codec::FieldTypes;
use serde_json::{Map, Value};

pub use rigpack_codec::format::walker::{
    apply_unknown_hex, doc_name, from_hex, get_path, hex, lookup, runs, segment, set_path,
    sha256_hex, unknown_entry, At, EncodeOptions, RawField,
};

use crate::error::Result;
use crate::spec::{pack_spec, Field};

/// The codec of the pack: its spec and no field types of its own (every field is of a built-in type).
pub fn codec() -> Codec<'static> {
    Codec::new(pack_spec(), FieldTypes::NONE)
}

/// The non-derived fields of records and the enum tables of the pack.
pub struct Plans;

/// The tables of the spec.
pub fn plans() -> Result<Plans> {
    Ok(Plans)
}

impl Plans {
    /// The non-derived fields of a record, in file order.
    pub fn fields(&self, record: &str) -> Vec<&'static Field> {
        pack_spec().record_fields(record)
    }
}

/// Decode the record `record` from `buf` into `out`.
pub fn decode_record(
    record: &str,
    buf: &[u8],
    at: At,
    out: &mut Map<String, Value>,
) -> Result<Vec<RawField>> {
    codec().decode_record(record, buf, at, out)
}

/// Encode record `record` from `doc` into `buf` at `base`.
pub fn encode_record(
    record: &str,
    doc: &Value,
    buf: &mut [u8],
    base: usize,
    opts: EncodeOptions,
) -> Result<()> {
    codec().encode_record(record, doc, buf, base, opts)
}

/// Decode `fields` of a record into `out` (parts of one `doc_key` are joined).
pub fn decode_fields(
    fields: Vec<&'static Field>,
    rec: &[u8],
    at: At,
    out: &mut Map<String, Value>,
) -> Result<Vec<RawField>> {
    codec().decode_fields(&fields, rec, at, out)
}

/// The bits of `buf` no decoded field of `record` covers, hex; `None` when they are all zero.
pub fn residual_hex(record: &str, buf: &[u8]) -> Result<Option<String>> {
    codec().residual_hex(record, buf)
}

/// Put the bits of `unknown` back into the bits of `buf` that no decoded field of `record` covers.
pub fn apply_residual(record: &str, buf: &mut [u8], unknown: Option<&str>) -> Result<()> {
    codec().apply_residual(record, buf, unknown)
}

/// `radio_digest` of a radio entry: the first 16 hex characters of the SHA-256 of the entry without its derived
/// `tx_hz`/`tx_derived_by`, as the JSON text of [`dumps`].
pub fn radio_digest(entry: &Map<String, Value>) -> String {
    let kept: Map<String, Value> = entry
        .iter()
        .filter(|(k, _)| k.as_str() != "tx_hz" && k.as_str() != "tx_derived_by")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let mut text = String::new();
    dumps(&Value::Object(kept), &mut text);
    sha256_hex(text.as_bytes())[..16].to_owned()
}

/// JSON text in the form of the digest: sorted keys, `", "` and `": "` separators, ASCII escapes.
fn dumps(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => dump_string(s, out),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                dumps(x, out);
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
                dump_string(k, out);
                out.push_str(": ");
                dumps(&m[k], out);
            }
            out.push('}');
        }
    }
}

fn dump_string(s: &str, out: &mut String) {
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

/// The regions of the format that its container leaves undecoded.
pub use rigpack_codec::format::walker::undecoded_regions;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_digest_text_has_sorted_keys_and_ascii_escapes() {
        let mut out = String::new();
        let v = json!({"b": [1, null, true, false], "a": "\"\\\n\r\t\u{8}\u{c}~\u{e4}\u{1f600}"});
        dumps(&v, &mut out);
        assert_eq!(
            out,
            r#"{"a": "\"\\\n\r\t\b\f~\u00e4\ud83d\ude00", "b": [1, null, true, false]}"#
        );
        let entry = v.as_object().unwrap();
        let mut with_derived = entry.clone();
        with_derived.insert("tx_hz".into(), 1.into());
        assert_eq!(radio_digest(entry), radio_digest(&with_derived));
        assert_eq!(radio_digest(entry).len(), 16);
    }
}
