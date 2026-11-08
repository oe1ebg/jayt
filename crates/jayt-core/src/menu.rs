//! Menu codec (R9): menu items of `menu_ftx1.json` between image bytes and document values. Every item, cell offset,
//! encoding, transform and value spec comes from the dictionary; the rules that live here are named where used.
//!
//! This module holds the read direction for the FTX-1 settings section (`settings.*` of the radio document). The
//! write direction (document value to image bytes) is added with the import path.

use std::sync::OnceLock;

use serde_json::Value;

use crate::error::{Error, Result};
use crate::spec::spec;

/// How a stored item is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoding {
    /// Printable ASCII text, zero padded.
    Text,
    /// Signed byte.
    S8,
    /// Unsigned big-endian integer over the concatenated cells (`u8`, `u16be`, composite).
    BigEndian,
}

/// One item of the dictionary that has a document key and an image location.
#[derive(Debug, Clone)]
pub struct MenuItem {
    /// `P1-P2-P3` or the `CMD.name` key of a function item.
    pub key: String,
    /// Document key (`settings....`).
    pub doc_key: String,
    /// An item of `function_items` (the FUNCTION block, document keys below `settings.function.`).
    pub function: bool,
    encoding: Encoding,
    mul: i64,
    add: i64,
    value: Value,
    /// `(image offset, size)` of the cells, in value order.
    pub cells: Vec<(usize, usize)>,
}

/// What a stored item reads as.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemValue {
    /// The document value when the stored bytes are a valid value of the item (rule `shown`: inside the item's range,
    /// a code of its enum, printable text); `None` when the item cannot show them.
    pub shown: Option<Value>,
    /// What the file keeps when it is not shown: the stored number (big-endian over the cells), the text, or
    /// `{"hex": ...}` for text that is not printable.
    pub raw: Value,
}

fn items_of(menu: &Value, array: &str, function: bool, out: &mut Vec<MenuItem>) -> Result<()> {
    let Some(list) = menu.get(array).and_then(Value::as_array) else {
        return Err(Error::Spec(format!("menu_ftx1.json: {array} missing")));
    };
    for it in list {
        let (Some(doc_key), Some("value")) = (
            it.get("doc_key").and_then(Value::as_str),
            it.get("kind").and_then(Value::as_str),
        ) else {
            continue;
        };
        let key = it.get("key").and_then(Value::as_str).unwrap_or_default();
        let bad = |what: &str| Error::Spec(format!("menu item {key}: {what}"));
        let image = it
            .pointer("/storage/image")
            .ok_or_else(|| bad("no image storage"))?;
        let encoding = match image.get("encoding").and_then(Value::as_str) {
            Some("text") => Encoding::Text,
            Some("s8") => Encoding::S8,
            Some(_) => Encoding::BigEndian,
            None => return Err(bad("no encoding")),
        };
        let tr = image.get("transform");
        let num = |name: &str, default: i64| {
            tr.and_then(|t| t.get(name))
                .map_or(Some(default), Value::as_i64)
                .ok_or_else(|| bad("transform is not an integer"))
        };
        if tr.is_some_and(|t| t.get("remap").is_some()) {
            return Err(bad("transform remap is not supported"));
        }
        let mut cells = Vec::new();
        for c in image
            .get("cells")
            .and_then(Value::as_array)
            .ok_or_else(|| bad("no cells"))?
        {
            let (Some(o), Some(s)) = (
                c.get("offset").and_then(Value::as_u64),
                c.get("size").and_then(Value::as_u64),
            ) else {
                return Err(bad("cell without offset or size"));
            };
            cells.push((o as usize, s as usize));
        }
        out.push(MenuItem {
            key: key.to_owned(),
            doc_key: doc_key.to_owned(),
            function,
            encoding,
            mul: num("mul", 1)?,
            add: num("add", 0)?,
            value: it.get("value").cloned().unwrap_or(Value::Null),
            cells,
        });
    }
    Ok(())
}

/// The FTX-1 items that carry a document key, in dictionary order: `items`, then `function_items`.
pub fn ftx1_items() -> Result<&'static [MenuItem]> {
    static ITEMS: OnceLock<std::result::Result<Vec<MenuItem>, String>> = OnceLock::new();
    ITEMS
        .get_or_init(|| {
            let menu = &spec().map_err(|e| e.to_string())?.menu_ftx1;
            let mut v = Vec::new();
            items_of(menu, "items", false, &mut v).map_err(|e| e.to_string())?;
            items_of(menu, "function_items", true, &mut v).map_err(|e| e.to_string())?;
            Ok(v)
        })
        .as_ref()
        .map(Vec::as_slice)
        .map_err(|e| Error::Spec(e.clone()))
}

impl MenuItem {
    /// The stored bytes of the item from a radio image (zero for cells beyond the image).
    pub fn gather(&self, image: &[u8]) -> Vec<u8> {
        let mut raw = Vec::new();
        for &(o, n) in &self.cells {
            for i in o..o + n {
                raw.push(image.get(i).copied().unwrap_or(0));
            }
        }
        raw
    }

    /// Read the item from its stored bytes `raw` (see [`MenuItem::gather`]).
    pub fn decode(&self, raw: &[u8]) -> ItemValue {
        let legacy = raw.iter().fold(0u64, |a, &b| (a << 8) | u64::from(b));
        if self.encoding == Encoding::Text {
            let end = raw.iter().rposition(|&b| b != 0).map_or(0, |p| p + 1);
            let text = &raw[..end];
            return if text.iter().all(|b| (32..127).contains(b)) {
                let s = String::from_utf8_lossy(text).into_owned();
                ItemValue {
                    shown: Some(Value::String(s.clone())),
                    raw: Value::String(s),
                }
            } else {
                ItemValue {
                    shown: None,
                    raw: serde_json::json!({"hex": crate::format::walker::hex(raw)}),
                }
            };
        }
        let stored = match (self.encoding, raw.first()) {
            (Encoding::S8, Some(&b)) => i64::from(b as i8),
            _ => legacy as i64,
        };
        let x = stored.wrapping_mul(self.mul).wrapping_add(self.add);
        let shown = match self.value.get("type").and_then(Value::as_str) {
            Some("int") => {
                let lo = self.value.get("min").and_then(Value::as_i64);
                let hi = self.value.get("max").and_then(Value::as_i64);
                (lo.is_some_and(|l| l <= x) && hi.is_some_and(|h| x <= h)).then(|| Value::from(x))
            }
            Some("enum") => self
                .value
                .get("values")
                .and_then(Value::as_array)
                .and_then(|vs| {
                    vs.iter()
                        .find(|e| e.get("code").and_then(Value::as_i64) == Some(x))
                })
                .and_then(|e| e.get("value").cloned()),
            Some("code") => Some(Value::from(x)),
            _ => None,
        };
        ItemValue {
            shown,
            raw: Value::from(legacy),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn item(encoding: Encoding, mul: i64, add: i64, value: Value) -> MenuItem {
        MenuItem {
            key: "t".into(),
            doc_key: "settings.t".into(),
            function: false,
            encoding,
            mul,
            add,
            value,
            cells: vec![(2, 1), (5, 1)],
        }
    }

    #[test]
    fn the_dictionary_items_load_and_use_only_supported_transforms() {
        let items = ftx1_items().unwrap();
        assert!(items.len() > 400);
        assert!(items.iter().any(|i| i.function));
        assert!(items.iter().all(|i| i.doc_key.starts_with("settings.")));
        assert!(items.iter().all(|i| !i.cells.is_empty()));
    }

    #[test]
    fn int_values_are_shown_inside_their_range_only() {
        let it = item(
            Encoding::S8,
            1,
            0,
            json!({"type": "int", "min": -20, "max": 10}),
        );
        assert_eq!(it.decode(&[0xEC]).shown, Some(json!(-20)));
        assert_eq!(it.decode(&[0x0B]).shown, None);
        assert_eq!(it.decode(&[0x0B]).raw, json!(11));
        assert_eq!(it.decode(&[0xFA]).raw, json!(250));
        let scaled = item(
            Encoding::BigEndian,
            20,
            20,
            json!({"type": "int", "min": 20, "max": 400}),
        );
        assert_eq!(scaled.decode(&[2]).shown, Some(json!(60)));
        assert_eq!(scaled.decode(&[0xFF]).shown, None);
        let two = item(
            Encoding::BigEndian,
            1,
            0,
            json!({"type": "int", "min": 0, "max": 65535}),
        );
        assert_eq!(two.decode(&[1, 2]).shown, Some(json!(258)));
        let no_range = item(Encoding::BigEndian, 1, 0, json!({"type": "int"}));
        assert_eq!(no_range.decode(&[1]).shown, None);
    }

    #[test]
    fn enums_codes_and_unspecified_values() {
        let en = item(
            Encoding::BigEndian,
            1,
            0,
            json!({"type": "enum", "values": [{"code": 0, "value": "OFF"}, {"code": 1, "value": "ON"}]}),
        );
        assert_eq!(en.decode(&[1]).shown, Some(json!("ON")));
        assert_eq!(en.decode(&[2]).shown, None);
        let noval = item(Encoding::BigEndian, 1, 0, json!({"type": "enum"}));
        assert_eq!(noval.decode(&[1]).shown, None);
        let code = item(Encoding::BigEndian, 1, 0, json!({"type": "code"}));
        assert_eq!(code.decode(&[7]).shown, Some(json!(7)));
        let other = item(Encoding::BigEndian, 1, 0, json!({"type": "unspecified"}));
        assert_eq!(other.decode(&[7]).shown, None);
        assert_eq!(other.decode(&[]).raw, json!(0));
        let s8_empty = item(Encoding::S8, 1, 0, json!({"type": "code"}));
        assert_eq!(s8_empty.decode(&[]).shown, Some(json!(0)));
    }

    #[test]
    fn text_is_shown_when_printable() {
        let t = item(Encoding::Text, 1, 0, json!({"type": "text"}));
        assert_eq!(t.decode(b"AB\0\0").shown, Some(json!("AB")));
        assert_eq!(t.decode(b"\0\0").shown, Some(json!("")));
        let bad = t.decode(&[b'A', 0x80, 0]);
        assert_eq!(bad.shown, None);
        assert_eq!(bad.raw, json!({"hex": "418000"}));
    }

    #[test]
    fn gather_reads_the_cells_and_zero_beyond_the_image() {
        let it = item(Encoding::BigEndian, 1, 0, json!({"type": "code"}));
        assert_eq!(it.gather(&[0, 0, 9, 0, 0, 8]), vec![9, 8]);
        assert_eq!(it.gather(&[0, 0, 9]), vec![9, 0]);
    }

    #[test]
    fn a_broken_dictionary_entry_is_a_spec_error() {
        let mut out = Vec::new();
        assert!(items_of(&json!({}), "items", false, &mut out).is_err());
        let base = |image: Value| json!({"items": [{"key": "k", "kind": "value", "doc_key": "settings.k", "storage": {"image": image}}]});
        let cell = json!([{"offset": 1, "size": 1}]);
        for image in [
            json!({"cells": cell}),
            json!({"encoding": "u8"}),
            json!({"encoding": "u8", "cells": [{"offset": 1}]}),
            json!({"encoding": "u8", "cells": cell, "transform": {"mul": "x"}}),
            json!({"encoding": "u8", "cells": cell, "transform": {"remap": {}}}),
        ] {
            assert!(items_of(&base(image), "items", false, &mut out).is_err());
        }
        let no_storage = json!({"items": [{"key": "k", "kind": "value", "doc_key": "settings.k"}]});
        assert!(items_of(&no_storage, "items", false, &mut out).is_err());
        // items that are not values, or have no document key, are skipped
        let skipped = json!({"items": [{"key": "a", "kind": "action", "doc_key": "x"}, {"key": "b", "kind": "value"}]});
        out.clear();
        items_of(&skipped, "items", false, &mut out).unwrap();
        assert!(out.is_empty());
    }
}
