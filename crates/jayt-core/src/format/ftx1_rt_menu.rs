//! The menu values of the settings copy of an RT document, read by the storage rules of `menu_ftx1.json`: each item
//! with a `doc_key` and an `rt_copy` names its cells in the copy (`storage.rt_copy`) and in the radio image
//! (`storage.image`), the cell encoding and the transform (`remap`, `mul`, `add`) from the stored number to the value
//! of the item's `value` description.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde_json::{Map, Value};

use super::walker::hex;
use crate::error::{Error, Result};
use crate::spec::spec;

/// One menu item that the settings copy carries.
#[derive(Debug)]
pub struct Item {
    pub key: &'static str,
    pub doc_key: &'static str,
    /// An item of `function_items` (the FUNCTION block) rather than of `items`.
    pub function: bool,
    value: &'static Value,
    encoding: &'static str,
    remap: Option<&'static Map<String, Value>>,
    mul: Option<i64>,
    add: i64,
    /// Cells of the copy: (offset in the RadioSpecific structure, size).
    pub rs: Vec<(usize, usize)>,
    /// Cells of the radio image: (offset, size, field key).
    pub img: Vec<(usize, usize, &'static str)>,
}

/// What a stored cell value means.
#[derive(Debug, Clone, PartialEq)]
pub struct Decoded {
    /// The value is expressible: in range, a known code, printable text.
    pub shown: bool,
    /// The document value (null when not shown).
    pub value: Value,
    /// The stored number (or text, or `{"hex": ...}` for text that is not printable) kept for the lossless record.
    pub legacy: Value,
}

/// The items of the settings copy.
#[derive(Debug)]
pub struct Menu {
    pub items: Vec<Item>,
    by_doc_key: HashMap<&'static str, usize>,
}

/// The menu of the embedded spec (built once).
pub fn menu() -> Result<&'static Menu> {
    static M: OnceLock<std::result::Result<Menu, String>> = OnceLock::new();
    M.get_or_init(|| build().map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| Error::Spec(e.clone()))
}

fn cells(v: &Value, what: &str) -> Result<Vec<(usize, usize, &'static str)>> {
    let list = v["cells"]
        .as_array()
        .ok_or_else(|| Error::Spec(format!("menu_ftx1.json: {what} has no cells")))?;
    list.iter()
        .map(|c| {
            let off = c["offset"].as_u64();
            let size = c["size"].as_u64();
            match (off, size) {
                (Some(o), Some(s)) => Ok((o as usize, s as usize, "")),
                _ => Err(Error::Spec(format!(
                    "menu_ftx1.json: {what} has a bad cell"
                ))),
            }
        })
        .collect()
}

fn build() -> Result<Menu> {
    let s = spec()?;
    let mut items = Vec::new();
    for (arr, function) in [("items", false), ("function_items", true)] {
        for it in s.menu_ftx1[arr].as_array().into_iter().flatten() {
            let st = &it["storage"];
            let (Some(key), Some(doc_key)) = (it["key"].as_str(), it["doc_key"].as_str()) else {
                continue;
            };
            if it["kind"] != "value" || !st["rt_copy"].is_object() {
                continue;
            }
            let tr = &st["image"]["transform"];
            let rs = cells(&st["rt_copy"], key)?
                .into_iter()
                .map(|(o, s, _)| (o, s))
                .collect();
            let img = st["image"]["cells"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| {
                    (
                        c["offset"].as_u64().unwrap_or(0) as usize,
                        c["size"].as_u64().unwrap_or(0) as usize,
                        c["field"].as_str().unwrap_or(""),
                    )
                })
                .collect();
            items.push(Item {
                key,
                doc_key,
                function,
                value: &it["value"],
                encoding: st["image"]["encoding"].as_str().unwrap_or(""),
                remap: tr["remap"].as_object(),
                mul: tr["mul"].as_i64(),
                add: tr["add"].as_i64().unwrap_or(0),
                rs,
                img,
            });
        }
    }
    let by_doc_key = items
        .iter()
        .enumerate()
        .map(|(i, m)| (m.doc_key, i))
        .collect();
    Ok(Menu { items, by_doc_key })
}

impl Menu {
    /// The item with document key `doc_key`.
    pub fn by_doc_key(&self, doc_key: &str) -> Option<&Item> {
        self.by_doc_key.get(doc_key).map(|&i| &self.items[i])
    }
}

/// The bytes of the cells, concatenated, from `read(offset, size)`.
pub fn gather(
    cells: impl IntoIterator<Item = (usize, usize)>,
    read: impl Fn(usize, usize) -> Result<Vec<u8>>,
) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for (o, n) in cells {
        out.extend(read(o, n)?);
    }
    Ok(out)
}

impl Item {
    /// The stored number times the unit of the item in kHz (`mul` of the transform, else `unit_scale` of the value).
    pub fn kilohertz(&self, raw: &[u8]) -> i64 {
        let n = raw.iter().fold(0i64, |a, &b| (a << 8) | i64::from(b));
        n * self
            .mul
            .unwrap_or_else(|| self.value["unit_scale"].as_i64().unwrap_or(1))
    }

    /// Read the stored bytes of a cell set by the item's rules.
    pub fn decode(&self, raw: &[u8]) -> Decoded {
        if self.encoding == "text" {
            let end = raw.iter().rposition(|&c| c != 0).map_or(0, |p| p + 1);
            let t = &raw[..end];
            return if t.iter().all(|c| (32..127).contains(c)) {
                let s = Value::String(t.iter().map(|&c| c as char).collect());
                Decoded {
                    shown: true,
                    value: s.clone(),
                    legacy: s,
                }
            } else {
                Decoded {
                    shown: false,
                    value: Value::Null,
                    legacy: serde_json::json!({ "hex": hex(raw) }),
                }
            };
        }
        let unsigned = raw.iter().fold(0i64, |a, &b| (a << 8) | i64::from(b));
        let mut x = match (self.encoding, raw.first()) {
            ("s8", Some(&b)) => i64::from(b as i8),
            _ => unsigned,
        };
        if let Some(m) = self.remap {
            if let Some(y) = m.get(&x.to_string()).and_then(Value::as_i64) {
                x = y;
            }
        }
        x = x * self.mul.unwrap_or(1) + self.add;
        let legacy = Value::from(unsigned);
        let v = self.value;
        match v["type"].as_str() {
            Some("int") => Decoded {
                shown: v["min"].as_i64().is_some_and(|m| m <= x)
                    && v["max"].as_i64().is_some_and(|m| x <= m),
                value: Value::from(x),
                legacy,
            },
            Some("enum") => {
                let name = v["values"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|e| e["code"].as_i64() == Some(x))
                    .map(|e| e["value"].clone());
                Decoded {
                    shown: name.is_some(),
                    value: name.unwrap_or(Value::Null),
                    legacy,
                }
            }
            Some("code") => Decoded {
                shown: true,
                value: Value::from(x),
                legacy,
            },
            _ => Decoded {
                shown: false,
                value: Value::Null,
                legacy,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn item(doc_key: &str) -> &'static Item {
        menu().unwrap().by_doc_key(doc_key).unwrap()
    }

    #[test]
    fn items_come_from_the_menu_dictionary() {
        let m = menu().unwrap();
        assert!(m.items.len() > 400);
        assert!(m.items.iter().any(|i| i.function));
        assert!(m.by_doc_key("settings.nope").is_none());
        let i = item("settings.radio_setting.mode_ssb.af_treble_gain");
        assert_eq!(i.key, "01-01-01");
        assert_eq!(i.rs, vec![(62240, 1)]);
        assert_eq!(i.img[0].0, 13634);
        assert!(i.img[0].2.starts_with("ftx1."));
    }

    #[test]
    fn integers_apply_transform_and_range() {
        // s8 value in range
        let i = item("settings.radio_setting.mode_ssb.af_treble_gain");
        let d = i.decode(&[0xF6]);
        assert_eq!((d.shown, d.value, d.legacy), (true, json!(-10), json!(246)));
        let d = i.decode(&[100]);
        assert!(!d.shown, "above max");
        assert_eq!(d.value, json!(100));
        // mul + add transform: stored 5 -> 5 * 20 + 20
        let agc = item("settings.radio_setting.mode_ssb.agc_fast_delay");
        let d = agc.decode(&[5]);
        assert_eq!((d.shown, d.value), (true, json!(120)));
    }

    #[test]
    fn enums_codes_and_text() {
        let i = item("settings.radio_setting.mode_ssb.lcut_slope");
        let d = i.decode(&[1]);
        assert!(d.shown && d.value.is_string());
        let d = i.decode(&[200]);
        assert!(!d.shown && d.value.is_null());
        let text = item("settings.display_setting.display.my_call");
        let n = text.rs.iter().map(|c| c.1).sum::<usize>();
        let mut raw = vec![0u8; n];
        raw[..3].copy_from_slice(b"ABC");
        let d = text.decode(&raw);
        assert_eq!(
            (d.shown, d.value, d.legacy),
            (true, json!("ABC"), json!("ABC"))
        );
        raw[1] = 1;
        let d = text.decode(&raw);
        assert!(!d.shown);
        assert_eq!(d.legacy["hex"].as_str().unwrap().len(), n * 2);
    }

    #[test]
    fn repeater_shifts_use_their_unit() {
        let i = item("settings.radio_setting.mode_fm.rpt_shift_144mhz");
        assert_eq!(i.kilohertz(&[0, 12]), 12 * 50);
    }

    #[test]
    fn cells_are_gathered_in_order() {
        let data: Vec<u8> = (0..20).collect();
        let g = gather([(2, 2), (10, 1)], |o, n| {
            data.get(o..o + n)
                .map(<[u8]>::to_vec)
                .ok_or_else(|| Error::Document("short".into()))
        })
        .unwrap();
        assert_eq!(g, vec![2, 3, 10]);
        assert!(gather([(19, 4)], |_, _| Err(Error::Document("x".into()))).is_err());
    }
}
