//! The `radio_digest` of a vendor override entry: a hash of the entry as Python writes JSON with sorted keys.

use serde_json::{Map, Value};

use super::walker::sha256_hex;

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
