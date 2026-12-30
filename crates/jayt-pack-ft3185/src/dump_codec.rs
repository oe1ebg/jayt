//! The codec of the pack for `dump --decoded`, `diff` and the other readers of `Pack::codec`.
//!
//! The kit decodes text strictly: a padding character other than zero is cut, and bytes that are not text stay
//! `{"hex": ...}`. The earlier core library decoded text another way, and the dump and the diff of the pack print what
//! it printed:
//!
//! - an `ascii` field keeps its padding characters; only trailing zero bytes are cut, so sixteen zero bytes give an
//!   empty text and `12` followed by dashes keeps the dashes;
//! - a UTF-16 field is decoded with replacement: an unpaired surrogate gives U+FFFD, and the characters after it stay.
//!
//! The pack's formats read and write their bytes with their own code and never through this codec, so the pack spec
//! stays as the selection made it. This module holds the second copy of the spec that only the kit's readers use
//! (`spec::dump_spec`): its `ascii` fields have no padding, and its UTF-16 fields have the types of this module.

use rigpack_codec::{Codec, FieldType, FieldTypes};
use rigpack_spec::{Error, Field, Result};
use serde_json::{json, Value};

/// Type name of a UTF-16 little endian text that is decoded with replacement.
pub(crate) const LOSSY_LE: &str = "utf16le_lossy";
/// Type name of a UTF-16 big endian text that is decoded with replacement.
pub(crate) const LOSSY_BE: &str = "utf16be_lossy";

struct Lossy {
    name: &'static str,
    big: bool,
}

static LE: Lossy = Lossy {
    name: LOSSY_LE,
    big: false,
};
static BE: Lossy = Lossy {
    name: LOSSY_BE,
    big: true,
};
static TYPES: [&dyn FieldType; 2] = [&LE, &BE];

/// The padding character of a field (`U+XXXX`), if it has one.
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

/// The text of UTF-16 bytes with replacement characters, without trailing padding characters.
pub(crate) fn lossy_text(f: &Field, bytes: &[u8], big: bool) -> Result<String> {
    if !bytes.len().is_multiple_of(2) {
        return Err(Error::Spec(format!("{}: odd byte count for UTF-16", f.key)));
    }
    let units: Vec<u16> = bytes
        .chunks(2)
        .map(|c| {
            if big {
                u16::from_be_bytes([c[0], c[1]])
            } else {
                u16::from_le_bytes([c[0], c[1]])
            }
        })
        .collect();
    let mut text = String::from_utf16_lossy(&units);
    if let Some(p) = pad_char(f)? {
        text.truncate(text.trim_end_matches(p).len());
    }
    Ok(text)
}

impl FieldType for Lossy {
    fn name(&self) -> &'static str {
        self.name
    }

    fn decode(&self, field: &Field, bytes: &[u8]) -> Result<Value> {
        lossy_text(field, bytes, self.big).map(Value::String)
    }

    fn encode(&self, field: &Field, value: &Value, out: &mut [u8]) -> Result<()> {
        let bad = |what: &str| Error::Spec(format!("{}: {what}", field.key));
        if let Some(h) = value.get("hex").and_then(Value::as_str) {
            let bytes: Option<Vec<u8>> = (0..h.len())
                .step_by(2)
                .map(|i| h.get(i..i + 2).and_then(|d| u8::from_str_radix(d, 16).ok()))
                .collect();
            let bytes = bytes.ok_or_else(|| bad("the hex text is not hex"))?;
            if bytes.len() != out.len() {
                return Err(bad("the hex text has the wrong length"));
            }
            out.copy_from_slice(&bytes);
            return Ok(());
        }
        let text = value.as_str().ok_or_else(|| bad("the value is not text"))?;
        let pad = pad_char(field)?.map_or(0u16, |c| c as u16);
        let units: Vec<u16> = text.encode_utf16().collect();
        if units.len() * 2 > out.len() {
            return Err(bad("the text does not fit"));
        }
        for (i, chunk) in out.chunks_mut(2).enumerate() {
            let u = units.get(i).copied().unwrap_or(pad);
            let b = if self.big {
                u.to_be_bytes()
            } else {
                u.to_le_bytes()
            };
            chunk.copy_from_slice(&b);
        }
        Ok(())
    }

    fn value_schema(&self, _field: &Field) -> Value {
        json!({"type": "string"})
    }
}

/// The codec of the pack: the spec for the readers of the kit and the two UTF-16 types.
pub(crate) fn codec() -> Codec<'static> {
    Codec::new(crate::spec::dump_spec(), FieldTypes::new(&TYPES))
}

/// Make the dump spec from the pack spec's fields: no padding on an `ascii` field, the lossy types for UTF-16.
pub(crate) fn reshape(fields: &mut [Field]) {
    for f in fields {
        match f.ty.as_str() {
            "ascii" => f.padding = None,
            "utf16le" => f.ty = LOSSY_LE.into(),
            "utf16be" => f.ty = LOSSY_BE.into(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(ty: &str, padding: Option<&str>) -> Field {
        serde_json::from_value(json!({
            "key": "demo.text", "record": "demo", "offset": 0, "size": 16, "type": ty,
            "kind": "decoded", "padding": padding,
            "evidence": "E", "source": ["capture"], "doc": "demo"
        }))
        .expect("a field")
    }

    #[test]
    fn an_unpaired_surrogate_gives_the_replacement_character_and_keeps_the_rest() {
        let f = field("utf16le", Some("U+0000"));
        // U+DC01 (an unpaired low surrogate), 'Z', then zero padding
        let mut b = vec![0u8; 8];
        b[..4].copy_from_slice(&[0x01, 0xDC, 0x5A, 0x00]);
        assert_eq!(lossy_text(&f, &b, false).unwrap(), "\u{FFFD}Z");
        let mut be = vec![0u8; 8];
        be[..4].copy_from_slice(&[0xDC, 0x01, 0x00, 0x5A]);
        assert_eq!(lossy_text(&f, &be, true).unwrap(), "\u{FFFD}Z");
    }

    #[test]
    fn an_ascii_field_loses_its_padding_in_the_dump_spec_only() {
        let mut fields = [field("ascii", Some("U+002D"))];
        reshape(&mut fields);
        assert!(fields[0].padding.is_none());
        assert_eq!(fields[0].ty, "ascii");
        let mut text = [field("utf16le", None), field("utf16be", None)];
        reshape(&mut text);
        assert_eq!(
            (text[0].ty.as_str(), text[1].ty.as_str()),
            (LOSSY_LE, LOSSY_BE)
        );
    }

    #[test]
    fn the_text_types_round_trip_through_encode() {
        let f = field(LOSSY_LE, Some("U+0000"));
        let mut out = [0xFFu8; 8];
        LE.encode(&f, &json!("ab"), &mut out).unwrap();
        assert_eq!(out, [0x61, 0, 0x62, 0, 0, 0, 0, 0]);
        assert_eq!(LE.decode(&f, &out).unwrap(), json!("ab"));
        assert!(LE.encode(&f, &json!("abcde"), &mut out).is_err());
    }

    #[test]
    fn the_dtmf_memories_decode_as_the_earlier_dump_printed_them() {
        let mut bytes = vec![0u8; 160];
        // memory 1: "12" and dashes to 16 characters
        bytes[16..18].copy_from_slice(b"12");
        bytes[18..32].fill(b'-');
        let mut m = serde_json::Map::new();
        codec()
            .decode_record(
                "ft3185.dtmf",
                &bytes,
                rigpack_codec::format::walker::At::new(0, "t"),
                &mut m,
            )
            .expect("the record decodes");
        let mems = m["settings"]["dt_mem"].as_array().expect("ten memories");
        assert_eq!(mems[0], json!(""), "sixteen zero bytes are an empty text");
        assert_eq!(mems[1], json!("12--------------"), "the dashes stay");
    }
}
