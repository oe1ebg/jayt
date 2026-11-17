//! Menu codec (R9): the menu items of `menu_ftx1.json` and `menu_ft3185.json` between stored bytes and document values.
//! Every item, cell offset, encoding, transform and value spec comes from the dictionary; the rules that live here are
//! named where used.
//!
//! One item type serves the FTX-1 image cells (`storage.image`), the cells of the RT settings copy
//! (`storage.rt_copy`) and the FT-3185 set-mode cells; one decode ([`MenuItem::decode`]) turns the stored bytes of an
//! item into its [`Decoded`] value. The item carries what the write direction (document value to bytes, added with
//! the import path) needs: cells, encoding, transform and value spec.

use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;

use serde_json::{json, Map, Value};

use crate::error::{Error, Result};
use crate::format::walker::hex;
use crate::spec::spec;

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
    /// An item of `function_items` (the FTX-1 FUNCTION block, document keys below `settings.function.`).
    pub function: bool,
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
    /// Cells of the RT settings copy (`storage.rt_copy`): `(offset in the RadioSpecific structure, size)`.
    pub rt_cells: Vec<(usize, usize)>,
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
    let rt_cells = match storage
        .and_then(|s| s.get("rt_copy"))
        .filter(|r| r.is_object())
    {
        Some(rt) => parse_cells(rt, 0, key)?
            .into_iter()
            .map(|c| (c.offset, c.size))
            .collect(),
        None => Vec::new(),
    };
    Ok(MenuItem {
        key,
        doc_key: it
            .get("doc_key")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        number: it.get("number").and_then(Value::as_i64).unwrap_or(0),
        function: false,
        other: false,
        value: it.get("value").unwrap_or(&Value::Null),
        encoding,
        remap: tr.and_then(|t| t.get("remap")).and_then(Value::as_object),
        mul: num("mul")?,
        add: num("add")?.unwrap_or(0),
        cells: parse_cells(image, base, key)?,
        rt_cells,
    })
}

fn is_value(it: &Value) -> bool {
    it.get("kind").and_then(Value::as_str) == Some("value")
}

/// The FTX-1 items of `menu`: the items of kind `value` with a document key, `items` then `function_items`.
fn ftx1_list(menu: &'static Value) -> Result<Vec<MenuItem>> {
    let mut out = Vec::new();
    for (array, function) in [("items", false), ("function_items", true)] {
        let Some(list) = menu.get(array).and_then(Value::as_array) else {
            return Err(Error::Spec(format!("menu_ftx1.json: {array} missing")));
        };
        for it in list.iter().filter(|it| is_value(it)) {
            if it.get("doc_key").and_then(Value::as_str).is_none() {
                continue;
            }
            let mut item = parse_item(it, 0)?;
            item.function = function;
            out.push(item);
        }
    }
    Ok(out)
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

/// The FTX-1 items that carry a document key, in dictionary order: `items`, then `function_items`.
pub fn ftx1_items() -> Result<&'static [MenuItem]> {
    static ITEMS: Cache = OnceLock::new();
    cached(&ITEMS, || ftx1_list(&spec()?.menu_ftx1))
}

/// The FTX-1 item with document key `doc_key`.
pub fn ftx1_item(doc_key: &str) -> Option<&'static MenuItem> {
    static BY_KEY: OnceLock<HashMap<&'static str, usize>> = OnceLock::new();
    let items = ftx1_items().ok()?;
    let map = BY_KEY.get_or_init(|| {
        items
            .iter()
            .enumerate()
            .map(|(i, m)| (m.doc_key, i))
            .collect()
    });
    map.get(doc_key).map(|&i| &items[i])
}

/// The FT-3185 value items: dialog items by item number, then the `other_items`.
pub fn ft3185_items() -> Result<&'static [MenuItem]> {
    static ITEMS: Cache = OnceLock::new();
    cached(&ITEMS, || ft3185_list(&spec()?.menu_ft3185))
}

/// The bytes of `cells` concatenated, each cell read by `read(offset, size)`.
pub fn gather_with(
    cells: impl IntoIterator<Item = (usize, usize)>,
    read: impl Fn(usize, usize) -> Result<Vec<u8>>,
) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for (o, n) in cells {
        out.extend(read(o, n)?);
    }
    Ok(out)
}

impl MenuItem {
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

    /// The first image cell.
    pub fn first_cell(&self) -> Result<Cell> {
        self.cells
            .first()
            .copied()
            .ok_or_else(|| bad_item(self.key, "no cells"))
    }

    /// The stored number times the unit of the item in kHz (`mul` of the transform, else `unit_scale` of the value).
    pub fn kilohertz(&self, raw: &[u8]) -> i64 {
        let n = raw.iter().fold(0i64, |a, &b| (a << 8) | i64::from(b));
        n * self
            .mul
            .unwrap_or_else(|| self.value["unit_scale"].as_i64().unwrap_or(1))
    }

    /// The number of bytes of all cells of the item.
    pub fn stored_len(&self) -> usize {
        self.cells.iter().map(|c| c.size).sum()
    }

    /// Total size of the cells of the RT settings copy.
    pub fn rt_width(&self) -> usize {
        self.rt_cells.iter().map(|c| c.1).sum()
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

    /// The stored bytes of the `legacy` form of an item that is not shown (the stored number, or `{"hex": ...}`) over
    /// the image cells: see [`MenuItem::legacy_bytes`].
    pub fn encode_legacy(&self, legacy: &Value) -> Result<Vec<u8>> {
        self.legacy_bytes(legacy, self.stored_len())
    }

    /// The stored bytes (`width` of them) of a `legacy` value of [`Decoded`]: the inverse of the `legacy` of
    /// [`MenuItem::decode`] (a number big-endian, the text of a text item, or `{"hex": ...}`).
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
                .and_then(crate::format::walker::from_hex)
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

// ------------------------------------------------------------------------------------------- EX value rules

/// The value rule of one EX set item as the radio takes it on the CAT line (protocol gate, rule `value_rule` of the
/// `ex_set` match kind): the width and the value spec of the menu dictionary, nothing else. A value is admitted only
/// in the canonical form the radio prints it in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExValueRule {
    /// `int` and `code` items: a whole number in `min..=max`, printed with `width` digits, zero padded, with a sign
    /// (the width counts it) when the range holds negative numbers.
    Int { min: i64, max: i64, width: usize },
    /// `enum` items: one of the codes, zero padded to `width` digits, no sign.
    Enum { codes: BTreeSet<i64>, width: usize },
    /// Printable-ASCII `text` items: at most `width` bytes, printable ASCII except `;`, then zero padding; all zero
    /// bytes clear the item.
    Text { width: usize },
}

impl ExValueRule {
    /// Whether the radio takes `value` (the bytes between the item key and the `;`).
    pub fn accepts(&self, value: &[u8]) -> bool {
        match self {
            ExValueRule::Int { min, max, width } => {
                let Some(n) = signed_number(value) else {
                    return false;
                };
                let canonical = if *min < 0 {
                    format!("{n:+0width$}")
                } else {
                    format!("{n:0width$}")
                };
                (*min..=*max).contains(&n) && value == canonical.as_bytes()
            }
            ExValueRule::Enum { codes, width } => {
                let Some(n) = digits_number(value) else {
                    return false;
                };
                codes.contains(&n) && value == format!("{n:0width$}").as_bytes()
            }
            ExValueRule::Text { width } => {
                let printable = value
                    .iter()
                    .take_while(|&&b| (0x20..=0x7e).contains(&b) && b != b';')
                    .count();
                value.len() <= *width && value[printable..].iter().all(|&b| b == 0)
            }
        }
    }
}

/// `[0-9]+` as a number (`None` for any other text, and for a number beyond 64 bits, which no item holds).
fn digits_number(value: &[u8]) -> Option<i64> {
    if value.is_empty() || !value.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(value).ok()?.parse().ok()
}

/// `[+-]?[0-9]+` as a number (see [`digits_number`]).
fn signed_number(value: &[u8]) -> Option<i64> {
    match value.split_first() {
        Some((b'+', rest)) => digits_number(rest),
        Some((b'-', rest)) => digits_number(rest).and_then(i64::checked_neg),
        _ => digits_number(value),
    }
}

/// The key the radio knows an item by (`P1-P2-P3`): `radio.key`, else the program key of a `program_key` numbering,
/// else the item key.
pub fn radio_key(item: &Value) -> &str {
    if let Some(k) = item.pointer("/radio/key").and_then(Value::as_str) {
        return k;
    }
    let numbering = item.get("numbering");
    if numbering
        .and_then(|n| n.get("radio"))
        .and_then(Value::as_str)
        == Some("program_key")
    {
        if let Some(k) = numbering
            .and_then(|n| n.get("program_key"))
            .and_then(Value::as_str)
        {
            return k;
        }
    }
    item.get("key").and_then(Value::as_str).unwrap_or_default()
}

/// The width of the item on the CAT line: `radio.cat_width`, else `digits`, else the characters of a text item.
fn radio_width(item: &Value) -> Option<usize> {
    let width = item
        .pointer("/radio/cat_width")
        .or_else(|| item.get("digits"))
        .or_else(|| {
            let text = item.pointer("/value/type").and_then(Value::as_str) == Some("text");
            text.then(|| item.pointer("/value/chars")).flatten()
        })?;
    width.as_u64().filter(|w| *w >= 1).map(|w| w as usize)
}

/// The value rule of one item, or `None` when its values cannot be validated (no value spec, no width, an enum with a
/// code that is not a whole number, a text item with another charset).
pub fn ex_value_rule(item: &Value) -> Option<ExValueRule> {
    let value = item.get("value").filter(|v| v.is_object())?;
    let width = radio_width(item)?;
    match value.get("type").and_then(Value::as_str) {
        Some("int") | Some("code") => Some(ExValueRule::Int {
            min: value.get("min")?.as_i64()?,
            max: value.get("max")?.as_i64()?,
            width,
        }),
        Some("enum") => {
            let codes = value
                .get("values")?
                .as_array()?
                .iter()
                .map(|v| v.get("code").and_then(Value::as_i64))
                .collect::<Option<BTreeSet<i64>>>()?;
            Some(ExValueRule::Enum { codes, width })
        }
        Some("text") if value.get("charset").and_then(Value::as_str) == Some("printable-ascii") => {
            Some(ExValueRule::Text { width })
        }
        _ => None,
    }
}

/// The EX value rules of a radio menu (`items` and `vendor_items`) by radio key. A key that names more than one item
/// has no rule (`None`): the gate then refuses every set of it.
pub fn ex_value_rules(menu: &Value) -> HashMap<String, Option<ExValueRule>> {
    let mut by_key: HashMap<&str, Vec<&Value>> = HashMap::new();
    for list in ["items", "vendor_items"] {
        for item in menu
            .get(list)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            by_key.entry(radio_key(item)).or_default().push(item);
        }
    }
    by_key
        .into_iter()
        .map(|(k, items)| {
            let rule = match items.as_slice() {
                [only] => ex_value_rule(only),
                _ => None,
            };
            (k.to_owned(), rule)
        })
        .collect()
}

/// The FTX-1 menu item (an entry of `items`) of the setting at the dotted `path` below `settings` (for example
/// `radio_setting.mode_ssb.af_treble_gain`), with the key the radio knows it by (`P1-P2-P3`, the EX item).
pub fn ftx1_ex_item(path: &str) -> Result<Option<(&'static Value, String)>> {
    let wanted = format!("settings.{path}");
    Ok(spec()?
        .menu_ftx1
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|it| it.get("doc_key").and_then(Value::as_str) == Some(wanted.as_str()))
        .map(|it| (it, radio_key(it).to_owned())))
}

/// The document value of an EX answer (the bytes between the item key and the `;`) for `item`: the number of an
/// `int`/`code` item, the name of the code of an `enum` item, the text of a `text` item. `None` when the item has no
/// value rule or the answer is not in the canonical form of the rule (rule `ex_set`: width, sign, range).
pub fn ex_decode(item: &Value, answer: &[u8]) -> Option<Value> {
    let rule = ex_value_rule(item)?;
    if !rule.accepts(answer) {
        return None;
    }
    match rule {
        ExValueRule::Int { .. } => signed_number(answer).map(Value::from),
        ExValueRule::Enum { .. } => {
            let code = digits_number(answer)?;
            item.pointer("/value/values")?
                .as_array()?
                .iter()
                .find(|v| v.get("code").and_then(Value::as_i64) == Some(code))
                .and_then(|v| v.get("value").cloned())
        }
        ExValueRule::Text { .. } => {
            let text: Vec<u8> = answer.iter().copied().take_while(|&b| b != 0).collect();
            String::from_utf8(text).ok().map(Value::from)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn leak(v: Value) -> &'static Value {
        Box::leak(Box::new(v))
    }

    fn item(encoding: Encoding, mul: i64, add: i64, value: Value) -> MenuItem {
        MenuItem {
            key: "t",
            doc_key: "settings.t",
            number: 0,
            function: false,
            other: false,
            value: leak(value),
            encoding,
            remap: None,
            mul: Some(mul),
            add,
            cells: vec![
                Cell {
                    offset: 2,
                    size: 1,
                    mask: None,
                    field: "",
                },
                Cell {
                    offset: 5,
                    size: 1,
                    mask: None,
                    field: "",
                },
            ],
            rt_cells: Vec::new(),
        }
    }

    fn doc_item(doc_key: &str) -> &'static MenuItem {
        ftx1_item(doc_key).unwrap()
    }

    #[test]
    fn encode_is_the_inverse_of_decode() {
        let int = json!({"type": "int", "min": -20, "max": 100});
        let m = item(Encoding::BigEndian, 10, 5, int.clone());
        // two cells, stored = (x - 5) / 10
        let b = m.encode(&json!(55)).unwrap();
        assert_eq!(b, [0, 5]);
        assert_eq!(m.decode(&b).value, json!(55));
        assert!(m.encode(&json!(56)).is_err()); // not a multiple of the unit
        assert!(m.encode(&json!(-30)).is_err()); // below the range
        assert!(m.encode(&json!("x")).is_err());
        assert_eq!(m.encode(&json!(55.0)).unwrap(), [0, 5]);
        // signed byte
        let s = item(Encoding::S8, 1, 0, int);
        assert_eq!(s.encode_width(&json!(-7), 1).unwrap(), [0xF9]);
        // text
        let t = item(Encoding::Text, 1, 0, json!({"type": "text"}));
        assert_eq!(t.encode(&json!("AB")).unwrap(), [b'A', b'B']);
        assert!(t.encode(&json!("ABC")).is_err());
        assert!(t.encode(&json!("\u{e4}")).is_err());
        assert!(t.encode(&json!(5)).is_err());
        // enum by name, code by number
        let e = item(
            Encoding::BigEndian,
            1,
            0,
            json!({"type": "enum", "values": [{"code": 0, "value": "A"}, {"code": 258, "value": "B"}]}),
        );
        assert_eq!(e.encode(&json!("B")).unwrap(), [1, 2]);
        assert!(e.encode(&json!("C")).is_err());
        let c = item(Encoding::BigEndian, 1, 0, json!({"type": "code"}));
        assert_eq!(c.encode(&json!(3)).unwrap(), [0, 3]);
        assert!(c.encode(&json!(70_000)).is_err());
        assert!(c.encode(&json!(-1)).is_err());
        let other = item(Encoding::BigEndian, 1, 0, json!({"type": "nope"}));
        assert!(other.encode(&json!(1)).is_err());
    }

    #[test]
    fn legacy_values_and_cells_with_masks_are_written_back() {
        let c = item(Encoding::BigEndian, 1, 0, json!({"type": "code"}));
        assert_eq!(c.encode_legacy(&json!(258)).unwrap(), [1, 2]);
        assert_eq!(c.encode_legacy(&json!({"hex": "0a0b"})).unwrap(), [10, 11]);
        assert!(c.encode_legacy(&json!({"hex": "0a"})).is_err());
        assert!(c.encode_legacy(&json!(70_000)).is_err());
        assert!(c.encode_legacy(&json!("x")).is_err());
        // scatter puts the bytes in the cells; a masked cell changes only its bits
        let mut image = vec![0xFFu8; 8];
        c.scatter(&mut image, &[1, 2]).unwrap();
        assert_eq!((image[2], image[5], image[3]), (1, 2, 0xFF));
        let mut masked = item(
            Encoding::BigEndian,
            1,
            0,
            json!({"type": "int", "min": 0, "max": 3}),
        );
        masked.cells = vec![Cell {
            offset: 1,
            size: 1,
            mask: Some(0x0C),
            field: "",
        }];
        let b = masked.encode(&json!(3)).unwrap();
        assert_eq!(b, [0x0C]);
        let mut image = vec![0xF3u8; 4];
        masked.scatter(&mut image, &b).unwrap();
        assert_eq!(image, [0xF3, 0xFF, 0xF3, 0xF3]);
        assert_eq!(masked.decode(&image[1..2]).value, json!(3));
        assert!(masked.encode(&json!(4)).is_err());
        assert!(c.scatter(&mut [0u8; 3], &[1, 2]).is_err());
        assert!(c.scatter(&mut [0u8; 8], &[1]).is_err());
    }

    #[test]
    fn every_shown_dictionary_item_reads_back_what_it_stored() {
        // data-free: the all-zero image decodes every item; encoding the decoded value gives the same bytes
        let image = vec![0u8; 129_011];
        let mut shown = 0;
        for it in ftx1_items().unwrap() {
            let raw = it.gather(&image);
            let d = it.decode(&raw);
            if d.shown {
                assert_eq!(it.encode(&d.value).unwrap(), raw, "{}", it.key);
                shown += 1;
            } else {
                assert_eq!(it.encode_legacy(&d.legacy).unwrap(), raw, "{}", it.key);
            }
        }
        assert!(shown > 50);
    }

    #[test]
    fn the_dictionary_items_load_and_use_only_supported_transforms() {
        let items = ftx1_items().unwrap();
        assert!(items.len() > 400);
        assert!(items.iter().any(|i| i.function));
        assert!(items.iter().all(|i| i.doc_key.starts_with("settings.")));
        assert!(items.iter().all(|i| !i.cells.is_empty()));
        assert!(items.iter().all(|i| !i.rt_cells.is_empty()));
        assert!(ftx1_item("settings.nope").is_none());
    }

    #[test]
    fn rt_copy_and_image_cells_come_from_the_same_item() {
        let i = doc_item("settings.radio_setting.mode_ssb.af_treble_gain");
        assert_eq!(i.key, "01-01-01");
        assert_eq!(i.rt_cells, vec![(62240, 1)]);
        assert_eq!(i.cells[0].offset, 13634);
        assert!(i.cells[0].field.starts_with("ftx1."));
    }

    #[test]
    fn ft3185_items_are_ordered_and_resolve_their_base() {
        let items = ft3185_items().unwrap();
        let dialog: Vec<_> = items.iter().filter(|i| !i.other).collect();
        assert!(dialog.windows(2).all(|w| w[0].number <= w[1].number));
        assert!(items.iter().any(|i| i.other));
        let apo = items.iter().find(|i| i.key == "apo").unwrap();
        // the set-mode block lies at 176 of the image; the item is at its offset 0
        assert_eq!(apo.cells[0].offset, 176);
        assert_eq!(apo.decode(&[1]).value, json!("0.5H"));
        assert_eq!(apo.decode(&[99]).value_or_number(), json!(99));
        // an item that owns some bits of a byte
        let masked = items
            .iter()
            .find(|i| i.cells[0].mask.is_some())
            .expect("a masked item");
        let m = masked.cells[0].mask.unwrap();
        let d = masked.decode(&[0xFF]);
        assert_eq!(d.number, i64::from(m >> m.trailing_zeros()));
        assert_eq!(d.legacy, json!(255));
    }

    #[test]
    fn int_values_are_shown_inside_their_range_only() {
        let it = item(
            Encoding::S8,
            1,
            0,
            json!({"type": "int", "min": -20, "max": 10}),
        );
        assert_eq!(it.decode(&[0xEC]).value, json!(-20));
        assert!(it.decode(&[0xEC]).shown);
        let high = it.decode(&[0x0B]);
        assert!(!high.shown);
        assert_eq!(high.value, json!(11));
        assert_eq!(high.legacy, json!(11));
        assert_eq!(it.decode(&[0xFA]).legacy, json!(250));
        let scaled = item(
            Encoding::BigEndian,
            20,
            20,
            json!({"type": "int", "min": 20, "max": 400}),
        );
        assert_eq!(scaled.decode(&[2]).value, json!(60));
        assert!(!scaled.decode(&[0xFF]).shown);
        let two = item(
            Encoding::BigEndian,
            1,
            0,
            json!({"type": "int", "min": 0, "max": 65535}),
        );
        assert_eq!(two.decode(&[1, 2]).value, json!(258));
        let no_range = item(Encoding::BigEndian, 1, 0, json!({"type": "int"}));
        assert!(!no_range.decode(&[1]).shown);
    }

    #[test]
    fn real_items_apply_transform_and_range() {
        let i = doc_item("settings.radio_setting.mode_ssb.af_treble_gain");
        let d = i.decode(&[0xF6]);
        assert_eq!((d.shown, d.value, d.legacy), (true, json!(-10), json!(246)));
        let d = i.decode(&[100]);
        assert!(!d.shown, "above max");
        assert_eq!(d.value, json!(100));
        // mul + add transform: stored 5 -> 5 * 20 + 20
        let agc = doc_item("settings.radio_setting.mode_ssb.agc_fast_delay");
        let d = agc.decode(&[5]);
        assert_eq!((d.shown, d.value), (true, json!(120)));
        let e = doc_item("settings.radio_setting.mode_ssb.lcut_slope");
        assert!(e.decode(&[1]).value.is_string());
        assert!(e.decode(&[200]).value.is_null());
    }

    #[test]
    fn encode_is_the_inverse_of_decode_for_every_value_of_every_real_item() {
        for m in ftx1_items().unwrap() {
            let width = m.rt_width();
            let candidates: Vec<Value> = match m.value["type"].as_str() {
                Some("enum") => m.value["values"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|e| e["value"].clone())
                    .collect(),
                Some("int") => vec![m.value["min"].clone(), m.value["max"].clone()],
                Some("code") => vec![json!(0), json!(1)],
                _ => vec![json!("A")],
            };
            for v in candidates {
                let raw = m
                    .encode_width(&v, width)
                    .unwrap_or_else(|e| panic!("{}: {e}", m.key));
                assert_eq!(raw.len(), width, "{}", m.key);
                let d = m.decode(&raw);
                assert_eq!(d.value, v, "{} {v}", m.key);
                // the legacy form of the same bytes gives the bytes back
                assert_eq!(m.legacy_bytes(&d.legacy, width).unwrap(), raw, "{}", m.key);
            }
        }
    }

    #[test]
    fn encode_refuses_what_the_item_cannot_store() {
        let beep = doc_item("settings.operation_setting.general.beep_level");
        assert!(beep.encode_width(&json!(101), 1).is_err(), "above max");
        assert!(
            beep.encode_width(&json!("loud"), 1).is_err(),
            "not a number"
        );
        let agc = doc_item("settings.radio_setting.mode_ssb.agc_fast_delay");
        assert!(
            agc.encode_width(&json!(25), 1).is_err(),
            "not a multiple of the step"
        );
        assert!(
            agc.encode_width(&json!(5000), 1).is_err(),
            "does not fit the byte"
        );
        let slope = doc_item("settings.radio_setting.mode_ssb.lcut_slope");
        assert!(slope.encode_width(&json!("no such slope"), 1).is_err());
        let call = doc_item("settings.display_setting.display.my_call");
        assert!(
            call.encode_width(&json!("caf\u{e9}"), 10).is_err(),
            "not ASCII"
        );
        assert!(call
            .encode_width(&json!("TOO LONG FOR THE ITEM"), 10)
            .is_err());
        assert!(call.encode_width(&json!(5), 10).is_err(), "not text");
        assert_eq!(call.encode_width(&json!("OE1ABC"), 10).unwrap().len(), 10);
        // legacy forms
        assert!(
            call.legacy_bytes(&json!({"hex": "00"}), 10).is_err(),
            "wrong length"
        );
        assert!(call.legacy_bytes(&json!({"nope": 1}), 10).is_err());
        assert_eq!(call.legacy_bytes(&json!("AB"), 4).unwrap(), b"AB\0\0");
        assert!(beep.legacy_bytes(&json!(300), 1).is_err());
        assert_eq!(beep.legacy_bytes(&json!(7), 2).unwrap(), vec![0, 7]);
        // a signed byte
        let gain = doc_item("settings.radio_setting.mode_ssb.af_treble_gain");
        assert_eq!(gain.encode_width(&json!(-10), 1).unwrap(), vec![0xF6]);
        assert!(
            gain.encode_width(&json!(-10), 2).is_err(),
            "a signed byte is one byte"
        );
        // an item without a value type
        let untyped = item(Encoding::BigEndian, 1, 0, json!({}));
        assert!(untyped.encode_width(&json!(1), 1).is_err());
    }

    #[test]
    fn encode_inverts_remap_and_encodes_masked_items() {
        let mut it = item(Encoding::BigEndian, 2, 1, json!({"type": "code"}));
        it.remap = Some(leak(json!({"3": 10})).as_object().unwrap());
        // decode: stored 3 -> remap 10 -> 10 * 2 + 1 = 21
        assert_eq!(it.encode_width(&json!(21), 1).unwrap(), vec![3]);
        assert_eq!(it.encode_width(&json!(9), 1).unwrap(), vec![4]);
        // stored 3 never decodes to 7 (it is remapped to 10), so 7 has no stored form
        assert!(it.encode_width(&json!(7), 1).is_err());
        let mut masked = item(Encoding::BigEndian, 1, 0, json!({"type": "code"}));
        masked.cells = vec![Cell {
            offset: 0,
            size: 1,
            mask: Some(0x0F),
            field: "",
        }];
        // a masked item is encoded into its bits (the unified encode supports it; the refusal is gone)
        assert_eq!(masked.encode_width(&json!(1), 1).unwrap(), vec![1]);
        assert!(masked.encode_width(&json!(16), 1).is_err());
        // widths beyond a u64
        assert_eq!(be_bytes(1, 10).unwrap(), vec![0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
        assert!(be_bytes(-1, 2).is_none());
        assert!(be_bytes(256, 1).is_none());
    }

    #[test]
    fn remap_replaces_a_stored_number_before_the_transform() {
        let mut it = item(Encoding::BigEndian, 2, 1, json!({"type": "code"}));
        it.remap = Some(leak(json!({"3": 10})).as_object().unwrap());
        assert_eq!(it.decode(&[3]).number, 21);
        assert_eq!(it.decode(&[4]).number, 9);
    }

    #[test]
    fn enums_codes_and_unspecified_values() {
        let en = item(
            Encoding::BigEndian,
            1,
            0,
            json!({"type": "enum", "values": [{"code": 0, "value": "OFF"}, {"code": 1, "value": "ON"}]}),
        );
        assert_eq!(en.decode(&[1]).value, json!("ON"));
        assert!(!en.decode(&[2]).shown);
        assert_eq!(en.decode(&[2]).value_or_number(), json!(2));
        let noval = item(Encoding::BigEndian, 1, 0, json!({"type": "enum"}));
        assert!(!noval.decode(&[1]).shown);
        let code = item(Encoding::BigEndian, 1, 0, json!({"type": "code"}));
        assert_eq!(code.decode(&[7]).value, json!(7));
        let other = item(Encoding::BigEndian, 1, 0, json!({"type": "unspecified"}));
        assert!(!other.decode(&[7]).shown);
        assert_eq!(other.decode(&[]).legacy, json!(0));
        let s8_empty = item(Encoding::S8, 1, 0, json!({"type": "code"}));
        assert_eq!(s8_empty.decode(&[]).value, json!(0));
    }

    #[test]
    fn text_is_shown_when_printable() {
        let t = item(Encoding::Text, 1, 0, json!({"type": "text"}));
        assert_eq!(t.decode(b"AB\0\0").value, json!("AB"));
        assert_eq!(t.decode(b"\0\0").value, json!(""));
        let bad = t.decode(&[b'A', 0x80, 0]);
        assert!(!bad.shown);
        assert_eq!(bad.legacy, json!({"hex": "418000"}));
        let real = doc_item("settings.display_setting.display.my_call");
        let n = real.rt_cells.iter().map(|c| c.1).sum::<usize>();
        let mut raw = vec![0u8; n];
        raw[..3].copy_from_slice(b"ABC");
        assert_eq!(real.decode(&raw).value, json!("ABC"));
        raw[1] = 1;
        assert_eq!(
            real.decode(&raw).legacy["hex"].as_str().unwrap().len(),
            n * 2
        );
    }

    fn one_byte_enum(raw_other: bool) -> MenuItem {
        let mut spec = json!({"type": "enum", "values": [{"code": 0, "value": "OFF"}, {"code": 3, "value": "ON"}]});
        if raw_other {
            spec["other_values"] = json!("raw");
        }
        let mut it = item(Encoding::BigEndian, 1, 0, spec);
        it.cells.truncate(1);
        it
    }

    #[test]
    fn encode_accepts_a_number_that_names_a_code() {
        for raw_other in [false, true] {
            let it = one_byte_enum(raw_other);
            for (number, name) in [(0, "OFF"), (3, "ON")] {
                let bytes = it.encode(&json!(number)).unwrap();
                assert_eq!(bytes, it.encode(&json!(name)).unwrap());
                // read-back gives the canonical name, not the number
                assert_eq!(it.decode(&bytes).value, json!(name));
            }
        }
    }

    #[test]
    fn encode_keeps_a_number_that_names_no_code() {
        let it = one_byte_enum(true);
        let b = it.encode(&json!(9)).unwrap();
        assert_eq!(b, vec![9]);
        assert_eq!(it.decode(&b).value_or_number(), json!(9));
        // a plain enum item refuses it
        assert!(one_byte_enum(false).encode(&json!(9)).is_err());
    }

    #[test]
    fn encode_still_refuses_bad_enum_input() {
        for raw_other in [false, true] {
            let it = one_byte_enum(raw_other);
            let bads = [
                json!(-1),
                json!("MAYBE"),
                json!(true),
                json!([3]),
                json!(null),
            ];
            for bad in bads {
                let e = it.encode(&bad).unwrap_err().to_string();
                assert!(e.contains(it.doc_key), "{bad}: {e}");
            }
        }
        assert!(one_byte_enum(true).encode(&json!(256)).is_err());
        assert!(one_byte_enum(false).encode(&json!(256)).is_err());
    }

    #[test]
    fn encode_inverts_decode_for_the_ft3185_menu_shapes() {
        // enums by name or number, ints with a transform, signed bytes, masked cells, text
        let en = item(
            Encoding::BigEndian,
            1,
            0,
            json!({"type": "enum", "other_values": "raw", "values": [{"code": 0, "value": "OFF"}, {"code": 3, "value": "ON"}]}),
        );
        let mut one = en.clone();
        one.cells.truncate(1);
        assert_eq!(one.encode(&json!("ON")).unwrap(), vec![3]);
        assert_eq!(one.encode(&json!(9)).unwrap(), vec![9]);
        assert!(one.encode(&json!("MAYBE")).is_err());
        assert!(one.encode(&json!(true)).is_err());
        assert!(one.encode(&json!(256)).is_err());
        assert!(one.encode(&json!(-1)).is_err());
        assert!(one.encode(&json!(1.5)).is_err());
        assert_eq!(
            one.decode(&one.encode(&json!("ON")).unwrap()).value,
            json!("ON")
        );
        // two cells = two stored bytes, big endian
        let two = item(
            Encoding::BigEndian,
            1,
            0,
            json!({"type": "int", "min": 0, "max": 65535}),
        );
        assert_eq!(two.encode(&json!(258)).unwrap(), vec![1, 2]);
        assert!(two.encode(&json!(65536)).is_err());
        // mul + add
        let scaled = item(
            Encoding::BigEndian,
            20,
            20,
            json!({"type": "int", "min": 20, "max": 400}),
        );
        assert_eq!(scaled.encode(&json!(60)).unwrap(), vec![0, 2]);
        assert!(scaled.encode(&json!(61)).is_err());
        // signed byte
        let mut s8 = item(
            Encoding::S8,
            1,
            0,
            json!({"type": "int", "min": -20, "max": 10}),
        );
        s8.cells.truncate(1);
        assert_eq!(s8.encode(&json!(-20)).unwrap(), vec![0xEC]);
        assert!(s8.encode(&json!(200)).is_err());
        // remap: the stored number whose remapped value is x
        let mut re = item(Encoding::BigEndian, 1, 0, json!({"type": "code"}));
        re.cells.truncate(1);
        re.remap = Some(leak(json!({"3": 10})).as_object().unwrap());
        assert_eq!(re.encode(&json!(10)).unwrap(), vec![3]);
        // a masked cell keeps the other bits of the byte
        let mut masked = item(
            Encoding::BigEndian,
            1,
            0,
            json!({"type": "int", "min": 0, "max": 3}),
        );
        masked.cells = vec![Cell {
            offset: 1,
            size: 1,
            mask: Some(0x0C),
            field: "",
        }];
        let raw = masked.encode(&json!(2)).unwrap();
        assert_eq!(raw, vec![0x08]);
        assert!(masked.encode(&json!(4)).is_err());
        let mut img = [0xF3, 0xF3];
        masked.scatter(&mut img, &raw).unwrap();
        assert_eq!(img, [0xF3, 0xFB]);
        assert_eq!(masked.decode(&[img[1]]).value, json!(2));
        // text, padded with zero; not printable or too long is refused; {"hex"} is the field as it is
        let mut t = item(Encoding::Text, 1, 0, json!({"type": "text"}));
        t.cells = vec![Cell {
            offset: 0,
            size: 4,
            mask: None,
            field: "",
        }];
        assert_eq!(t.encode(&json!("AB")).unwrap(), b"AB\0\0");
        assert!(t.encode(&json!("ABCDE")).is_err());
        assert!(t.encode(&json!("A\u{e9}")).is_err());
        assert!(t.encode(&json!(1)).is_err());
        assert_eq!(
            t.encode(&json!({"hex": "41800000"})).unwrap(),
            vec![0x41, 0x80, 0, 0]
        );
        assert!(t.encode(&json!({"hex": "41"})).is_err());
        // scatter: too few bytes, a cell beyond the image
        assert!(t.scatter(&mut [0u8; 8], b"AB").is_err());
        assert!(t.scatter(&mut [0u8; 2], b"ABCD").is_err());
        assert_eq!(t.stored_len(), 4);
    }

    #[test]
    fn ft3185_items_encode_what_they_decode() {
        for it in ft3185_items().unwrap() {
            if !matches!(it.value["type"].as_str(), Some("enum" | "int")) {
                continue;
            }
            let first = it.first_cell().unwrap();
            let mask = first.mask.unwrap_or(0xFF);
            for stored in [0u8, 1, 2] {
                let stored = (stored << mask.trailing_zeros()) & mask;
                let d = it.decode(&[stored]);
                let raw = it.encode(&d.value_or_number()).unwrap();
                assert_eq!(raw, vec![stored], "{}", it.key);
            }
        }
    }

    #[test]
    fn repeater_shifts_use_their_unit() {
        let i = doc_item("settings.radio_setting.mode_fm.rpt_shift_144mhz");
        assert_eq!(i.kilohertz(&[0, 12]), 12 * 50);
    }

    #[test]
    fn gather_reads_the_cells_and_zero_beyond_the_image() {
        let it = item(Encoding::BigEndian, 1, 0, json!({"type": "code"}));
        assert_eq!(it.gather(&[0, 0, 9, 0, 0, 8]), vec![9, 8]);
        assert_eq!(it.gather(&[0, 0, 9]), vec![9, 0]);
        assert_eq!(it.first_cell().unwrap().offset, 2);
        let mut none = it.clone();
        none.cells.clear();
        assert!(none.first_cell().is_err());
    }

    #[test]
    fn rt_cells_are_gathered_in_order() {
        let data: Vec<u8> = (0..20).collect();
        let g = gather_with([(2, 2), (10, 1)], |o, n| {
            data.get(o..o + n)
                .map(<[u8]>::to_vec)
                .ok_or_else(|| Error::Document("short".into()))
        })
        .unwrap();
        assert_eq!(g, vec![2, 3, 10]);
        assert!(gather_with([(19, 4)], |_, _| Err(Error::Document("x".into()))).is_err());
    }

    #[test]
    fn a_broken_dictionary_entry_is_a_spec_error() {
        assert!(ftx1_list(leak(json!({}))).is_err());
        let base = |image: Value| {
            leak(
                json!({"items": [{"key": "k", "kind": "value", "doc_key": "settings.k", "storage": {"image": image}}], "function_items": []}),
            )
        };
        let cell = json!([{"offset": 1, "size": 1}]);
        for image in [
            json!({"cells": cell}),
            json!({"encoding": "u8"}),
            json!({"encoding": "u8", "cells": [{"offset": 1}]}),
            json!({"encoding": "u8", "cells": [{"offset": 1, "size": 1, "mask": "zz"}]}),
            json!({"encoding": "u8", "cells": cell, "transform": {"mul": "x"}}),
        ] {
            assert!(ftx1_list(base(image)).is_err());
        }
        let no_storage = leak(
            json!({"items": [{"key": "k", "kind": "value", "doc_key": "settings.k"}], "function_items": []}),
        );
        assert!(ftx1_list(no_storage).is_err());
        // items that are not values, or have no document key, are skipped
        let skipped = leak(
            json!({"items": [{"key": "a", "kind": "action", "doc_key": "x"}, {"key": "b", "kind": "value"}], "function_items": []}),
        );
        assert!(ftx1_list(skipped).unwrap().is_empty());
        // FT-3185: a base that does not exist, and a missing list
        assert!(ft3185_list(leak(json!({"items": [{"key": "k", "kind": "value", "storage": {"image": {"encoding": "u8", "base": "nope", "cells": cell}}}], "other_items": [], "bases": {}}))).is_err());
        assert!(ft3185_list(leak(json!({"items": []}))).is_err());
    }
}

#[cfg(test)]
mod ex_rule_tests {
    use super::*;

    #[test]
    fn radio_key_from_radio_program_key_or_item_key() {
        let item =
            json!({"key": "k", "numbering": {"radio": "program_key", "program_key": "01-02-03"}});
        assert_eq!(radio_key(&item), "01-02-03");
        assert_eq!(
            radio_key(&json!({"key": "k", "numbering": {"radio": "sequential"}})),
            "k"
        );
        assert_eq!(radio_key(&json!({"key": "k", "radio": {"key": "r"}})), "r");
        assert_eq!(
            radio_key(&json!({"key": "k", "numbering": {"radio": "program_key"}})),
            "k"
        );
        assert_eq!(radio_key(&json!({})), "");
    }

    #[test]
    fn rules_by_value_type() {
        let int = json!({"radio": {"cat_width": 3}, "value": {"type": "int", "min": -9, "max": 9}});
        let rule = ex_value_rule(&int).unwrap();
        assert_eq!(
            rule,
            ExValueRule::Int {
                min: -9,
                max: 9,
                width: 3
            }
        );
        for ok in ["+00", "+05", "-09", "+09"] {
            assert!(rule.accepts(ok.as_bytes()), "{ok}");
        }
        for bad in [
            "",
            "+",
            "-",
            "5",
            "005",
            "+10",
            "-0",
            "-00",
            "+0 ",
            "++5",
            "+-5",
            "+5a",
            "99999999999999999999",
            "-99999999999999999999",
        ] {
            assert!(!rule.accepts(bad.as_bytes()), "{bad}");
        }
        let code = json!({"digits": 2, "value": {"type": "code", "min": 0, "max": 31}});
        let rule = ex_value_rule(&code).unwrap();
        assert!(rule.accepts(b"00") && rule.accepts(b"31"));
        assert!(
            !rule.accepts(b"32")
                && !rule.accepts(b"+1")
                && !rule.accepts(b"1")
                && !rule.accepts(b"-1")
        );
        let en = json!({"radio": {"cat_width": 2}, "value": {"type": "enum", "values": [{"code": 0}, {"code": 7}]}});
        let rule = ex_value_rule(&en).unwrap();
        assert!(rule.accepts(b"00") && rule.accepts(b"07"));
        for bad in [
            "",
            "7",
            "007",
            "01",
            "+7",
            "-0",
            "0x",
            "99999999999999999999",
        ] {
            assert!(!rule.accepts(bad.as_bytes()), "{bad}");
        }
        let text = json!({"value": {"type": "text", "chars": 4, "charset": "printable-ascii"}});
        let rule = ex_value_rule(&text).unwrap();
        assert_eq!(rule, ExValueRule::Text { width: 4 });
        for ok in [&b"ab"[..], b"abcd", b"\0\0\0\0", b"a\0", b"~", b""] {
            assert!(rule.accepts(ok), "{ok:?}");
        }
        for bad in [
            &b"abcde"[..],
            b"a;b",
            b"\0a",
            b"a\0b",
            b"\x7f",
            b"\x1f",
            b"\xe9",
            b"\0\0\0\0\0",
        ] {
            assert!(!rule.accepts(bad), "{bad:?}");
        }
    }

    #[test]
    fn items_that_cannot_be_validated_have_no_rule() {
        let none = [
            json!({"radio": {"cat_width": 2}}),
            json!({"radio": {"cat_width": 2}, "value": "x"}),
            json!({"value": {"type": "int", "min": 0, "max": 9}}),
            json!({"radio": {"cat_width": 0}, "value": {"type": "int", "min": 0, "max": 9}}),
            json!({"radio": {"cat_width": "2"}, "value": {"type": "int", "min": 0, "max": 9}}),
            json!({"radio": {"cat_width": 2}, "value": {"type": "int", "min": 0}}),
            json!({"radio": {"cat_width": 2}, "value": {"type": "int", "min": "0", "max": 9}}),
            json!({"radio": {"cat_width": 2}, "value": {"type": "enum", "values": [{"code": "A"}]}}),
            json!({"radio": {"cat_width": 2}, "value": {"type": "enum"}}),
            json!({"radio": {"cat_width": 2}, "value": {"type": "enum", "values": 3}}),
            json!({"radio": {"cat_width": 4}, "value": {"type": "text", "charset": "utf-8"}}),
            json!({"radio": {"cat_width": 4}, "value": {"type": "unspecified"}}),
            json!({"value": {"type": "text", "charset": "printable-ascii"}}),
        ];
        for item in &none {
            assert_eq!(ex_value_rule(item), None, "{item}");
        }
    }

    #[test]
    fn rules_of_a_menu_by_radio_key() {
        let item = |key: &str, max: i64| json!({"key": key, "radio": {"cat_width": 1}, "value": {"type": "int", "min": 0, "max": max}});
        let menu = json!({"items": [item("a", 1), item("b", 1)], "vendor_items": [item("b", 2), item("c", 3)]});
        let rules = ex_value_rules(&menu);
        assert_eq!(rules.len(), 3);
        assert!(rules["a"].is_some() && rules["c"].is_some());
        assert_eq!(rules["b"], None, "a key that names two items has no rule");
        assert!(ex_value_rules(&json!({})).is_empty());
        // the shipped menu: every EX key the gate writes has a rule
        let shipped = ex_value_rules(&spec().unwrap().menu_ftx1);
        assert!(shipped["01-01-01"].is_some());
    }

    #[test]
    fn ex_answers_decode_by_the_rule_of_their_item() {
        let int = json!({"key": "a", "radio": {"cat_width": 3}, "value": {"type": "int", "min": -20, "max": 10}});
        assert_eq!(ex_decode(&int, b"+05"), Some(json!(5)));
        assert_eq!(ex_decode(&int, b"-20"), Some(json!(-20)));
        assert_eq!(ex_decode(&int, b"5"), None, "not the canonical form");
        let en = json!({"key": "b", "radio": {"cat_width": 1},
            "value": {"type": "enum", "values": [{"code": 0, "value": "1275 Hz"}, {"code": 1, "value": "2125 Hz"}]}});
        assert_eq!(ex_decode(&en, b"1"), Some(json!("2125 Hz")));
        assert_eq!(ex_decode(&en, b"2"), None);
        let text = json!({"key": "c", "value": {"type": "text", "chars": 4, "charset": "printable-ascii"}});
        assert_eq!(ex_decode(&text, b"AB\0\0"), Some(json!("AB")));
        assert_eq!(ex_decode(&json!({"key": "d"}), b"1"), None);
    }

    #[test]
    fn a_setting_path_finds_its_ex_item() {
        let (item, key) = ftx1_ex_item("radio_setting.mode_ssb.af_treble_gain")
            .unwrap()
            .unwrap();
        assert_eq!(key, "01-01-01");
        assert_eq!(ex_decode(item, b"+00"), Some(json!(0)));
        assert!(ftx1_ex_item("radio_setting.nothing").unwrap().is_none());
    }
}
