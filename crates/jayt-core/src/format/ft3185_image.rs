//! Format `ft3185_image`: the 6,356-byte FT-3185 radio image, shared by the clone stream (`ft3185_wire`) and the RT
//! Systems document (`ft3185_rt`, which embeds it). This module turns an image into the radio document of the FT-3185
//! (`radio.schema.json`, `radio` = `FT-3185`): channels and PMS slots, HOME, VFO, PMG, the weather names, the settings
//! of the set-mode block, `other` (header region, backup byte, extra flags), the runs of unused slots and the listing
//! of the undecoded ranges. Offsets, masks, enums and BCD come from `fields.json` through [`super::walker`]; the
//! settings come from the storage and value rules of `menu_ft3185.json`; the derived `tx_hz` follows rule
//! `tx_derivation.params.ft3185`.
//!
//! Rules that live in code (each named where it is used): the slot label of a PMS slot (`L0`, `U0` ... `L9`, `U9`),
//! the raw-text rules for names, DTMF memories and the function list (what a rule cannot express stays `{"hex": ...}` or
//! `{"raw_enable_menus": [...]}` so that the bytes can be rebuilt), and the record `split` key (an odd direction code
//! means a split channel whose offset word is the transmit frequency).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value};

use super::walker::{self, At};
use crate::detect::Detected;
use crate::document::{Decoded, Parsed};
use crate::error::{Error, Result};
use crate::menu::{self, MenuItem};
use crate::spec::{spec, Region};

pub(crate) const FORMAT: &str = "ft3185_image";
const LAYOUT: &str = "image";
pub(crate) const CHANNEL: &str = "ft3185.channel_record";
const MEM_INFO: &str = "ft3185.mem_info";
const PMG: &str = "ft3185.pmg";
const HEADER: &str = "ft3185.header";

/// Keys of an entry that the exporter derives (the RT part of the document leaves them out of its raw trees).
pub(crate) const DERIVED_KEYS: [&str; 3] = ["split", "tx_hz", "tx_derived_by"];

/// A document or rule that the spec does not give.
pub(crate) fn spec_err(msg: impl Into<String>) -> Error {
    Error::Spec(msg.into())
}

pub(crate) fn region(key: &str) -> Result<&'static Region> {
    spec()?
        .region(&format!("{FORMAT}.{key}"))
        .ok_or_else(|| spec_err(format!("{FORMAT}.{key} is not a region")))
}

/// Offsets and counts of the image regions, read once from `fields.json`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Geo {
    pub size: usize,
    pub nmem: usize,
    pub nslot: usize,
    pub cr: usize,
    pub name: usize,
    mem_info: usize,
    limit_info: usize,
    mem_chan: usize,
    limit_chan: usize,
    mem_names: usize,
    limit_names: usize,
}

impl Geo {
    pub fn load() -> Result<Geo> {
        let s = spec()?;
        let size = s
            .format(FORMAT)
            .and_then(|f| f.layout(LAYOUT))
            .ok_or_else(|| spec_err("ft3185_image has no layout image"))?
            .size;
        let rec = |k: &str| {
            s.record(k)
                .map(|r| r.size)
                .ok_or_else(|| spec_err(format!("record {k} missing")))
        };
        let nmem = region("mem_info")?.count.unwrap_or(0);
        let npms = region("limit_info")?.count.unwrap_or(0);
        Ok(Geo {
            size,
            nmem,
            nslot: nmem + npms,
            cr: rec(CHANNEL)?,
            name: rec("ft3185.name")?,
            mem_info: region("mem_info")?.offset,
            limit_info: region("limit_info")?.offset,
            mem_chan: region("mem_chan")?.offset,
            limit_chan: region("limit_chan")?.offset,
            mem_names: region("mem_names")?.offset,
            limit_names: region("limit_names")?.offset,
        })
    }

    pub fn info_off(&self, slot: usize) -> usize {
        if slot < self.nmem {
            self.mem_info + slot
        } else {
            self.limit_info + slot - self.nmem
        }
    }

    pub fn rec_off(&self, slot: usize) -> usize {
        if slot < self.nmem {
            self.mem_chan + self.cr * slot
        } else {
            self.limit_chan + self.cr * (slot - self.nmem)
        }
    }

    pub fn name_off(&self, slot: usize) -> usize {
        if slot < self.nmem {
            self.mem_names + self.name * slot
        } else {
            self.limit_names + self.name * (slot - self.nmem)
        }
    }

    /// Slot label (rule in code, schema `slot_entry.number`): `0`..`199`, then `L0`, `U0`, ... `L9`, `U9`.
    pub fn label(&self, slot: usize) -> String {
        if slot < self.nmem {
            slot.to_string()
        } else {
            let i = slot - self.nmem;
            format!("{}{}", if i.is_multiple_of(2) { 'L' } else { 'U' }, i / 2)
        }
    }
}

/// Offset of the region `key` of the image.
pub(crate) fn off(key: &str) -> Result<usize> {
    Ok(region(key)?.offset)
}

fn unsigned(v: &Value, what: &str) -> Result<i64> {
    v.as_i64()
        .ok_or_else(|| spec_err(format!("{what} is not an integer")))
}

// ---------------------------------------------------------------------------------------------- records

/// The value of enum `key` whose name is `name`.
pub(crate) fn enum_value(key: &str, name: &str) -> Result<i64> {
    spec()?
        .enumeration(key)
        .and_then(|e| e.values.iter().find(|v| v.name == name))
        .map(|v| v.value)
        .ok_or_else(|| spec_err(format!("enum {key} has no value {name}")))
}

/// The name of value `raw` in enum `key`.
pub(crate) fn enum_name(key: &str, raw: i64) -> Option<&'static str> {
    spec()
        .ok()?
        .enumeration(key)?
        .values
        .iter()
        .find(|v| v.value == raw)
        .map(|v| v.name.as_str())
}

/// The 16-byte channel record as document keys (the dictionary's `doc_key`s). Bits no name covers appear only when
/// set. A direction code of SPLIT makes `split` true, `rpt` SIMP and the offset word the transmit frequency
/// `tx_freq_hz` (rule in code, see the module docs). A BCD field with a nibble above 9 has no document form: error.
pub(crate) fn record_values(rec: &[u8], at: At) -> Result<Map<String, Value>> {
    let mut m = Map::new();
    let raw = walker::decode_record(CHANNEL, rec, at, &mut m)?;
    if let Some(r) = raw.first() {
        return Err(Error::parse(
            r.offset,
            at.region,
            format!("{}: {} is not BCD", r.field, r.hex),
        ));
    }
    for f in walker::plans()?.fields(CHANNEL) {
        if f.kind != "decoded" {
            if let Some(k) = &f.doc_key {
                if matches!(m.get(k), Some(Value::Bool(false))) || m.get(k) == Some(&json!(0)) {
                    m.remove(k);
                }
            }
        }
    }
    let split = i64::from(rec[2] >> 4) == enum_value("ft3185.offset_dir", "SPLIT")?;
    m.insert("split".into(), split.into());
    if split {
        m.insert("rpt".into(), "SIMP".into());
        if let Some(o) = m.remove("offset_hz") {
            m.insert("tx_freq_hz".into(), o);
        }
    }
    Ok(m)
}

/// Add `tx_hz` and `tx_derived_by` (rule `tx_derivation.params.ft3185`).
pub(crate) fn with_tx(m: &mut Map<String, Value>) -> Result<()> {
    let rule = spec()?
        .normalisation_rule("tx_derivation")
        .and_then(|r| r.pointer("/params/ft3185/steps"))
        .and_then(Value::as_array)
        .ok_or_else(|| spec_err("tx_derivation.params.ft3185.steps missing"))?;
    let by = |key: &str| -> Result<String> {
        rule.iter()
            .find(|s| s["key"] == key)
            .and_then(|s| s["derived_by"].as_str())
            .map(str::to_owned)
            .ok_or_else(|| spec_err(format!("tx_derivation ft3185 step {key} missing")))
    };
    let int = |m: &Map<String, Value>, k: &str| m.get(k).and_then(Value::as_i64).unwrap_or(0);
    let freq = int(m, "freq_hz");
    let (tx, how) = if m.get("split") == Some(&Value::Bool(true)) {
        (int(m, "tx_freq_hz"), by("split")?)
    } else if m.get("rpt") == Some(&json!("-")) {
        (freq - int(m, "offset_hz"), by("offset")?)
    } else if m.get("rpt") == Some(&json!("+")) {
        (freq + int(m, "offset_hz"), by("offset")?)
    } else {
        (freq, by("simplex")?)
    };
    m.insert("tx_hz".into(), tx.into());
    m.insert("tx_derived_by".into(), how.into());
    Ok(())
}

/// `record_values` with the derived transmit keys.
pub(crate) fn record_with_tx(rec: &[u8], at: At) -> Result<Map<String, Value>> {
    let mut m = record_values(rec, at)?;
    with_tx(&mut m)?;
    Ok(m)
}

/// The flag byte of a slot (`ft3185.mem_info`).
pub(crate) struct Flags {
    pub used: bool,
    pub scan_skip: bool,
    pub show_name: bool,
    pub priority: bool,
    /// The bits no flag names.
    pub unknown: i64,
}

pub(crate) fn flags(b: u8, at: At) -> Result<Flags> {
    let mut m = Map::new();
    walker::decode_record(MEM_INFO, &[b], at, &mut m)?;
    let flag = |k: &str| m.get(k).and_then(Value::as_bool).unwrap_or(false);
    Ok(Flags {
        used: flag("used"),
        scan_skip: flag("scan_skip"),
        show_name: flag("show_name"),
        priority: flag("priority"),
        unknown: m.get("info_unknown").and_then(Value::as_i64).unwrap_or(0),
    })
}

fn printable(b: &[u8]) -> bool {
    b.iter().all(|&c| (32..127).contains(&c))
}

fn ascii(b: &[u8]) -> String {
    b.iter().map(|&c| char::from(c)).collect()
}

/// Name field of a slot (raw-text rule, `ft3185_rt_name.to_document`): eight 0xFF bytes are the empty name; six
/// printable characters, not all blanks, then FF FF are the text with trailing blanks cut; anything else stays
/// `{"hex": ...}` so that the bytes can be rebuilt.
pub(crate) fn name_doc(b8: &[u8]) -> Value {
    if b8.iter().all(|&c| c == 0xFF) {
        return Value::String(String::new());
    }
    if b8.len() == 8 && b8[6..] == [0xFF, 0xFF] && printable(&b8[..6]) {
        let text = ascii(&b8[..6]);
        let t = text.trim_end_matches(' ');
        if !t.is_empty() {
            return Value::String(t.to_owned());
        }
    }
    json!({"hex": walker::hex(b8)})
}

/// Fixed-width text of the raw trees: trailing 0xFF cut; a plain string when what is left is printable ASCII, else
/// `{"hex": whole field}`.
pub(crate) fn fixed_text(b: &[u8]) -> Value {
    let end = b.iter().rposition(|&c| c != 0xFF).map_or(0, |i| i + 1);
    if printable(&b[..end]) {
        Value::String(ascii(&b[..end]))
    } else {
        json!({"hex": walker::hex(b)})
    }
}

// ---------------------------------------------------------------------------------------------- the menu

fn menu() -> Result<&'static Value> {
    Ok(&spec()?.menu_ft3185)
}

fn list(key: &str) -> Result<&'static Vec<Value>> {
    menu()?[key]
        .as_array()
        .ok_or_else(|| spec_err(format!("menu_ft3185.json: no {key}")))
}

/// The menu items sorted by number.
fn items_by_number() -> Result<Vec<&'static Value>> {
    let mut v: Vec<&Value> = list("items")?.iter().collect();
    v.sort_by_key(|i| i["number"].as_i64().unwrap_or(0));
    Ok(v)
}

/// Keys of the 44 menu items in item order: byte i of the function list belongs to item i + 1.
pub(crate) fn function_items() -> Result<Vec<String>> {
    Ok(items_by_number()?
        .iter()
        .map(|i| i["key"].as_str().unwrap_or_default().to_owned())
        .collect())
}

/// DTMF memory text (rule `ft3185_rt_dtmf`): zero bytes are the empty memory; text padded with `-`, trailing `-`
/// cut; other bytes stay `{"hex": ...}`.
pub(crate) fn dtmf_doc(b: &[u8]) -> Value {
    if b.iter().all(|&c| c == 0) {
        return Value::String(String::new());
    }
    let end = b.iter().rposition(|&c| c != b'-').map_or(0, |i| i + 1);
    if end > 0 && printable(b) {
        Value::String(ascii(&b[..end]))
    } else {
        json!({"hex": walker::hex(b)})
    }
}

/// The 16 bytes of a DTMF memory text (inverse of [`dtmf_doc`]); `None` when the text does not fit.
pub(crate) fn dtmf_bytes(text: &str, width: usize) -> Option<Vec<u8>> {
    if text.is_empty() {
        return Some(vec![0; width]);
    }
    if text.len() > width || !text.is_ascii() {
        return None;
    }
    let mut v = text.as_bytes().to_vec();
    v.resize(width, b'-');
    Some(v)
}

/// The function list of 44 bytes (menu item i + 1 is on F slot byte i, 0 = none): `{F1..F9: item key or "-"}`, or
/// `{"raw_enable_menus": [...]}` when two items share a slot or a byte is above 9.
fn function_doc(b: &[u8]) -> Result<Value> {
    let items = function_items()?;
    let slots: Vec<u8> = b.iter().copied().filter(|&x| x != 0).collect();
    let distinct = slots
        .iter()
        .enumerate()
        .all(|(i, s)| !slots[..i].contains(s));
    if b.iter().all(|&x| x <= 9) && distinct {
        let mut out = Map::new();
        for s in 1..=9 {
            out.insert(format!("F{s}"), "-".into());
        }
        for (i, &x) in b.iter().enumerate() {
            if x != 0 {
                if let Some(k) = items.get(i) {
                    out.insert(format!("F{x}"), k.clone().into());
                }
            }
        }
        return Ok(Value::Object(out));
    }
    Ok(json!({"raw_enable_menus": b}))
}

/// The document value of a menu item stored in `img` (the item's `value` rule).
pub(crate) fn setting_value(it: &MenuItem, img: &[u8]) -> Result<Value> {
    let first = it.first_cell()?;
    let at = |o: usize, n: usize| {
        img.get(o..o + n).ok_or_else(|| {
            Error::parse(
                o,
                FORMAT,
                format!("menu item {} lies beyond the image", it.key),
            )
        })
    };
    let v = it.value;
    match v["type"].as_str().unwrap_or_default() {
        "enum" => Ok(it.decode(at(first.offset, 1)?).value_or_number()),
        "int" => Ok(it.decode(at(first.offset, 1)?).value),
        "pair" => {
            let b = at(first.offset, 2)?;
            let (lo, hi) = (unsigned(&v["min"], "min")?, unsigned(&v["max"], "max")?);
            let (a, c) = (i64::from(b[0]), i64::from(b[1]));
            if (lo..=hi).contains(&a) && (lo..=hi).contains(&c) {
                Ok(Value::String(format!("{a:02}.{c:02}")))
            } else {
                Ok(json!([a, c]))
            }
        }
        "text_list" => {
            let mut out = Vec::new();
            for c in &it.cells {
                out.push(dtmf_doc(at(c.offset, c.size)?));
            }
            Ok(Value::Array(out))
        }
        "function_list" => function_doc(at(first.offset, first.size)?),
        other => Err(spec_err(format!("menu value type {other}"))),
    }
}

/// The `settings` object of an image (menu order; `other` holds the items that are no dialog items).
pub(crate) fn settings_doc(img: &[u8]) -> Result<Map<String, Value>> {
    let mut out = Map::new();
    let mut other = Map::new();
    for it in menu::ft3185_items()? {
        if !it.other {
            if let Some(path) = it.doc_key.strip_prefix("settings.") {
                walker::set_path(&mut out, path, setting_value(it, img)?);
            }
        } else if let Some(k) = it.doc_key.strip_prefix("settings.other.") {
            other.insert(k.to_owned(), setting_value(it, img)?);
        } else if it.doc_key == "settings.function_list" {
            out.insert("function_list".into(), setting_value(it, img)?);
        }
    }
    out.insert("other".into(), Value::Object(other));
    Ok(out)
}

// ---------------------------------------------------------------------------------------------- the document

pub(crate) fn slot_entry(
    img: &[u8],
    g: &Geo,
    slot: usize,
    raw_name: bool,
) -> Result<Map<String, Value>> {
    let io = g.info_off(slot);
    let f = flags(img[io], At::new(io, "ft3185_image.mem_info"))?;
    let mut e = Map::new();
    e.insert("slot".into(), slot.into());
    e.insert("number".into(), g.label(slot).into());
    e.insert("used".into(), f.used.into());
    e.insert("scan_skip".into(), f.scan_skip.into());
    e.insert("show_name".into(), f.show_name.into());
    e.insert("priority".into(), f.priority.into());
    let nb = &img[g.name_off(slot)..g.name_off(slot) + g.name];
    e.insert(
        "name".into(),
        if raw_name {
            fixed_text(nb)
        } else {
            name_doc(nb)
        },
    );
    let ro = g.rec_off(slot);
    let key = if slot < g.nmem {
        "ft3185_image.mem_chan"
    } else {
        "ft3185_image.limit_chan"
    };
    e.extend(record_with_tx(&img[ro..ro + g.cr], At::new(ro, key))?);
    if f.unknown != 0 {
        e.insert("info_unknown".into(), f.unknown.into());
    }
    Ok(e)
}

fn home_entry(img: &[u8], g: &Geo) -> Result<Map<String, Value>> {
    let (hi, hn, h) = (off("home_info")?, off("home_name")?, off("home")?);
    let f = flags(img[hi], At::new(hi, "ft3185_image.home_info"))?;
    let mut e = Map::new();
    e.insert("index".into(), 0.into());
    e.insert("used".into(), f.used.into());
    e.insert("scan_skip".into(), f.scan_skip.into());
    e.insert("show_name".into(), f.show_name.into());
    e.insert("priority".into(), f.priority.into());
    e.insert("name".into(), name_doc(&img[hn..hn + g.name]));
    e.extend(record_with_tx(
        &img[h..h + g.cr],
        At::new(h, "ft3185_image.home"),
    )?);
    if f.unknown != 0 {
        e.insert("info_unknown".into(), f.unknown.into());
    }
    Ok(e)
}

pub(crate) fn indexed_record(rec: &[u8], index: usize, at: At) -> Result<Map<String, Value>> {
    let mut e = Map::new();
    e.insert("index".into(), index.into());
    e.extend(record_with_tx(rec, at)?);
    Ok(e)
}

/// The PMG block (`ft3185.pmg`): the `auto_scan`, `count` and `current` entries and the number of channel records.
pub(crate) fn pmg_block(rec: &[u8], at: At) -> Result<(Map<String, Value>, usize)> {
    let mut m = Map::new();
    walker::decode_record(PMG, rec, at, &mut m)?;
    let mut p = match m.remove("pmg") {
        Some(Value::Object(p)) => p,
        _ => return Err(spec_err("ft3185.pmg decodes to no pmg object")),
    };
    let n = match p.remove("channels") {
        Some(Value::Array(a)) => a.len(),
        _ => 0,
    };
    Ok((p, n))
}

/// `pmg`: auto-scan, count, current and the five channel records.
pub(crate) fn pmg_doc(img: &[u8], g: &Geo) -> Result<Value> {
    let o = off("pmg")?;
    let size = spec()?
        .record(PMG)
        .map(|r| r.size)
        .ok_or_else(|| spec_err("record ft3185.pmg missing"))?;
    let rec = img
        .get(o..o + size)
        .ok_or_else(|| Error::parse(o, "ft3185_image.pmg", "image ends inside the PMG block"))?;
    let (mut p, n) = pmg_block(rec, At::new(o, "ft3185_image.pmg"))?;
    let mut ch = Vec::new();
    for i in 0..n {
        let at = o + i * g.cr;
        ch.push(Value::Object(indexed_record(
            &img[at..at + g.cr],
            i,
            At::new(at, "ft3185_image.pmg"),
        )?));
    }
    p.insert("channels".into(), Value::Array(ch));
    Ok(Value::Object(p))
}

/// `other.extra_info`: the nine extra flag bytes.
pub(crate) fn extra_info(img: &[u8]) -> Result<Value> {
    let r = region("extra_info")?;
    let mut out = Vec::new();
    for i in 0..r.count.unwrap_or(0) {
        let f = flags(img[r.offset + i], At::new(r.offset + i, &r.key))?;
        let mut e = json!({"used": f.used, "show_name": f.show_name, "priority": f.priority, "scan_skip": f.scan_skip});
        if f.unknown != 0 {
            e["unknown"] = f.unknown.into();
        }
        out.push(e);
    }
    Ok(Value::Array(out))
}

/// `special.wx`: the ten weather-channel names (raw-text rule).
pub(crate) fn wx_doc(img: &[u8], g: &Geo) -> Result<Value> {
    let r = region("wx_names")?;
    Ok(Value::Array(
        (0..r.count.unwrap_or(0))
            .map(|i| {
                let o = r.offset + i * g.name;
                json!({"number": format!("WX-{}", i + 1), "name": fixed_text(&img[o..o + g.name])})
            })
            .collect(),
    ))
}

/// Runs of consecutive unused slots with the same 25-byte slot record (flag byte, channel record, name).
pub(crate) fn unused_runs(img: &[u8], g: &Geo) -> Vec<Value> {
    let items = (0..g.nslot).filter_map(|s| {
        let io = g.info_off(s);
        (img[io] & 1 == 0).then(|| {
            let mut rec = vec![img[io]];
            rec.extend_from_slice(&img[g.rec_off(s)..g.rec_off(s) + g.cr]);
            rec.extend_from_slice(&img[g.name_off(s)..g.name_off(s) + g.name]);
            (s, rec)
        })
    });
    walker::runs(items)
        .into_iter()
        .map(|(first, count, rec)| {
            json!({"first_slot": first, "count": count, "record_hex": walker::hex(&rec)})
        })
        .collect()
}

/// `min_zero_run` of the listing rule `ft3185_undecoded_listing`.
pub(crate) fn min_zero_run() -> Result<usize> {
    spec()?
        .normalisation_rule("ft3185_undecoded_listing")
        .and_then(|r| r.pointer("/params/min_zero_run"))
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .ok_or_else(|| spec_err("ft3185_undecoded_listing.min_zero_run missing"))
}

/// The image ranges of kind `unknown` or `zero` as (document name, start, end), in image order.
pub(crate) fn undecoded_ranges() -> Result<Vec<(String, usize, usize)>> {
    let s = spec()?;
    Ok(walker::undecoded_regions(s, FORMAT, LAYOUT, FORMAT)
        .into_iter()
        .map(|r| (walker::doc_name(r, LAYOUT), r.offset, r.offset + r.size))
        .collect())
}

/// The `unknown_hex` listing of `ranges` in `buf` (zero runs of at least `min_zero_run` bytes are zero entries).
pub(crate) fn unknown_list(buf: &[u8], ranges: &[(String, usize, usize)]) -> Result<Vec<Value>> {
    let min_zero = min_zero_run()?;
    let mut out = Vec::new();
    for (name, a, b) in ranges {
        for (o, len, zero) in walker::segment(buf, *a, *b, min_zero) {
            out.push(walker::unknown_entry(name, o, &buf[o..o + len], zero));
        }
    }
    Ok(out)
}

/// The enum of byte 59 of the image (the operating mode).
const MODE_ENUM: &str = "ft3185.operating_mode";

/// The document value of byte 59 of the image (region `ft3185_image.operating_mode`): the name of the mode in enum
/// `ft3185.operating_mode`, else the number.
pub(crate) fn operating_mode(img: &[u8]) -> Result<Value> {
    let o = off("operating_mode")?;
    let b = *img
        .get(o)
        .ok_or_else(|| Error::parse(o, "ft3185_image.operating_mode", "image ends"))?;
    Ok(enum_name(MODE_ENUM, i64::from(b)).map_or_else(|| Value::from(b), Value::from))
}

/// Byte 59 of the image from the document value `v` of `path`: a name of enum `ft3185.operating_mode` exactly, or an
/// integer 0 to 255; anything else is a document error.
pub(crate) fn operating_mode_byte(v: &Value, path: &str) -> Result<u8> {
    let e = spec()?
        .enumeration(MODE_ENUM)
        .ok_or_else(|| spec_err(format!("enum {MODE_ENUM} missing")))?;
    let code = match v {
        Value::String(s) => e
            .values
            .iter()
            .find(|x| x.name == *s)
            .and_then(|x| u8::try_from(x.value).ok()),
        Value::Number(n) => n.as_u64().and_then(|n| u8::try_from(n).ok()),
        _ => None,
    };
    code.ok_or_else(|| {
        let names: Vec<&str> = e.values.iter().map(|x| x.name.as_str()).collect();
        Error::Document(format!(
            "{path}: {v} is neither one of the operating modes ({}) nor an integer 0 to 255",
            names.join(", ")
        ))
    })
}

/// Refuse the keys that held byte 59 before it became the operating mode (`other.operating_mode`): there is no
/// migration of their values. The image and the clone stream refuse `other.backup_data` and `settings.other.arts_enable`.
pub(crate) fn refuse_old_byte59_keys(doc: &Value) -> Result<()> {
    for key in ["other.backup_data", "settings.other.arts_enable"] {
        if walker::get_path(doc, key).is_some() {
            return Err(Error::Document(format!(
                "{key} is not a key of an FT-3185 image any more: byte 59 is the operating mode, use other.operating_mode"
            )));
        }
    }
    Ok(())
}

/// The radio document of an image. `format` and `file` describe the file the image came from (the container's own
/// size and hash for a stream).
pub(crate) fn image_doc(
    img: &[u8],
    format: &str,
    file_size: usize,
    file_sha256: &str,
) -> Result<Map<String, Value>> {
    let g = Geo::load()?;
    if img.len() != g.size {
        return Err(Error::parse(
            img.len().min(g.size),
            FORMAT,
            format!("{} bytes, an image has {}", img.len(), g.size),
        ));
    }
    let mut doc = Map::new();
    doc.insert("radio".into(), "FT-3185".into());
    let hs = spec()?
        .record(HEADER)
        .map(|r| r.size)
        .ok_or_else(|| spec_err("record ft3185.header missing"))?;
    walker::decode_record(
        HEADER,
        &img[..hs],
        At::new(0, "ft3185_image.header"),
        &mut doc,
    )?;
    doc.insert(
        "source".into(),
        json!({"format": format, "file": {"size": file_size, "sha256": file_sha256}}),
    );
    let (mut channels, mut pms) = (Vec::new(), Vec::new());
    for slot in 0..g.nslot {
        if img[g.info_off(slot)] & 1 != 0 {
            let e = Value::Object(slot_entry(img, &g, slot, false)?);
            if slot < g.nmem {
                channels.push(e)
            } else {
                pms.push(e)
            }
        }
    }
    doc.insert("channels".into(), Value::Array(channels));
    doc.insert("pms".into(), Value::Array(pms));
    doc.insert("special".into(), json!({"wx": wx_doc(img, &g)?}));
    doc.insert(
        "home".into(),
        Value::Array(vec![Value::Object(home_entry(img, &g)?)]),
    );
    let (v, ro) = (off("vfo")?, off("vfo")?);
    doc.insert(
        "vfo".into(),
        Value::Array(vec![Value::Object(indexed_record(
            &img[v..v + g.cr],
            0,
            At::new(ro, "ft3185_image.vfo"),
        )?)]),
    );
    doc.insert("pmg".into(), pmg_doc(img, &g)?);
    doc.insert("settings".into(), Value::Object(settings_doc(img)?));
    let mode = operating_mode(img)?;
    let other = doc
        .entry("other")
        .or_insert_with(|| Value::Object(Map::new()));
    if let Value::Object(o) = other {
        o.insert("operating_mode".into(), mode);
        o.insert("extra_info".into(), extra_info(img)?);
    }
    walker::set_path(
        &mut doc,
        "vendor.image.unused_slot_records",
        Value::Array(unused_runs(img, &g)),
    );
    doc.insert(
        "unknown_hex".into(),
        Value::Array(unknown_list(img, &undecoded_ranges()?)?),
    );
    Ok(doc)
}

/// Parse a file detected as `ft3185_image`.
pub fn parse(detected: &Detected, bytes: &[u8]) -> Result<Parsed> {
    let doc = image_doc(bytes, FORMAT, bytes.len(), &walker::sha256_hex(bytes))?;
    let slots = |k: &str| doc[k].as_array().map_or(0, Vec::len);
    let info = json!({
        "format": FORMAT, "radio": detected.radio, "model_code": doc["model_code"],
        "file_size": bytes.len(),
        "slots_used": {"channels": slots("channels"), "pms": slots("pms")},
        "home_used": doc["home"][0]["used"],
    });
    Ok(
        Parsed::new(detected.clone(), bytes.to_vec()).with_decoded(Decoded {
            plain: Value::Object(doc),
            lossless_extra: Vec::new(),
            info,
            shifts: None,
        }),
    )
}

// ---------------------------------------------------------------------------------------------- encode (R9 import)

/// What a template file supplies to an FT-3185 import: its lossless document (the vendor-only parts), the radio image
/// it holds (the bytes the document does not list) and, for an RT document, the file itself.
pub(crate) struct Template {
    pub doc: Option<Value>,
    pub image: Option<Vec<u8>>,
    pub rt_file: Option<Vec<u8>>,
}

/// Read a template: a lossless JSON radio document, or a file of one of the three FT-3185 formats.
pub(crate) fn template_of(bytes: &[u8]) -> Result<Template> {
    if let Some(doc) = crate::yaml::sniff_document(bytes) {
        let doc: Value = doc.map_err(|e| Error::Document(format!("the template: {e}")))?;
        return Ok(Template {
            doc: Some(doc),
            image: None,
            rt_file: None,
        });
    }
    let detected = crate::detect(bytes)?;
    let doc = || {
        crate::parse(bytes)?.export(crate::ExportOptions {
            mode: crate::ExportMode::Lossless,
            country: None,
        })
    };
    match detected.format.as_str() {
        FORMAT => Ok(Template {
            doc: Some(doc()?),
            image: Some(bytes.to_vec()),
            rt_file: None,
        }),
        "ft3185_wire" => Ok(Template {
            doc: Some(doc()?),
            image: Some(super::ft3185_wire::assemble(bytes)?.image),
            rt_file: None,
        }),
        "ft3185_rt" => {
            let r = region_of("ft3185_rt", "image")?;
            Ok(Template {
                doc: Some(doc()?),
                image: bytes.get(r.offset..r.offset + r.size).map(<[u8]>::to_vec),
                rt_file: Some(bytes.to_vec()),
            })
        }
        other => Err(Error::Document(format!(
            "a {other} file cannot be the template of an FT-3185 import"
        ))),
    }
}

fn region_of(format: &str, key: &str) -> Result<&'static Region> {
    spec()?
        .region(&format!("{format}.{key}"))
        .ok_or_else(|| spec_err(format!("{format}.{key} is not a region")))
}

/// The document with the keys of `keys` it lacks filled in from the template document (merge rule of the import: the
/// template provides the vendor-only parts, `spec/README.md` "Template" and SPEC R9).
pub(crate) fn merge_template(doc: &Value, tpl: Option<&Template>, keys: &[&str]) -> Value {
    let mut merged = doc.clone();
    if let (Some(t), Some(m)) = (tpl.and_then(|t| t.doc.as_ref()), merged.as_object_mut()) {
        for key in keys {
            if walker::get_path(doc, key).is_none() {
                if let Some(v) = walker::get_path(t, key) {
                    walker::set_path(m, key, v.clone());
                }
            }
        }
    }
    merged
}

/// The target radio of a document must be the FT-3185.
pub(crate) fn check_radio(doc: &Value) -> Result<()> {
    match doc.get("radio").and_then(Value::as_str) {
        Some("FT-3185") | None => Ok(()),
        Some(r) => Err(Error::Document(format!(
            "an FT-3185 file is built from an FT-3185 document, the document is for {r}"
        ))),
    }
}

/// Keys of an `ft3185_image` document that the image holds in another place than the entries' own record
/// (the keys that make up the lossless export).
const MERGED_FROM_TEMPLATE: [&str; 1] = ["vendor.image.unused_slot_records"];

/// Import to a bare FT-3185 image (R9): [`encode`] of the document merged with the template.
pub fn import(doc: &Value, template: Option<&[u8]>) -> Result<Vec<u8>> {
    refuse_old_byte59_keys(doc)?;
    let tpl = template.map(template_of).transpose()?;
    let merged = merge_template(doc, tpl.as_ref(), &MERGED_FROM_TEMPLATE);
    encode(
        &merged,
        tpl.as_ref().and_then(|t| t.image.as_deref()),
        false,
    )
}

/// Build the file back from a parse (R8: parse -> build is byte-identical): the lossless document goes through the same
/// encoder as an import, with no template.
pub(crate) fn build(parsed: &Parsed) -> Result<Vec<u8>> {
    let d = parsed
        .decoded()
        .ok_or(Error::Unsupported("build of this format"))?;
    encode(&d.plain, None, false)
}

fn leaf_paths(m: &Map<String, Value>, prefix: &str, out: &mut BTreeSet<String>) {
    for (k, v) in m {
        let p = if prefix.is_empty() {
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        match v {
            Value::Object(o) => leaf_paths(o, &p, out),
            _ => {
                out.insert(p);
            }
        }
    }
}

/// The keys a channel entry may carry besides the record's own `doc_key`s: the slot bookkeeping of the exporter, the
/// split-channel keys and the derived values `tx_hz`/`tx_derived_by` (ignored on input, rule `tx_derivation`).
const ENTRY_EXTRA: [&str; 13] = [
    "slot",
    "number",
    "used",
    "scan_skip",
    "show_name",
    "priority",
    "name",
    "info_unknown",
    "index",
    "split",
    "tx_freq_hz",
    "tx_hz",
    "tx_derived_by",
];

/// Every key a channel entry may use: the `doc_key`s of the record, found by decoding a zero record.
pub(crate) fn entry_keys() -> Result<BTreeSet<String>> {
    let mut m = Map::new();
    let size = spec()?.record(CHANNEL).map_or(16, |r| r.size);
    walker::decode_record(CHANNEL, &vec![0u8; size], At::new(0, CHANNEL), &mut m)?;
    let mut keys = BTreeSet::new();
    leaf_paths(&m, "", &mut keys);
    Ok(keys)
}

/// The channel entry `e` as the record encoder takes it. Rule in code (inverse of `record_values`): a split channel
/// (`split: true`, or no `split` key and a `tx_freq_hz`) has the direction code SPLIT and the transmit frequency in the
/// offset word; `category` and the keys no field owns are refused.
pub(crate) fn prep_channel(e: &Value, known: &BTreeSet<String>, what: &str) -> Result<Value> {
    let Value::Object(m) = e else {
        return Err(Error::Document(format!(
            "{what}: an entry must be an object"
        )));
    };
    for (k, v) in m {
        if ENTRY_EXTRA.contains(&k.as_str()) || k == "category" {
            continue;
        }
        let known_key = known.contains(k)
            || (v.is_object() && known.iter().any(|x| x.starts_with(&format!("{k}."))));
        if !known_key {
            return Err(Error::Document(format!(
                "{what}: no field of the channel record has the key {k}"
            )));
        }
    }
    let mut out = m.clone();
    let split = match m.get("split") {
        Some(Value::Bool(b)) => *b,
        _ => m.contains_key("tx_freq_hz"),
    };
    if split {
        let tx = m
            .get("tx_freq_hz")
            .cloned()
            .ok_or_else(|| Error::Document(format!("{what}: a split channel needs tx_freq_hz")))?;
        out.insert("rpt".into(), "SPLIT".into());
        out.insert("offset_hz".into(), tx);
    }
    Ok(Value::Object(out))
}

/// Encode the 16-byte channel record of entry `e` into `rec` (the template's record, or zeros). Without a template
/// every key of kind `decoded` is required.
pub(crate) fn encode_channel(
    e: &Value,
    rec: &mut [u8],
    known: &BTreeSet<String>,
    strict: bool,
    what: &str,
) -> Result<()> {
    let e2 = prep_channel(e, known, what)?;
    if strict {
        rec.fill(0);
        for f in walker::plans()?.fields(CHANNEL) {
            if let (Some(k), "decoded") = (&f.doc_key, f.kind.as_str()) {
                if walker::get_path(&e2, k).is_none() {
                    return Err(Error::Document(format!("{what}: the entry has no key {k}")));
                }
            }
        }
    }
    walker::encode_record(CHANNEL, &e2, rec, 0, walker::EncodeOptions::KEEP)
}

/// Encode the flag byte of a slot from the entry's `used`, `scan_skip`, `show_name`, `priority` and `info_unknown`
/// (`used` defaults to true, the others to the template's bits, else false).
pub(crate) fn encode_flags(e: &Value, byte: &mut u8) -> Result<()> {
    let mut e2 = e.clone();
    if let Some(m) = e2.as_object_mut() {
        m.entry("used").or_insert(Value::Bool(true));
    }
    walker::encode_record(
        MEM_INFO,
        &e2,
        std::slice::from_mut(byte),
        0,
        walker::EncodeOptions::KEEP,
    )
}

/// The 8 bytes of a name. `raw` selects the rule of the raw trees (`fixed_text`: the characters, then 0xFF), else the
/// rule of the slot names (`name_doc`: six characters padded with blanks, then FF FF; the empty name is eight 0xFF).
/// `{"hex": ...}` is the field as it is.
pub(crate) fn name_bytes(v: &Value, raw: bool, what: &str) -> Result<[u8; 8]> {
    let bad = |m: String| Error::Document(format!("{what}: {m}"));
    if let Some(h) = v.get("hex").and_then(Value::as_str) {
        return walker::from_hex(h)
            .and_then(|b| <[u8; 8]>::try_from(b).ok())
            .ok_or_else(|| bad("{\"hex\"} must be 8 bytes of hex".into()));
    }
    let t = v
        .as_str()
        .ok_or_else(|| bad(format!("a name is text or {{\"hex\"}}, got {v}")))?;
    if !t.bytes().all(|b| (32..127).contains(&b)) {
        return Err(bad(format!(
            "{t:?} is not printable ASCII (use {{\"hex\"}})"
        )));
    }
    let mut out = [0xFFu8; 8];
    if raw {
        if t.len() > 8 {
            return Err(bad(format!("{t:?} is longer than 8 characters")));
        }
        out[..t.len()].copy_from_slice(t.as_bytes());
    } else if !t.is_empty() {
        if t.len() > 6 {
            return Err(bad(format!("{t:?} is longer than 6 characters")));
        }
        out[..6].fill(b' ');
        out[..t.len()].copy_from_slice(t.as_bytes());
    }
    Ok(out)
}

/// The slot an entry describes: its `slot`, else the position its `number` label (`7`, `L3`, `U3`) names.
pub(crate) fn entry_slot(g: &Geo, e: &Value) -> Result<usize> {
    let slot = if let Some(n) = e.get("slot").and_then(Value::as_u64) {
        n as usize
    } else if let Some(label) = e.get("number").and_then(Value::as_str) {
        (0..g.nslot)
            .find(|&s| g.label(s) == label)
            .ok_or_else(|| Error::Document(format!("no slot is labelled {label:?}")))?
    } else {
        return Err(Error::Document("an entry needs a slot or a number".into()));
    };
    if slot >= g.nslot {
        return Err(Error::Document(format!(
            "slot {slot} is outside 0..{}",
            g.nslot
        )));
    }
    Ok(slot)
}

/// Store the document value `v` of the menu item `it` into `img` (inverse of [`setting_value`]).
pub(crate) fn store_setting(it: &MenuItem, v: &Value, img: &mut [u8]) -> Result<()> {
    let bad = |what: String| Error::Document(format!("{}: {what}", it.doc_key));
    let first = it.first_cell()?;
    let put = |img: &mut [u8], at: usize, b: &[u8]| -> Result<()> {
        img.get_mut(at..at + b.len())
            .ok_or_else(|| bad("lies beyond the image".into()))?
            .copy_from_slice(b);
        Ok(())
    };
    match it.value["type"].as_str().unwrap_or_default() {
        "enum" | "int" => it.scatter(img, &it.encode(v)?),
        "pair" => {
            let two: Vec<i64> = match v {
                Value::String(s) => s
                    .split('.')
                    .map(|p| p.parse::<i64>().ok())
                    .collect::<Option<_>>()
                    .ok_or_else(|| bad(format!("{s:?} is not two numbers joined with a dot")))?,
                Value::Array(a) => a
                    .iter()
                    .map(Value::as_i64)
                    .collect::<Option<_>>()
                    .ok_or_else(|| bad("a pair is two integers".into()))?,
                other => return Err(bad(format!("expected a pair, got {other}"))),
            };
            let b: Vec<u8> = two
                .iter()
                .map(|&n| u8::try_from(n).ok())
                .collect::<Option<_>>()
                .filter(|b: &Vec<u8>| b.len() == 2)
                .ok_or_else(|| bad("a pair is two numbers of one byte".into()))?;
            put(img, first.offset, &b)
        }
        "text_list" => {
            let list = v
                .as_array()
                .filter(|a| a.len() == it.cells.len())
                .ok_or_else(|| bad(format!("expected a list of {} texts", it.cells.len())))?;
            for (c, t) in it.cells.iter().zip(list) {
                let b = match t.get("hex").and_then(Value::as_str) {
                    Some(h) => walker::from_hex(h).filter(|b| b.len() == c.size),
                    None => t.as_str().and_then(|s| dtmf_bytes(s, c.size)),
                }
                .ok_or_else(|| bad(format!("{t} does not fit a memory of {} bytes", c.size)))?;
                put(img, c.offset, &b)?;
            }
            Ok(())
        }
        "function_list" => put(img, first.offset, &function_bytes(v, first.size)?),
        other => Err(spec_err(format!("menu value type {other}"))),
    }
}

/// The bytes of the function list (inverse of [`function_doc`]).
fn function_bytes(v: &Value, size: usize) -> Result<Vec<u8>> {
    let bad = |m: String| Error::Document(format!("settings.function_list: {m}"));
    if let Some(raw) = v.get("raw_enable_menus") {
        return raw
            .as_array()
            .filter(|a| a.len() == size)
            .and_then(|a| {
                a.iter()
                    .map(|x| x.as_u64().and_then(|n| u8::try_from(n).ok()))
                    .collect::<Option<Vec<u8>>>()
            })
            .ok_or_else(|| bad(format!("raw_enable_menus is {size} byte values")));
    }
    let obj = v
        .as_object()
        .ok_or_else(|| bad("expected {F1..F9} or raw_enable_menus".into()))?;
    let items = function_items()?;
    let mut b = vec![0u8; size];
    for (k, item) in obj {
        let slot = k
            .strip_prefix('F')
            .and_then(|n| n.parse::<u8>().ok())
            .filter(|n| (1..=9).contains(n))
            .ok_or_else(|| bad(format!("{k} is not one of F1..F9")))?;
        let item = item
            .as_str()
            .ok_or_else(|| bad(format!("{k} must name a menu item or -")))?;
        if item == "-" {
            continue;
        }
        let i = items
            .iter()
            .position(|x| x == item)
            .ok_or_else(|| bad(format!("{item:?} is no menu item")))?;
        *b.get_mut(i)
            .ok_or_else(|| bad("the list is shorter than the menu".into()))? = slot;
    }
    Ok(b)
}

/// Build the radio image of a document (R9 import): the inverse of [`image_doc`]. `base` is the image of the template,
/// if one was given. `raw_names`: the names of the slots and HOME follow the rule of the raw trees (`fixed_text`), as in
/// the image an RT document embeds.
///
/// Rules (each the inverse of a rule of the exporter, or a merge rule named here):
///
/// * the image starts as the template image, else as zeros; `unknown_hex` entries are written at their `offset`;
/// * header, set-mode items, DTMF memories and the operating mode (byte 59) are stored from `model_code`,
///   `other.header`, `settings` and `other.operating_mode`; a key the document lacks keeps the template's bytes (zero
///   without one);
/// * a listed channel (`channels`, `pms`) is encoded into its slot; without a template every key of the record is
///   required, an unknown key is a document error, `tx_hz` and `tx_derived_by` are ignored;
/// * a slot with no entry takes its 25 bytes (flag byte, record, name) from `vendor.image.unused_slot_records`, else
///   the template's bytes with the used bit cleared, else a record of zeros with an empty name;
/// * HOME, VFO, the PMG block, `special.wx` and `other.extra_info` are encoded where the document has them.
pub(crate) fn encode(doc: &Value, base: Option<&[u8]>, raw_names: bool) -> Result<Vec<u8>> {
    check_radio(doc)?;
    let g = Geo::load()?;
    let mut image = match base {
        Some(b) if b.len() == g.size => b.to_vec(),
        Some(b) => {
            return Err(Error::Document(format!(
                "the template image has {} bytes, an image has {}",
                b.len(),
                g.size
            )))
        }
        None => vec![0u8; g.size],
    };
    let strict = base.is_none();
    let known = entry_keys()?;
    walker::apply_unknown_hex(&mut image, doc.get("unknown_hex"), 0)?;

    // header
    let hs = spec()?.record(HEADER).map_or(7, |r| r.size);
    walker::encode_record(
        HEADER,
        doc,
        &mut image[..hs],
        0,
        walker::EncodeOptions::KEEP,
    )?;

    // settings, DTMF memories, function list
    for it in menu::ft3185_items()? {
        if let Some(v) = walker::get_path(doc, it.doc_key) {
            store_setting(it, v, &mut image)?;
        }
    }
    // byte 59: the operating mode, one whole byte; only `other.operating_mode` writes it, a missing key keeps the
    // template's byte (zero, VFO, without one)
    if let Some(v) = walker::get_path(doc, "other.operating_mode") {
        image[off("operating_mode")?] = operating_mode_byte(v, "other.operating_mode")?;
    }

    // VFO, HOME, PMG
    let vfo = off("vfo")?;
    let list_entry = |key: &str| -> Result<Option<&Value>> {
        match doc.get(key) {
            None => Ok(None),
            Some(Value::Array(a)) => Ok(a.first()),
            Some(_) => Err(Error::Document(format!("{key} must be a list"))),
        }
    };
    if let Some(e) = list_entry("vfo")? {
        encode_channel(e, &mut image[vfo..vfo + g.cr], &known, strict, "vfo")?;
    }
    if let Some(e) = list_entry("home")? {
        let (ho, hn, hi) = (off("home")?, off("home_name")?, off("home_info")?);
        encode_channel(e, &mut image[ho..ho + g.cr], &known, strict, "home")?;
        encode_flags(e, &mut image[hi])?;
        if let Some(n) = e.get("name") {
            image[hn..hn + g.name].copy_from_slice(&name_bytes(n, raw_names, "home name")?);
        }
    }
    if let Some(p) = doc.get("pmg") {
        let po = off("pmg")?;
        let psize = spec()?.record(PMG).map_or(83, |r| r.size);
        let mut p2 = p.clone();
        if let Some(Value::Array(ch)) = p2.get_mut("channels") {
            for (i, c) in ch.iter_mut().enumerate() {
                *c = prep_channel(c, &known, &format!("pmg.channels[{i}]"))?;
            }
        }
        let wrap = json!({ "pmg": p2 });
        walker::encode_record(
            PMG,
            &wrap,
            &mut image[po..po + psize],
            0,
            walker::EncodeOptions::KEEP,
        )?;
    }

    // slots
    let mut entries: BTreeMap<usize, &Value> = BTreeMap::new();
    for key in ["channels", "pms"] {
        match doc.get(key) {
            None => {}
            Some(Value::Array(list)) => {
                for e in list {
                    let slot = entry_slot(&g, e)?;
                    if (key == "channels") != (slot < g.nmem) {
                        return Err(Error::Document(format!(
                            "slot {slot} does not belong to {key}"
                        )));
                    }
                    if entries.insert(slot, e).is_some() {
                        return Err(Error::Document(format!("slot {slot} is listed twice")));
                    }
                }
            }
            Some(_) => return Err(Error::Document(format!("{key} must be a list"))),
        }
    }
    let mut unused: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
    if let Some(runs) = walker::get_path(doc, "vendor.image.unused_slot_records") {
        for r in runs.as_array().map_or(&[][..], Vec::as_slice) {
            let first = r.get("first_slot").and_then(Value::as_u64);
            let count = r.get("count").and_then(Value::as_u64);
            let rec = r
                .get("record_hex")
                .and_then(Value::as_str)
                .and_then(walker::from_hex)
                .filter(|b| b.len() == 1 + g.cr + g.name);
            let (Some(first), Some(count), Some(rec)) = (first, count, rec) else {
                return Err(Error::Document(
                    "unused_slot_records: each run needs first_slot, count and a record_hex of 25 bytes"
                        .into(),
                ));
            };
            for slot in first as usize..(first + count) as usize {
                if slot >= g.nslot {
                    return Err(Error::Document(format!(
                        "unused_slot_records: slot {slot} is outside 0..{}",
                        g.nslot
                    )));
                }
                unused.insert(slot, rec.clone());
            }
        }
    }
    for slot in 0..g.nslot {
        let (io, ro, no) = (g.info_off(slot), g.rec_off(slot), g.name_off(slot));
        if let Some(e) = entries.get(&slot) {
            let what = format!("slot {slot}");
            encode_flags(e, &mut image[io])?;
            encode_channel(e, &mut image[ro..ro + g.cr], &known, strict, &what)?;
            match e.get("name") {
                Some(n) => {
                    image[no..no + g.name].copy_from_slice(&name_bytes(n, raw_names, &what)?)
                }
                None if strict => {
                    return Err(Error::Document(format!("{what}: the entry has no name")))
                }
                None => {}
            }
        } else if let Some(rec) = unused.get(&slot) {
            image[io] = rec[0];
            image[ro..ro + g.cr].copy_from_slice(&rec[1..1 + g.cr]);
            image[no..no + g.name].copy_from_slice(&rec[1 + g.cr..]);
        } else if base.is_some() {
            image[io] &= !1;
        } else {
            image[io] = 0;
            image[ro..ro + g.cr].fill(0);
            image[no..no + g.name].fill(0xFF);
        }
    }

    // extra info, weather names
    if let Some(list) = walker::get_path(doc, "other.extra_info") {
        let r = region("extra_info")?;
        let list = list
            .as_array()
            .filter(|a| a.len() == r.count.unwrap_or(0))
            .ok_or_else(|| {
                Error::Document(format!(
                    "other.extra_info must be a list of {} entries",
                    r.count.unwrap_or(0)
                ))
            })?;
        for (i, e) in list.iter().enumerate() {
            let mut e2 = e.clone();
            if let Some(m) = e2.as_object_mut() {
                m.entry("used").or_insert(Value::Bool(false));
                // `unknown` is the high nibble of the byte (the field's document key is `info_unknown`)
                if let Some(u) = m.remove("unknown") {
                    m.insert("info_unknown".into(), u);
                }
            }
            encode_flags(&e2, &mut image[r.offset + i])?;
        }
    }
    if let Some(wx) = walker::get_path(doc, "special.wx") {
        let r = region("wx_names")?;
        let list = wx
            .as_array()
            .filter(|a| a.len() == r.count.unwrap_or(0))
            .ok_or_else(|| {
                Error::Document(format!(
                    "special.wx must be a list of {} entries",
                    r.count.unwrap_or(0)
                ))
            })?;
        for (i, e) in list.iter().enumerate() {
            let n = e
                .get("name")
                .ok_or_else(|| Error::Document(format!("special.wx[{i}] has no name")))?;
            let o = r.offset + i * g.name;
            image[o..o + g.name].copy_from_slice(&name_bytes(
                n,
                true,
                &format!("special.wx[{i}]"),
            )?);
        }
    }
    Ok(image)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn the_template_keys_are_the_ones_the_spec_lists() {
        assert_eq!(
            MERGED_FROM_TEMPLATE.to_vec(),
            crate::format::spec_template_keys("ft3185_image")
        );
    }

    pub(crate) fn detected() -> Detected {
        Detected {
            format: FORMAT.into(),
            layout: LAYOUT.into(),
            radio: "FT-3185".into(),
            size: 6356,
            image_state: None,
            sd_kind: None,
            notes: vec![],
        }
    }

    /// A made-up image: model code, every slot unused with blank names.
    pub(crate) fn blank() -> Vec<u8> {
        let mut img = vec![0u8; 6356];
        img[..6].copy_from_slice(b"AH087N");
        let g = Geo::load().unwrap();
        for s in 0..g.nslot {
            img[g.name_off(s)..g.name_off(s) + 8].fill(0xFF);
        }
        img
    }

    pub(crate) fn put_channel(img: &mut [u8], slot: usize, freq: u32, name: &[u8; 8]) {
        let g = Geo::load().unwrap();
        let bcd = |v: u32| {
            let d = format!("{:08}", v / 10);
            let mut b = [0u8; 4];
            for (i, o) in b.iter_mut().enumerate() {
                let j = 6 - 2 * i;
                *o = u8::from_str_radix(&d[j..j + 2], 16).unwrap();
            }
            b
        };
        let r = g.rec_off(slot);
        img[r + 4..r + 8].copy_from_slice(&bcd(freq));
        img[r + 8..r + 12].copy_from_slice(&bcd(600_000));
        img[g.name_off(slot)..g.name_off(slot) + 8].copy_from_slice(name);
        img[g.info_off(slot)] = 1;
    }

    #[test]
    fn labels_and_geometry_come_from_the_spec() {
        let g = Geo::load().unwrap();
        assert_eq!(
            (g.nmem, g.nslot, g.cr, g.name, g.size),
            (200, 220, 16, 8, 6356)
        );
        assert_eq!(g.label(0), "0");
        assert_eq!(g.label(199), "199");
        assert_eq!(g.label(200), "L0");
        assert_eq!(g.label(201), "U0");
        assert_eq!(g.label(219), "U9");
        assert_eq!(g.info_off(200), 680);
        assert_eq!(g.rec_off(200), 3909);
        assert_eq!(g.name_off(200), 5996);
    }

    #[test]
    fn name_rules() {
        assert_eq!(name_doc(&[0xFF; 8]), json!(""));
        assert_eq!(name_doc(b"CALL1 \xff\xff"), json!("CALL1"));
        assert_eq!(
            name_doc(b"AB\xff\xff\xff\xff\xff\xff"),
            json!({"hex": "4142ffffffffffff"})
        );
        assert_eq!(
            name_doc(b"      \xff\xff"),
            json!({"hex": "202020202020ffff"})
        );
        assert_eq!(name_doc(b" A B  \xff\xff"), json!(" A B"));
        assert_eq!(fixed_text(b"WX 1    "), json!("WX 1    "));
        assert_eq!(fixed_text(&[0xFF; 8]), json!(""));
        assert_eq!(
            fixed_text(b"AB\x01\xff\xff\xff\xff\xff"),
            json!({"hex": "414201ffffffffff"})
        );
    }

    #[test]
    fn dtmf_rules() {
        assert_eq!(dtmf_doc(&[0; 16]), json!(""));
        assert_eq!(dtmf_doc(b"12A*#-----------"), json!("12A*#"));
        assert_eq!(
            dtmf_doc(&[b'-'; 16]),
            json!({"hex": "2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d"})
        );
        assert_eq!(dtmf_bytes("", 16), Some(vec![0; 16]));
        assert_eq!(dtmf_bytes("12", 4), Some(b"12--".to_vec()));
        assert_eq!(dtmf_bytes("12345", 4), None);
        assert_eq!(dtmf_bytes("é", 4), None);
    }

    #[test]
    fn function_list_forms() {
        let mut b = vec![0u8; 44];
        b[2] = 1;
        let v = function_doc(&b).unwrap();
        assert_eq!(v["F1"], json!(function_items().unwrap()[2]));
        assert_eq!(v["F2"], json!("-"));
        b[3] = 1; // two items on slot 1
        assert!(function_doc(&b).unwrap().get("raw_enable_menus").is_some());
        b[3] = 10; // above F9
        assert!(function_doc(&b).unwrap().get("raw_enable_menus").is_some());
    }

    #[test]
    fn an_image_exports_its_channels_and_settings() {
        let mut img = blank();
        put_channel(&mut img, 3, 145_500_000, b"CALL1 \xff\xff");
        put_channel(&mut img, 201, 146_000_000, b"U0    \xff\xff");
        let p = parse(&detected(), &img).unwrap();
        let d = p.decoded().unwrap();
        let doc = &d.plain;
        assert_eq!(doc["channels"][0]["slot"], json!(3));
        assert_eq!(doc["channels"][0]["freq_hz"], json!(145_500_000));
        assert_eq!(doc["channels"][0]["tx_derived_by"], json!("simplex"));
        assert_eq!(doc["pms"][0]["number"], json!("U0"));
        assert_eq!(doc["settings"]["apo"], json!("OFF"));
        assert_eq!(doc["special"]["wx"].as_array().unwrap().len(), 10);
        assert_eq!(d.info["slots_used"], json!({"channels": 1, "pms": 1}));
        assert_eq!(
            doc["vendor"]["image"]["unused_slot_records"][0]["first_slot"],
            json!(0)
        );
    }

    #[test]
    fn split_odd_direction_moves_the_word_to_the_transmit_frequency() {
        let mut img = blank();
        put_channel(&mut img, 0, 145_500_000, b"S     \xff\xff");
        let g = Geo::load().unwrap();
        img[g.rec_off(0) + 2] = 0x30;
        let doc = image_doc(&img, FORMAT, 6356, "x").unwrap();
        let c = &doc["channels"][0];
        assert_eq!(c["split"], json!(true));
        assert_eq!(c["rpt"], json!("SIMP"));
        assert_eq!(c["tx_freq_hz"], json!(600_000));
        assert_eq!(c["tx_derived_by"], json!("split"));
        assert!(c.get("offset_hz").is_none());
    }

    #[test]
    fn non_bcd_frequencies_and_wrong_sizes_are_errors_with_an_offset() {
        let mut img = blank();
        let g = Geo::load().unwrap();
        put_channel(&mut img, 0, 145_500_000, b"X     \xff\xff");
        img[g.rec_off(0) + 4] = 0xAB;
        let e = image_doc(&img, FORMAT, 6356, "x").unwrap_err();
        assert_eq!(e.location().unwrap().offset, g.rec_off(0) + 4);
        assert!(image_doc(&img[..100], FORMAT, 100, "x").is_err());
    }

    #[test]
    fn unknown_bits_are_listed_and_zero_ranges_hashed() {
        let mut img = blank();
        let g = Geo::load().unwrap();
        put_channel(&mut img, 0, 145_500_000, b"U     \xff\xff");
        img[g.rec_off(0)] |= 0x11; // unknown_0, unknown_4
        img[g.info_off(0)] |= 0x90;
        img[9] = 7; // header reserved
        let doc = image_doc(&img, FORMAT, 6356, "x").unwrap();
        let c = &doc["channels"][0];
        assert_eq!(
            (c["unknown_0"].clone(), c["unknown_4"].clone()),
            (json!(true), json!(true))
        );
        assert_eq!(c["info_unknown"], json!(9));
        let u = doc["unknown_hex"].as_array().unwrap();
        assert_eq!(u[0]["name"], json!("image:header-reserved"));
        assert!(u[0]["unknown_hex"].is_string());
        assert_eq!(u[1]["zero"], json!(true));
    }

    #[test]
    fn short_menu_cells_are_errors_not_panics() {
        let it = &menu::ft3185_items().unwrap()[0];
        assert!(setting_value(it, &[0u8; 10]).is_err());
    }

    fn doc_of(img: &[u8]) -> Value {
        Value::Object(image_doc(img, FORMAT, 6356, "x").unwrap())
    }

    fn used_image() -> Vec<u8> {
        let mut img = blank();
        put_channel(&mut img, 3, 145_500_000, b"CALL1 \xff\xff");
        put_channel(&mut img, 201, 146_000_000, b"U0    \xff\xff");
        img
    }

    #[test]
    fn the_unnamed_bits_of_the_extra_flag_bytes_survive_export_and_import() {
        let mut img = used_image();
        let o = region("extra_info").unwrap().offset;
        img[o + 2] = 0xAF;
        img[o + 3] = 0x90;
        let doc = doc_of(&img);
        let list = &doc["other"]["extra_info"];
        assert_eq!(list[2]["unknown"], json!(10));
        assert_eq!(list[3]["unknown"], json!(9));
        assert!(list[0].get("unknown").is_none());
        assert_eq!(encode(&doc, None, false).unwrap(), img);
        assert_eq!(encode(&doc, Some(&img), false).unwrap(), img);
    }

    #[test]
    fn a_decoded_image_encodes_to_itself() {
        let img = used_image();
        assert_eq!(encode(&doc_of(&img), None, false).unwrap(), img);
        // with the image as the template, too, and via the public import
        assert_eq!(encode(&doc_of(&img), Some(&img), false).unwrap(), img);
        assert_eq!(import(&doc_of(&img), Some(&img)).unwrap(), img);
        assert_eq!(import(&doc_of(&img), None).unwrap(), img);
        assert_eq!(
            import(
                &doc_of(&img),
                Some(&serde_json::to_vec(&doc_of(&img)).unwrap())
            )
            .unwrap(),
            img
        );
    }

    #[test]
    fn a_split_channel_goes_through_the_offset_word() {
        let mut img = blank();
        put_channel(&mut img, 0, 145_500_000, b"S     \xff\xff");
        let g = Geo::load().unwrap();
        img[g.rec_off(0) + 2] = 0x30;
        assert_eq!(encode(&doc_of(&img), None, false).unwrap(), img);
        // a split without its transmit frequency is refused
        let mut doc = doc_of(&img);
        doc["channels"][0]
            .as_object_mut()
            .unwrap()
            .remove("tx_freq_hz");
        assert!(encode(&doc, None, false).is_err());
    }

    #[test]
    fn name_bytes_follow_the_two_rules() {
        let n = |v: Value, raw| name_bytes(&v, raw, "t");
        assert_eq!(n(json!(""), false).unwrap(), [0xFF; 8]);
        assert_eq!(n(json!("AB"), false).unwrap(), *b"AB    \xff\xff");
        assert_eq!(
            n(json!("AB"), true).unwrap(),
            *b"AB\xff\xff\xff\xff\xff\xff"
        );
        assert_eq!(n(json!("12345678"), true).unwrap(), *b"12345678");
        assert!(n(json!("1234567"), false).is_err());
        assert!(n(json!("123456789"), true).is_err());
        assert!(n(json!("\u{e9}"), false).is_err());
        assert!(n(json!(5), false).is_err());
        assert_eq!(
            n(json!({"hex": "202020202020ffff"}), false).unwrap(),
            *b"      \xff\xff"
        );
        assert!(n(json!({"hex": "20"}), false).is_err());
    }

    #[test]
    fn settings_are_stored_by_their_item_type() {
        let mut img = used_image();
        let mut doc = doc_of(&img);
        doc["settings"]["apo"] = json!("5.0H");
        doc["settings"]["pag_cdr"] = json!("12.34");
        doc["settings"]["pag_cdt"] = json!([0, 99]);
        doc["settings"]["dt_mem"][2] = json!("12A*#");
        doc["settings"]["dt_mem"][3] = json!({"hex": "2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d2d"});
        doc["settings"]["function_list"]["F2"] = json!(function_items().unwrap()[5]);
        doc["other"]["operating_mode"] = json!(0x11);
        img = encode(&doc, Some(&img), false).unwrap();
        let back = doc_of(&img);
        assert_eq!(back["settings"], doc["settings"]);
        assert_eq!(back["other"]["operating_mode"], json!(0x11));
        assert_eq!(img[off("operating_mode").unwrap()], 0x11);
        // a raw function list
        doc["settings"]["function_list"] = json!({"raw_enable_menus": vec![12; 44]});
        let img = encode(&doc, None, false).unwrap();
        assert_eq!(
            doc_of(&img)["settings"]["function_list"],
            doc["settings"]["function_list"]
        );
        // refusals
        for (path, v) in [
            ("apo", json!("NEVER")),
            ("pag_cdr", json!("1.2.3")),
            ("pag_cdr", json!([300, 1])),
            ("pag_cdr", json!(5)),
            ("dt_mem", json!(["1"])),
            ("function_list", json!({"F0": "-"})),
            ("function_list", json!({"F1": "nope"})),
            ("function_list", json!({"F1": 3})),
            ("function_list", json!({"raw_enable_menus": [1]})),
            ("function_list", json!(7)),
        ] {
            let mut bad = doc_of(&img);
            bad["settings"][path] = v.clone();
            assert!(encode(&bad, None, false).is_err(), "{path} {v}");
        }
        let mut bad = doc_of(&img);
        bad["other"]["operating_mode"] = json!(256);
        assert!(encode(&bad, None, false).is_err());
    }

    #[test]
    fn byte_59_is_one_whole_operating_mode() {
        let mut img = used_image();
        let o = off("operating_mode").unwrap();
        for (b, want) in [
            (0u8, json!("VFO")),
            (1, json!("MEMORY")),
            (2, json!("PMG")),
            (3, json!("ARTS")),
            (7, json!(7)),
            (255, json!(255)),
        ] {
            img[o] = b;
            let doc = doc_of(&img);
            assert_eq!(doc["other"]["operating_mode"], want);
            // no ARTS reading of the byte: value 2 is PMG
            assert!(doc["other"].get("backup_data").is_none());
            assert!(doc["settings"]["other"].get("arts_enable").is_none());
            // lossless in both directions, with and without the template
            assert_eq!(encode(&doc, None, false).unwrap(), img);
            assert_eq!(encode(&doc, Some(&img), false).unwrap(), img);
            assert_eq!(import(&doc, Some(&img)).unwrap(), img);
        }
    }

    #[test]
    fn the_operating_mode_is_a_name_or_a_byte() {
        for (v, want) in [
            (json!("VFO"), 0u8),
            (json!("MEMORY"), 1),
            (json!("PMG"), 2),
            (json!("ARTS"), 3),
            (json!(0), 0),
            (json!(1), 1),
            (json!(2), 2),
            (json!(3), 3),
            (json!(7), 7),
            (json!(255), 255),
        ] {
            assert_eq!(
                operating_mode_byte(&v, "other.operating_mode").unwrap(),
                want
            );
        }
        for v in [
            json!("vfo"),
            json!("Pmg"),
            json!(true),
            json!(-1),
            json!(256),
            json!(1.5),
            json!(null),
        ] {
            let e = operating_mode_byte(&v, "other.operating_mode").unwrap_err();
            assert!(
                matches!(&e, Error::Document(m) if m.contains("operating_mode")),
                "{v}: {e}"
            );
        }
    }

    #[test]
    fn a_missing_mode_builds_vfo_without_a_template_and_keeps_the_templates_byte() {
        let mut img = used_image();
        let o = off("operating_mode").unwrap();
        img[o] = 3;
        let mut doc = doc_of(&img);
        doc["other"]
            .as_object_mut()
            .unwrap()
            .remove("operating_mode");
        assert_eq!(encode(&doc, None, false).unwrap()[o], 0);
        assert_eq!(encode(&doc, Some(&img), false).unwrap()[o], 3);
        assert_eq!(import(&doc, Some(&img)).unwrap()[o], 3);
    }

    #[test]
    fn only_the_operating_mode_writes_byte_59_and_the_old_keys_are_refused() {
        let img = used_image();
        let o = off("operating_mode").unwrap();
        // no other key reaches byte 59: the template's byte stays
        let mut tpl = img.clone();
        tpl[o] = 1;
        let doc = doc_of(&tpl);
        let mut no_mode = doc.clone();
        no_mode["other"]
            .as_object_mut()
            .unwrap()
            .remove("operating_mode");
        assert_eq!(import(&no_mode, Some(&tpl)).unwrap()[o], 1);
        // each old key is refused, with and without a template, with a message that names the new key
        for (path, v) in [
            ("other.backup_data", json!({"byte_59_other": 0})),
            ("other.backup_data", json!({})),
            ("settings.other.arts_enable", json!("ON")),
            ("settings.other.arts_enable", json!("OFF")),
        ] {
            let mut bad = doc.clone();
            let (parent, key) = path.rsplit_once('.').unwrap();
            walker::get_path_mut(&mut bad, parent)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert(key.into(), v.clone());
            for template in [None, Some(&tpl[..])] {
                let e = import(&bad, template).unwrap_err();
                assert!(
                    matches!(&e, Error::Document(m) if m.contains("operating_mode") && m.contains(path)),
                    "{path} {v}: {e}"
                );
            }
        }
    }

    #[test]
    fn document_errors_of_the_encoder() {
        let img = used_image();
        let doc = doc_of(&img);
        let with = |f: &dyn Fn(&mut Value)| {
            let mut d = doc.clone();
            f(&mut d);
            encode(&d, None, false)
        };
        assert!(with(&|d| d["radio"] = json!("FTX-1")).is_err());
        assert!(encode(&doc, Some(&img[..100]), false).is_err());
        assert!(with(&|d| d["channels"][0]["slot"] = json!(250)).is_err());
        assert!(with(&|d| d["channels"][0]["slot"] = json!(201)).is_err());
        assert!(with(&|d| d["pms"][0]["slot"] = json!(3)).is_err());
        assert!(with(&|d| {
            let e = d["channels"][0].clone();
            d["channels"].as_array_mut().unwrap().push(e);
        })
        .is_err());
        assert!(with(&|d| d["channels"][0]["freqq_hz"] = json!(1)).is_err());
        assert!(with(&|d| {
            d["channels"][0].as_object_mut().unwrap().remove("freq_hz");
        })
        .is_err());
        assert!(with(&|d| {
            d["channels"][0].as_object_mut().unwrap().remove("name");
        })
        .is_err());
        assert!(with(&|d| d["channels"] = json!(1)).is_err());
        assert!(with(&|d| d["home"] = json!(1)).is_err());
        assert!(with(&|d| d["channels"][0] = json!(1)).is_err());
        assert!(with(&|d| {
            d["channels"][0].as_object_mut().unwrap().remove("slot");
            d["channels"][0]["number"] = json!("Z9");
        })
        .is_err());
        assert!(with(&|d| {
            d["channels"][0].as_object_mut().unwrap().remove("slot");
            d["channels"][0].as_object_mut().unwrap().remove("number");
        })
        .is_err());
        assert!(
            with(&|d| d["vendor"]["image"]["unused_slot_records"] = json!([{"first_slot": 0}]))
                .is_err()
        );
        assert!(
            with(&|d| d["vendor"]["image"]["unused_slot_records"][0]["count"] = json!(900))
                .is_err()
        );
        assert!(with(&|d| d["other"]["extra_info"] = json!([])).is_err());
        assert!(with(&|d| d["special"]["wx"] = json!([])).is_err());
        assert!(with(&|d| d["special"]["wx"][0] = json!({})).is_err());
        assert!(with(&|d| d["unknown_hex"] = json!(5)).is_err());
        assert!(
            with(&|d| d["unknown_hex"] = json!([{"offset": 6350, "length": 20, "zero": true}]))
                .is_err()
        );
        assert!(with(
            &|d| d["unknown_hex"] = json!([{"offset": 0, "length": 2, "unknown_hex": "00"}])
        )
        .is_err());
        assert!(with(&|d| d["unknown_hex"] = json!([{"length": 2}])).is_err());
        assert!(with(&|d| d["unknown_hex"] = json!([{"offset": 0}])).is_err());
    }

    #[test]
    fn a_slot_nobody_describes_is_blank_or_the_templates_without_the_used_bit() {
        let img = used_image();
        let mut doc = doc_of(&img);
        doc["channels"] = json!([]);
        doc["vendor"]["image"]["unused_slot_records"] = json!([]);
        let blank_img = encode(&doc, None, false).unwrap();
        assert_eq!(blank_img[Geo::load().unwrap().info_off(3)], 0);
        let kept = encode(&doc, Some(&img), false).unwrap();
        let g = Geo::load().unwrap();
        assert_eq!(kept[g.info_off(3)], 0);
        assert_eq!(
            kept[g.rec_off(3)..g.rec_off(3) + 16],
            img[g.rec_off(3)..g.rec_off(3) + 16]
        );
    }

    #[test]
    fn templates_come_from_json_or_a_file_of_the_family() {
        let img = used_image();
        let t = template_of(&img).unwrap();
        assert!(
            t.doc.is_some() && t.image.as_deref() == Some(img.as_slice()) && t.rt_file.is_none()
        );
        let j = template_of(b" {\"radio\": \"FT-3185\"}").unwrap();
        assert!(j.doc.is_some() && j.image.is_none());
        assert!(template_of(b"{nope").is_err());
        assert!(template_of(&vec![0u8; 129_011]).is_err());
        let merged = merge_template(&json!({"a": 1}), Some(&j), &["radio", "a"]);
        assert_eq!(merged, json!({"a": 1, "radio": "FT-3185"}));
    }

    #[test]
    fn parse_yields_info() {
        let p = parse(&detected(), &blank()).unwrap();
        let info = p.info().unwrap();
        assert_eq!(info["file_size"], json!(6356));
        assert_eq!(info["home_used"], json!(false));
        assert_eq!(info["model_code"], json!("AH087N"));
    }
}
