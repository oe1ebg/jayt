//! Menu codec (R9): the menu items of `menu_ft3185.json` between stored bytes and document values.
//! Every item, cell offset, encoding, transform and value spec comes from the dictionary; the rules that live here are
//! named where used.
//!
//! One item type serves the set-mode cells of the image (`storage.image`); one decode ([`MenuItem::decode`]) turns the stored bytes of an
//! item into its [`Decoded`] value. The item carries what the write direction (document value to bytes, added with
//! the import path) needs: cells, encoding, transform and value spec.

use std::sync::OnceLock;

use serde_json::{json, Map, Value};

use crate::error::{Error, Result};
use crate::format::walker::hex;

/// How a stored item is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// Printable ASCII text, zero padded.
    Text,
    /// Signed byte.
    S8,
    /// Unsigned big-endian integer over the concatenated cells (`u8`, `u16be`, composite).
    BigEndian,
}

/// One cell of an item in the radio image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    /// Absolute offset in the image (the offset of the `base` block of the FT-3185 dictionary is added).
    pub offset: usize,
    pub size: usize,
    /// Bit mask of the cell (FT-3185 items that own some bits of a byte).
    pub mask: Option<u8>,
    /// Field key of the cell (`field` in the dictionary), empty if none.
    pub field: &'static str,
}

/// One menu item that has a stored location.
#[derive(Debug, Clone)]
pub struct MenuItem {
    /// `P1-P2-P3` or the `CMD.name` key of a function item (FTX-1), the item key (FT-3185).
    pub key: &'static str,
    /// Document key (`settings....`); empty when the item has none.
    pub doc_key: &'static str,
    /// Item number of the FT-3185 menu (0 for FTX-1).
    pub number: i64,
    /// An item of `other_items` of the FT-3185 menu (stored outside the set-mode block, no dialog item).
    pub other: bool,
    /// The `value` description of the dictionary.
    pub value: &'static Value,
    encoding: Encoding,
    remap: Option<&'static Map<String, Value>>,
    mul: Option<i64>,
    add: i64,
    /// Cells in the radio image, in value order.
    pub cells: Vec<Cell>,
}

/// What a stored item reads as.
#[derive(Debug, Clone, PartialEq)]
pub struct Decoded {
    /// The stored bytes are a valid value of the item (rule `shown`: inside the item's range, a code of its enum,
    /// printable text).
    pub shown: bool,
    /// The document value (for an item that is not shown: the number for `int`, null otherwise).
    pub value: Value,
    /// What the file keeps when the value is not shown: the stored number (big-endian over the cells), the text, or
    /// `{"hex": ...}` for text that is not printable.
    pub legacy: Value,
    /// The stored number after mask, remap and transform (0 for text).
    pub number: i64,
}

impl Decoded {
    /// The value when it is expressible, else the number (rule `other_values: raw` of the FT-3185 menu).
    pub fn value_or_number(&self) -> Value {
        if self.value.is_null() {
            Value::from(self.number)
        } else {
            self.value.clone()
        }
    }
}

fn bad_item(key: &str, what: &str) -> Error {
    Error::Spec(format!("menu item {key}: {what}"))
}

fn parse_cells(list: &'static Value, base: usize, key: &str) -> Result<Vec<Cell>> {
    let arr = list
        .get("cells")
        .and_then(Value::as_array)
        .ok_or_else(|| bad_item(key, "no cells"))?;
    arr.iter()
        .map(|c| {
            let (Some(o), Some(s)) = (
                c.get("offset").and_then(Value::as_u64),
                c.get("size").and_then(Value::as_u64),
            ) else {
                return Err(bad_item(key, "cell without offset or size"));
            };
            let mask = match c.get("mask").and_then(Value::as_str) {
                None => None,
                Some(m) => Some(
                    u8::from_str_radix(m.trim_start_matches("0x"), 16)
                        .map_err(|_| bad_item(key, "bad cell mask"))?,
                ),
            };
            Ok(Cell {
                offset: base + o as usize,
                size: s as usize,
                mask,
                field: c.get("field").and_then(Value::as_str).unwrap_or(""),
            })
        })
        .collect()
}

/// The item at `it`; `base` is added to its image offsets.
fn parse_item(it: &'static Value, base: usize) -> Result<MenuItem> {
    let key = it.get("key").and_then(Value::as_str).unwrap_or_default();
    let storage = it.get("storage");
    let image = storage
        .and_then(|s| s.get("image"))
        .ok_or_else(|| bad_item(key, "no image storage"))?;
    let encoding = match image.get("encoding").and_then(Value::as_str) {
        Some("text") => Encoding::Text,
        Some("s8") => Encoding::S8,
        Some(_) => Encoding::BigEndian,
        None => return Err(bad_item(key, "no encoding")),
    };
    let tr = image.get("transform");
    let num = |name: &str| -> Result<Option<i64>> {
        match tr.and_then(|t| t.get(name)) {
            None => Ok(None),
            Some(v) => v
                .as_i64()
                .map(Some)
                .ok_or_else(|| bad_item(key, "transform is not an integer")),
        }
    };
    Ok(MenuItem {
        key,
        doc_key: it
            .get("doc_key")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        number: it.get("number").and_then(Value::as_i64).unwrap_or(0),
        other: false,
        value: it.get("value").unwrap_or(&Value::Null),
        encoding,
        remap: tr.and_then(|t| t.get("remap")).and_then(Value::as_object),
        mul: num("mul")?,
        add: num("add")?.unwrap_or(0),
        cells: parse_cells(image, base, key)?,
    })
}

fn is_value(it: &Value) -> bool {
    it.get("kind").and_then(Value::as_str) == Some("value")
}

/// The FT-3185 items of `menu`: the value items sorted by item number, then `other_items`.
fn ft3185_list(menu: &'static Value) -> Result<Vec<MenuItem>> {
    let mut out = Vec::new();
    for (name, other) in [("items", false), ("other_items", true)] {
        let list = menu
            .get(name)
            .and_then(Value::as_array)
            .ok_or_else(|| Error::Spec(format!("menu_ft3185.json: no {name}")))?;
        let mut part = Vec::new();
        for it in list.iter().filter(|it| is_value(it)) {
            let base_name = it
                .pointer("/storage/image/base")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let base = menu
                .pointer(&format!("/bases/{base_name}/offset"))
                .and_then(Value::as_u64)
                .ok_or_else(|| Error::Spec(format!("menu base {base_name} missing")))?;
            let mut item = parse_item(it, base as usize)?;
            item.other = other;
            part.push(item);
        }
        if !other {
            part.sort_by_key(|i| i.number);
        }
        out.extend(part);
    }
    Ok(out)
}

type Cache = OnceLock<std::result::Result<Vec<MenuItem>, String>>;

fn cached(
    cell: &'static Cache,
    build: impl FnOnce() -> Result<Vec<MenuItem>>,
) -> Result<&'static [MenuItem]> {
    cell.get_or_init(|| build().map_err(|e| e.to_string()))
        .as_ref()
        .map(Vec::as_slice)
        .map_err(|e| Error::Spec(e.clone()))
}

/// The FT-3185 value items: dialog items by item number, then the `other_items`.
pub fn ft3185_items() -> Result<&'static [MenuItem]> {
    static ITEMS: Cache = OnceLock::new();
    cached(&ITEMS, || ft3185_list(dictionary()?))
}

impl MenuItem {
    /// The first image cell.
    pub fn first_cell(&self) -> Result<Cell> {
        self.cells
            .first()
            .copied()
            .ok_or_else(|| bad_item(self.key, "no cells"))
    }

    /// The number of bytes of all cells of the item.
    pub fn stored_len(&self) -> usize {
        self.cells.iter().map(|c| c.size).sum()
    }

    /// The stored bytes of a document value for the image cells of the item (see [`MenuItem::encode_width`]).
    pub fn encode(&self, value: &Value) -> Result<Vec<u8>> {
        self.encode_width(value, self.stored_len())
    }

    /// The stored bytes (`width` of them: [`MenuItem::stored_len`] for the image cells, [`MenuItem::rt_width`] for the
    /// RT settings copy) of a document value: the inverse of [`MenuItem::decode`] for a shown item (text padded with
    /// zero; number or enum name through the range, the enum, the transform and the cell layout). For an item that
    /// owns some bits of a byte the bytes hold only those bits (see [`MenuItem::scatter`]). The result is checked by
    /// reading it back: a value the cells cannot hold is a document error.
    pub fn encode_width(&self, value: &Value, width: usize) -> Result<Vec<u8>> {
        let err = |m: String| Error::Document(format!("{}: {m}", self.doc_key));
        let n = width;
        if self.encoding == Encoding::Text {
            if let Some(h) = value.get("hex").and_then(Value::as_str) {
                return crate::format::walker::from_hex(h)
                    .filter(|b| b.len() == n)
                    .ok_or_else(|| err(format!("{{\"hex\"}} must be {n} bytes of hex")));
            }
            let t = value.as_str().ok_or_else(|| err("expected text".into()))?;
            if !t.bytes().all(|b| (32..127).contains(&b)) {
                return Err(err("text must be printable ASCII".into()));
            }
            if t.len() > n {
                return Err(err(format!(
                    "text is longer than the {n} bytes of the item"
                )));
            }
            let mut b = t.as_bytes().to_vec();
            b.resize(n, 0);
            return Ok(b);
        }
        let v = self.value;
        // `other_values: raw` (FT-3185 menu): a number the menu cannot show is stored as it is
        let raw_other = v["other_values"] == "raw";
        // the enum entry the value names: by name, or by a number that is one of its codes
        let entry = if v["type"] == "enum" {
            let list = || v["values"].as_array().into_iter().flatten();
            list().find(|e| &e["value"] == value).or_else(|| {
                value
                    .as_i64()
                    .and_then(|n| list().find(|e| e["code"].as_i64() == Some(n)))
            })
        } else {
            None
        };
        let x = match v["type"].as_str() {
            Some("int") | Some("code") => value
                .as_i64()
                .or_else(|| {
                    value
                        .as_f64()
                        .filter(|f| f.fract() == 0.0)
                        .map(|f| f as i64)
                })
                .ok_or_else(|| err(format!("{value} is not a whole number")))?,
            Some("enum") => entry
                .and_then(|e| e["code"].as_i64())
                .or_else(|| value.as_i64().filter(|_| raw_other))
                .ok_or_else(|| err(format!("{value} is not a value of the item")))?,
            _ => return Err(err("the item has no value type".into())),
        };
        let m = self.mul.unwrap_or(1);
        let un = x.wrapping_sub(self.add);
        if m == 0 || un % m != 0 {
            return Err(err(format!("{x} is not a multiple of the item's unit")));
        }
        let mut stored = un / m;
        if let Some(k) = self.remap.and_then(|r| {
            r.iter()
                .find(|(_, y)| y.as_i64() == Some(stored))
                .and_then(|(k, _)| k.parse::<i64>().ok())
        }) {
            stored = k;
        }
        let bytes = match (self.encoding, self.cells.as_slice()) {
            (Encoding::S8, _) if n != 1 => {
                return Err(err(format!("{x} does not fit a signed byte of {n} bytes")))
            }
            (Encoding::S8, _) => {
                let b =
                    i8::try_from(stored).map_err(|_| err(format!("{x} does not fit a byte")))?;
                vec![b as u8]
            }
            (_, [Cell { mask: Some(mk), .. }]) if n == 1 => {
                let sh = mk.trailing_zeros();
                let b = u8::try_from(stored << sh)
                    .ok()
                    .filter(|b| b & !mk == 0 && stored >= 0)
                    .ok_or_else(|| err(format!("{x} does not fit the bits of the item")))?;
                vec![b]
            }
            _ => {
                let u = u64::try_from(stored).map_err(|_| err(format!("{x} is negative")))?;
                if n < 8 && u >> (8 * n) != 0 {
                    return Err(err(format!("{x} does not fit {n} bytes")));
                }
                u.to_be_bytes()[8 - n.min(8)..].to_vec()
            }
        };
        let back = self.decode(&bytes);
        let named = entry.is_some();
        let expect = match entry {
            Some(e) => e["value"].clone(),
            None => Value::from(x),
        };
        let got = if named {
            back.value.clone()
        } else {
            back.value_or_number()
        };
        if !(back.shown || raw_other) || got != expect {
            return Err(err(format!("{value} cannot be stored in the item")));
        }
        Ok(bytes)
    }

    /// Write the stored bytes `raw` of the item (see [`MenuItem::encode`]) into the cells of `image`; a cell that owns
    /// some bits of a byte changes only those bits.
    pub fn scatter(&self, image: &mut [u8], raw: &[u8]) -> Result<()> {
        let mut at = 0;
        for c in &self.cells {
            let dst = image.get_mut(c.offset..c.offset + c.size).ok_or_else(|| {
                Error::Document(format!("{}: cell is outside the image", self.key))
            })?;
            let src = raw
                .get(at..at + c.size)
                .ok_or_else(|| Error::Document(format!("{}: too few bytes", self.key)))?;
            match c.mask {
                Some(m) => {
                    for (d, s) in dst.iter_mut().zip(src) {
                        *d = (*d & !m) | (s & m);
                    }
                }
                None => dst.copy_from_slice(src),
            }
            at += c.size;
        }
        Ok(())
    }

    /// Read the item from its stored bytes `raw` (see [`MenuItem::gather`]).
    pub fn decode(&self, raw: &[u8]) -> Decoded {
        if self.encoding == Encoding::Text {
            let end = raw.iter().rposition(|&b| b != 0).map_or(0, |p| p + 1);
            let text = &raw[..end];
            return if text.iter().all(|b| (32..127).contains(b)) {
                let s = Value::String(text.iter().map(|&c| c as char).collect());
                Decoded {
                    shown: true,
                    value: s.clone(),
                    legacy: s,
                    number: 0,
                }
            } else {
                Decoded {
                    shown: false,
                    value: Value::Null,
                    legacy: json!({ "hex": hex(raw) }),
                    number: 0,
                }
            };
        }
        let unsigned = raw.iter().fold(0i64, |a, &b| (a << 8) | i64::from(b));
        let mut x = match (self.encoding, raw.first(), self.cells.as_slice()) {
            (Encoding::S8, Some(&b), _) => i64::from(b as i8),
            // an item that owns some bits of a byte: the bits, shifted down (`mask` of the cell)
            (_, Some(&b), [Cell { mask: Some(m), .. }]) => i64::from((b & m) >> m.trailing_zeros()),
            _ => unsigned,
        };
        if let Some(y) = self
            .remap
            .and_then(|m| m.get(&x.to_string()))
            .and_then(Value::as_i64)
        {
            x = y;
        }
        x = x.wrapping_mul(self.mul.unwrap_or(1)).wrapping_add(self.add);
        let v = self.value;
        let (shown, value) = match v["type"].as_str() {
            Some("int") => (
                v["min"].as_i64().is_some_and(|m| m <= x)
                    && v["max"].as_i64().is_some_and(|m| x <= m),
                Value::from(x),
            ),
            Some("enum") => {
                let name = v["values"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|e| e["code"].as_i64() == Some(x))
                    .map(|e| e["value"].clone());
                (name.is_some(), name.unwrap_or(Value::Null))
            }
            Some("code") => (true, Value::from(x)),
            _ => (false, Value::Null),
        };
        Decoded {
            shown,
            value,
            legacy: Value::from(unsigned),
            number: x,
        }
    }
}

/// The settings dictionary of the FT-3185 (`menu_ft3185.json`): pack data the kit has no schema for.
pub fn dictionary() -> Result<&'static Value> {
    static DICT: OnceLock<std::result::Result<Value, String>> = OnceLock::new();
    DICT.get_or_init(|| {
        serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/menu_ft3185.json")))
            .map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(|e| Error::Spec(format!("menu_ft3185.json: {e}")))
}
