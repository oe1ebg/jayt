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

use serde_json::{json, Map, Value};

use super::walker::{self, At};
use crate::detect::Detected;
use crate::document::{Decoded, Parsed};
use crate::error::{Error, Result};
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

/// The image-side cells of an item: (base offset, cells).
fn cells(it: &Value) -> Result<(usize, &Vec<Value>)> {
    let c = &it["storage"]["image"];
    let base = c["base"].as_str().unwrap_or_default();
    let off = menu()?["bases"][base]["offset"]
        .as_u64()
        .ok_or_else(|| spec_err(format!("menu base {base} missing")))? as usize;
    let cells = c["cells"]
        .as_array()
        .ok_or_else(|| spec_err("menu item without image cells"))?;
    Ok((off, cells))
}

fn cell_range(base: usize, c: &Value) -> Result<(usize, usize)> {
    let o = unsigned(&c["offset"], "cell offset")? as usize;
    let n = unsigned(&c["size"], "cell size")? as usize;
    Ok((base + o, n))
}

fn mask_shift(c: &Value) -> Option<(u8, u32)> {
    let m = u8::from_str_radix(c["mask"].as_str()?.trim_start_matches("0x"), 16).ok()?;
    Some((m, m.trailing_zeros()))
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
pub(crate) fn setting_value(it: &Value, img: &[u8]) -> Result<Value> {
    let (base, cs) = cells(it)?;
    let first = cs
        .first()
        .ok_or_else(|| spec_err("menu item without cells"))?;
    let (o0, n0) = cell_range(base, first)?;
    let at = |o: usize, n: usize| {
        img.get(o..o + n).ok_or_else(|| {
            Error::parse(
                o,
                FORMAT,
                format!(
                    "menu item {} lies beyond the image",
                    it["key"].as_str().unwrap_or("?")
                ),
            )
        })
    };
    let v = &it["value"];
    match v["type"].as_str().unwrap_or_default() {
        "enum" => {
            let mut raw = i64::from(at(o0, 1)?[0]);
            if let Some((m, sh)) = mask_shift(first) {
                raw = i64::from((at(o0, 1)?[0] & m) >> sh);
            }
            Ok(v["values"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|e| e["code"].as_i64() == Some(raw))
                .map_or_else(|| Value::from(raw), |e| e["value"].clone()))
        }
        "int" => Ok(Value::from(at(o0, 1)?[0])),
        "pair" => {
            let b = at(o0, 2)?;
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
            for c in cs {
                let (o, n) = cell_range(base, c)?;
                out.push(dtmf_doc(at(o, n)?));
            }
            Ok(Value::Array(out))
        }
        "function_list" => function_doc(at(o0, n0)?),
        other => Err(spec_err(format!("menu value type {other}"))),
    }
}

/// The `settings` object of an image (menu order; `other` holds the items that are no dialog items).
pub(crate) fn settings_doc(img: &[u8]) -> Result<Map<String, Value>> {
    let mut out = Map::new();
    for it in items_by_number()? {
        if it["kind"] != "value" {
            continue;
        }
        let Some(path) = it["doc_key"]
            .as_str()
            .and_then(|k| k.strip_prefix("settings."))
        else {
            continue;
        };
        walker::set_path(&mut out, path, setting_value(it, img)?);
    }
    let mut other = Map::new();
    for it in list("other_items")? {
        let key = it["doc_key"].as_str().unwrap_or_default();
        if let Some(k) = key.strip_prefix("settings.other.") {
            other.insert(k.to_owned(), setting_value(it, img)?);
        } else if key == "settings.function_list" {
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
        out.push(json!({"used": f.used, "show_name": f.show_name, "priority": f.priority, "scan_skip": f.scan_skip}));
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

/// Byte 59 of the image: (the ARTS bit, the remaining bits) by the masks of `ft3185.backup_byte_59`.
pub(crate) fn backup_byte_59(img: &[u8]) -> Result<(bool, i64)> {
    let o = off("backup_arts")?;
    let b = *img
        .get(o)
        .ok_or_else(|| Error::parse(o, "ft3185_image.backup_arts", "image ends"))?;
    let mask = |k: &str| -> Result<u8> {
        let f = spec()?
            .fields
            .iter()
            .find(|f| f.key == format!("ft3185.backup_byte_59.{k}"))
            .ok_or_else(|| spec_err(format!("field ft3185.backup_byte_59.{k} missing")))?;
        f.mask
            .as_deref()
            .and_then(|m| u8::from_str_radix(m.trim_start_matches("0x"), 16).ok())
            .ok_or_else(|| spec_err(format!("field {} has no mask", f.key)))
    };
    Ok((
        b & mask("arts_enable")? != 0,
        i64::from(b & mask("byte_59_other")?),
    ))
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
    let (_, b59_other) = backup_byte_59(img)?;
    let other = doc
        .entry("other")
        .or_insert_with(|| Value::Object(Map::new()));
    if let Value::Object(o) = other {
        o.insert("backup_data".into(), json!({"byte_59_other": b59_other}));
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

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
        let it = &list("items").unwrap()[0];
        assert!(setting_value(it, &[0u8; 10]).is_err());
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
