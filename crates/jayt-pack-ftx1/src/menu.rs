//! Menu codec of the FTX-1: the menu items of `menu_ftx1.json` between the stored bytes of a radio image and the
//! values of a document. Every item, cell offset, encoding, transform and value spec comes from the dictionary (pack
//! data of the embedded spec); the rules that live here are named where used.
//!
//! One item type serves the cells of the image (`storage.image`). [`MenuItem::decode`] turns the stored bytes of an item
//! into its [`Decoded`] value; [`MenuItem::encode`] is its inverse. The code follows the FT-3185 pack's menu codec,
//! with the two things the FTX-1 menu has and the FT-3185 menu has not: the items of `function_items` (document keys
//! below `settings.function.`) and the stored form of an item that is not shown (`legacy`).

use std::sync::OnceLock;

use rigpack_codec::format::walker::{from_hex, hex};
use rigpack_codec::{Error, Result};
use serde_json::{json, Map, Value};

use crate::spec::pack_spec;

/// How a stored item is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Encoding {
    /// Printable ASCII text, zero padded.
    Text,
    /// Signed byte.
    S8,
    /// Unsigned big-endian integer over the concatenated cells (`u8`, `u16be`, composite).
    BigEndian,
}

/// One cell of an item in the radio image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Cell {
    /// Offset in the image.
    pub offset: usize,
    pub size: usize,
    /// Bit mask of the cell (an item that owns some bits of a byte).
    pub mask: Option<u8>,
    /// The key of the field of the image that the cell holds (`field` of the dictionary cell), or empty.
    pub field: &'static str,
}

/// One menu item that has a stored location and a document key.
#[derive(Debug, Clone)]
pub(crate) struct MenuItem {
    /// `P1-P2-P3` or the `CMD.name` key of a function item.
    pub key: &'static str,
    /// Document key (`settings....`).
    pub doc_key: &'static str,
    /// An item of `function_items` (document keys below `settings.function.`).
    pub function: bool,
    /// The `value` description of the dictionary.
    pub value: &'static Value,
    encoding: Encoding,
    remap: Option<&'static Map<String, Value>>,
    mul: Option<i64>,
    add: i64,
    /// Cells in the radio image, in value order.
    pub cells: Vec<Cell>,
    /// Cells of the program's settings copy (`storage.rt_copy`): `(offset in the RadioSpecific structure, size)`.
    pub rt_cells: Vec<(usize, usize)>,
}

/// What a stored item reads as.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Decoded {
    /// The stored bytes are a valid value of the item (rule `shown`: inside the item's range, a code of its enum,
    /// printable text).
    pub shown: bool,
    /// The document value (for an item that is not shown: null).
    pub value: Value,
    /// What the file keeps when the value is not shown: the stored number (big-endian over the cells), the text, or
    /// `{"hex": ...}` for text that is not printable.
    pub legacy: Value,
}

/// `n` as `width` big-endian bytes (`None` if it is negative or does not fit).
fn be_bytes(n: i64, width: usize) -> Option<Vec<u8>> {
    let n = u64::try_from(n).ok()?;
    let all = n.to_be_bytes();
    if width >= 8 {
        let mut out = vec![0u8; width - 8];
        out.extend(all);
        return Some(out);
    }
    let (high, low) = all.split_at(8 - width);
    high.iter().all(|&b| b == 0).then(|| low.to_vec())
}

fn bad_item(key: &str, what: &str) -> Error {
    Error::Spec(format!("menu item {key}: {what}"))
}

fn parse_cells(image: &'static Value, key: &str) -> Result<Vec<Cell>> {
    let arr = image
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
                offset: o as usize,
                size: s as usize,
                mask,
                field: c.get("field").and_then(Value::as_str).unwrap_or(""),
            })
        })
        .collect()
}

fn parse_item(it: &'static Value, function: bool) -> Result<MenuItem> {
    let key = it.get("key").and_then(Value::as_str).unwrap_or_default();
    let image = it
        .get("storage")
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
        function,
        value: it.get("value").unwrap_or(&Value::Null),
        encoding,
        remap: tr.and_then(|t| t.get("remap")).and_then(Value::as_object),
        mul: num("mul")?,
        add: num("add")?.unwrap_or(0),
        cells: parse_cells(image, key)?,
        rt_cells: match it
            .get("storage")
            .and_then(|s| s.get("rt_copy"))
            .filter(|r| r.is_object())
        {
            Some(rt) => parse_cells(rt, key)?
                .into_iter()
                .map(|c| (c.offset, c.size))
                .collect(),
            None => Vec::new(),
        },
    })
}

/// The FTX-1 items of the menu dictionary: the items of kind `value` with a document key, `items` then
/// `function_items`.
fn list(menu: &'static Value) -> Result<Vec<MenuItem>> {
    let mut out = Vec::new();
    for (array, function) in [("items", false), ("function_items", true)] {
        let Some(items) = menu.get(array).and_then(Value::as_array) else {
            return Err(Error::Spec(format!("menu_ftx1.json: {array} missing")));
        };
        for it in items {
            if it.get("kind").and_then(Value::as_str) != Some("value")
                || it.get("doc_key").and_then(Value::as_str).is_none()
            {
                continue;
            }
            out.push(parse_item(it, function)?);
        }
    }
    Ok(out)
}

/// The settings dictionary of the FTX-1 (`menu_ftx1.json`): pack data the kit has no schema for.
pub(crate) fn dictionary() -> Result<&'static Value> {
    pack_spec().dictionary("menu_ftx1.json")
}

/// The FTX-1 items that carry a document key, in dictionary order: `items`, then `function_items`.
pub(crate) fn items() -> Result<&'static [MenuItem]> {
    static ITEMS: OnceLock<std::result::Result<Vec<MenuItem>, String>> = OnceLock::new();
    ITEMS
        .get_or_init(|| dictionary().and_then(list).map_err(|e| e.to_string()))
        .as_ref()
        .map(Vec::as_slice)
        .map_err(|e| Error::Spec(e.clone()))
}

/// The FTX-1 item with document key `doc_key`.
pub(crate) fn item_by_doc_key(doc_key: &str) -> Option<&'static MenuItem> {
    items().ok()?.iter().find(|m| m.doc_key == doc_key)
}

impl MenuItem {
    /// The stored number times the unit of the item in kHz (`mul` of the transform, else `unit_scale` of the value).
    pub fn kilohertz(&self, raw: &[u8]) -> i64 {
        let n = raw.iter().fold(0i64, |a, &b| (a << 8) | i64::from(b));
        n * self
            .mul
            .unwrap_or_else(|| self.value["unit_scale"].as_i64().unwrap_or(1))
    }

    /// The stored bytes of the item from a radio image (zero for cells beyond the image).
    pub fn gather(&self, image: &[u8]) -> Vec<u8> {
        let mut raw = Vec::new();
        for c in &self.cells {
            for i in c.offset..c.offset + c.size {
                raw.push(image.get(i).copied().unwrap_or(0));
            }
        }
        raw
    }

    /// The number of bytes of all cells of the item.
    pub fn stored_len(&self) -> usize {
        self.cells.iter().map(|c| c.size).sum()
    }

    /// The stored bytes of a document value for the cells of the item: the inverse of [`MenuItem::decode`] for a shown
    /// item (text padded with zero; number or enum name through the range, the enum, the transform and the cell
    /// layout). For an item that owns some bits of a byte the bytes hold only those bits (see
    /// [`MenuItem::scatter`]). The result is checked by reading it back: a value the cells cannot hold is a document
    /// error that names the item.
    pub fn encode(&self, value: &Value) -> Result<Vec<u8>> {
        self.encode_width(value, self.stored_len())
    }

    /// Total size of the cells of the program's settings copy.
    pub fn rt_width(&self) -> usize {
        self.rt_cells.iter().map(|c| c.1).sum()
    }

    /// [`MenuItem::encode`] for `width` stored bytes: [`MenuItem::stored_len`] for the image cells, [`MenuItem::rt_width`]
    /// for the settings copy of the program.
    pub fn encode_width(&self, value: &Value, width: usize) -> Result<Vec<u8>> {
        let err = |m: String| Error::Document(format!("{}: {m}", self.doc_key));
        let n = width;
        if self.encoding == Encoding::Text {
            if let Some(h) = value.get("hex").and_then(Value::as_str) {
                return from_hex(h)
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
        let (named, expect) = match entry {
            Some(e) => (true, e["value"].clone()),
            None => (false, Value::from(x)),
        };
        // an item that is not named by an enum entry reads back as its number
        let got = if named || !back.value.is_null() {
            back.value.clone()
        } else {
            self.number_of(&bytes).into()
        };
        if !back.shown || got != expect {
            return Err(err(format!("{value} cannot be stored in the item")));
        }
        Ok(bytes)
    }

    /// The stored bytes of the `legacy` form of an item that is not shown (the stored number, or `{"hex": ...}`).
    pub fn encode_legacy(&self, legacy: &Value) -> Result<Vec<u8>> {
        self.legacy_bytes(legacy, self.stored_len())
    }

    /// [`MenuItem::encode_legacy`] for `width` stored bytes.
    pub fn legacy_bytes(&self, legacy: &Value, width: usize) -> Result<Vec<u8>> {
        let bad = |what: String| Error::Document(format!("{}: {what}", self.doc_key));
        let out = match legacy {
            Value::String(t) if self.encoding == Encoding::Text => {
                let mut b = t.as_bytes().to_vec();
                b.resize(width, 0);
                b
            }
            Value::Number(n) => n
                .as_i64()
                .and_then(|n| be_bytes(n, width))
                .ok_or_else(|| bad(format!("{n} does not fit {width} bytes")))?,
            other => other
                .get("hex")
                .and_then(Value::as_str)
                .and_then(from_hex)
                .ok_or_else(|| {
                    bad(format!(
                        "{other} is neither a stored number nor an object with hex"
                    ))
                })?,
        };
        if out.len() != width {
            return Err(bad(format!("{} bytes, the item stores {width}", out.len())));
        }
        Ok(out)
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

    /// The stored number after cell mask, remap and transform.
    fn number_of(&self, raw: &[u8]) -> i64 {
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
        x.wrapping_mul(self.mul.unwrap_or(1)).wrapping_add(self.add)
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
                }
            } else {
                Decoded {
                    shown: false,
                    value: Value::Null,
                    legacy: json!({ "hex": hex(raw) }),
                }
            };
        }
        let unsigned = raw.iter().fold(0i64, |a, &b| (a << 8) | i64::from(b));
        let x = self.number_of(raw);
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
        }
    }
}
