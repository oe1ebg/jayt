//! Format `ftx1_rt`: the RT Systems FTX-1 Programmer `.FTX1` document, a raw dump of the program's StdSystemData
//! structure (header, document records, common data, RadioSpecific structure with the program's copy of the radio
//! settings, image-state marker, embedded radio image). The layouts (`old`, `new`, an old one padded to the new size)
//! are told apart by the marker position (rule `rt_layout_detection`). The pack parses, builds and imports the format
//! (the builder is in [`build`]); it takes no template and has no built-in defaults.
//!
//! The document of the radio is built from the bytes: each used document slot goes through the conversion document ->
//! radio of `normalisation.json` (see [`crate::rt_conv`]; the country of the ARS tables is the one the rule
//! `tx_derivation` uses when none is named, the file does not store it), the inverse conversion shows what the radio
//! channel does not say about the document channel (`vendor.rtsystems.channels[]`: RT-only values, residual bits,
//! overrides), the settings come from the menu dictionary (see [`crate::menu`]) read in the program's copy, and
//! everything else is kept in `vendor.rtsystems` so that the lossless export loses nothing. The pack reads the stored
//! copies itself; it calls none of the kit's copy functions for this format.
//!
//! What lives in code, not in the spec: the order of the sections of the document, the composition of the `vendor`
//! entries (`residual`, `overrides`, `radio_digest`), the rule that document slot k of a category is image slot k (via
//! `rt_document_slots`), the container kind label and the text of `rebuild.note`.

use std::collections::{BTreeMap, HashMap, HashSet};

use base64::Engine;
use rigpack_codec::format::walker::{
    bitmap_bits, from_hex, get_path, hex, runs, segment, set_path, sha256_hex, unknown_entry,
};
use rigpack_codec::{Decoded, Detected, Error, Parsed, Result, Secrets};
use serde_json::{json, Map, Value};

use crate::image::{self, codec};
use crate::menu;
use crate::normalise;
use crate::rt_conv::{conv, raw_get, utf16le_text, Conv, Rules, DR};
use crate::spec::{pack_spec, Field, Region, Spec};

#[path = "rt_build.rs"]
mod build;
pub(crate) use build::{build, import_noted};
#[cfg(test)]
pub(crate) use build::{clamp_limits, filter_limit_notes};

pub(crate) const FORMAT: &str = "ftx1_rt";
const IMAGE: &str = "ftx1_image";
const FR: &str = "ftx1_rt.filter_record";
const CR: &str = "ftx1.channel_record";
/// Container kind label of `vendor.rtsystems.container.kind`.
const KIND: &str = "RT Systems StdSystemData dump";
/// Text of `vendor.rtsystems.rebuild.note`.
const REBUILD_NOTE: &str =
    "raw StdHeader; reused verbatim by the builder while the header fields above are unchanged";
/// Keys of a radio entry that belong to the document entry, not to the radio record.
const ENTRY_HEAD: [&str; 9] = [
    "slot",
    "number",
    "used",
    "scan_skip",
    "mgrp",
    "category",
    "band",
    "index",
    "level",
];
/// Keys of an entry that hold bits no decoded field covers.
const RESIDUAL_KEYS: [&str; 4] = ["unknown_hex", "record_hex", "df_unknown_hex", "df_hex"];
const DERIVED_KEYS: [&str; 2] = ["tx_hz", "tx_derived_by"];

// ---------------------------------------------------------------------------------------------------- detection

/// The rule `rt_layout_detection`: its markers and the region of the marker of each layout.
fn detection_rule() -> Result<(Vec<&'static str>, &'static Map<String, Value>)> {
    let p = pack_spec()
        .normalisation_rule("rt_layout_detection")
        .and_then(|r| r.get("params"))
        .ok_or_else(|| Error::Spec("normalisation.json: no rule rt_layout_detection".into()))?;
    let markers = p["markers"]
        .as_array()
        .ok_or_else(|| Error::Spec("rt_layout_detection: markers missing".into()))?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let regions = p["marker_regions"]
        .as_object()
        .ok_or_else(|| Error::Spec("rt_layout_detection: marker_regions missing".into()))?;
    Ok((markers, regions))
}

/// The layouts whose marker region holds a marker: `(size, name, marker)` in layout order. `fits` asks for a file at
/// least as long as the layout.
pub(crate) fn marker_layouts(bytes: &[u8], fits: bool) -> Result<Vec<(usize, String, String)>> {
    let spec = pack_spec();
    let (markers, regions) = detection_rule()?;
    let fmt = spec
        .format(FORMAT)
        .ok_or_else(|| Error::Spec("format ftx1_rt missing".into()))?;
    let mut out = Vec::new();
    for l in &fmt.layouts {
        let Some(region) = regions
            .get(&l.name)
            .and_then(Value::as_str)
            .and_then(|k| spec.region(k))
        else {
            continue;
        };
        if fits && bytes.len() < l.size {
            continue;
        }
        let marker = bytes
            .get(region.offset..region.offset + region.size)
            .and_then(|b| std::str::from_utf8(b).ok())
            .filter(|m| markers.contains(m));
        if let Some(m) = marker {
            out.push((l.size, l.name.clone(), m.to_owned()));
        }
    }
    Ok(out)
}

/// A document is detected by the image-state marker at the position of a layout, in a file at least as long as the
/// layout; when both layouts match, the larger one wins.
pub(crate) fn detect(bytes: &[u8]) -> Option<Detected> {
    let f = pack_pec_format()?;
    let hits = marker_layouts(bytes, true).ok()?;
    let (_, layout, marker) = hits.into_iter().max_by_key(|h| h.0)?;
    let mut d = Detected::new(FORMAT, layout, f.radio.clone(), bytes.len());
    d.pack = crate::PACK_ID.to_owned();
    d.attributes.insert("image_state".into(), marker);
    Some(d)
}

fn pack_pec_format() -> Option<&'static rigpack_spec::FormatDef> {
    pack_spec().format(FORMAT)
}

/// The loose test: a marker at the position of a layout, whatever the length of the file, so that `check` of a
/// truncated document names this format.
pub(crate) fn identify_loose(bytes: &[u8]) -> bool {
    marker_layouts(bytes, false).is_ok_and(|h| !h.is_empty())
}

// ---------------------------------------------------------------------------------------------------- parse

/// Parse a file detected as `ftx1_rt`: the layout and size are checked, the `info` facts and the plain and lossless
/// documents are built.
pub(crate) fn parse(detected: &Detected, bytes: &[u8]) -> Result<Parsed> {
    let country = normalise::default_country()?;
    let reader = Reader::new(bytes, &detected.layout, country)?;
    let info = reader.info()?;
    let (mut doc, rebuild) = reader.export()?;
    normalise::apply_tx_shifts(&mut doc, &reader.shifts, country)?;
    Ok(
        Parsed::new(detected.clone(), bytes.to_vec()).with_decoded(Decoded {
            plain: Value::Object(doc),
            lossless_extra: vec![("vendor.rtsystems.rebuild".into(), rebuild)],
            info,
            secrets: Secrets::new(),
        }),
    )
}

// ---------------------------------------------------------------------------------------------------- geometry

struct Geo {
    layout: String,
    total: usize,
    /// Regions of this format valid in the layout, by key without the format prefix.
    r: HashMap<String, &'static Region>,
    /// Regions of the image format valid in the layout, by key with the format prefix.
    img: HashMap<&'static str, &'static Region>,
    o_rs: usize,
    o_marker: usize,
    /// Length of the image-state marker: the size of its region.
    marker_len: usize,
    o_img: usize,
    o_extra: usize,
    o_tail: usize,
    extra_size: usize,
    image_size: usize,
    rs_size: usize,
    cats: Vec<image::Category>,
}

impl Geo {
    fn new(s: &'static Spec, layout: &str) -> Result<Geo> {
        let valid = |r: &&Region| r.layouts.iter().any(|l| l == layout);
        let prefix = format!("{FORMAT}.");
        let r: HashMap<String, &'static Region> = s
            .regions
            .iter()
            .filter(|r| r.format == FORMAT)
            .filter(valid)
            .map(|r| (r.key.strip_prefix(&prefix).unwrap_or(&r.key).to_owned(), r))
            .collect();
        let img: HashMap<&'static str, &'static Region> = s
            .regions
            .iter()
            .filter(|r| r.format == IMAGE)
            .filter(valid)
            .map(|r| (r.key.as_str(), r))
            .collect();
        let get = |k: &str| -> Result<&'static Region> {
            r.get(k).copied().ok_or_else(|| {
                Error::Spec(format!("{FORMAT}.{k} is not a region of layout {layout}"))
            })
        };
        let layout_def = s
            .format(FORMAT)
            .and_then(|f| f.layout(layout))
            .ok_or_else(|| Error::Spec(format!("{FORMAT} has no layout {layout}")))?;
        let image_size = s
            .format(IMAGE)
            .and_then(|f| f.layout(layout))
            .ok_or_else(|| Error::Spec(format!("{IMAGE} has no layout {layout}")))?
            .size;
        let inserted = r.get("rs_inserted_new").map_or(0, |x| x.size);
        Ok(Geo {
            layout: layout.to_owned(),
            total: layout_def.size,
            o_rs: get("radio_specific")?.offset,
            o_marker: get(&format!("image_state_{layout}"))?.offset,
            marker_len: get(&format!("image_state_{layout}"))?.size,
            o_img: get(&format!("image_{layout}"))?.offset,
            o_extra: get(&format!("image_extra_{layout}"))?.offset,
            o_tail: get(&format!("tail_{layout}"))?.offset,
            extra_size: get(&format!("image_extra_{layout}"))?.size,
            image_size,
            rs_size: get("radio_specific")?.size + 1 + inserted,
            cats: image::categories(layout)?,
            r,
            img,
        })
    }

    fn region(&self, name: &str) -> Result<&'static Region> {
        self.r.get(name).copied().ok_or_else(|| {
            Error::Spec(format!(
                "{FORMAT}.{name} is not a region of layout {}",
                self.layout
            ))
        })
    }

    fn off(&self, name: &str) -> Result<usize> {
        Ok(self.region(name)?.offset)
    }

    /// Offset of a region of the RadioSpecific structure (`rs_<name>`).
    fn rs(&self, name: &str) -> Result<usize> {
        self.off(&format!("rs_{name}"))
    }

    /// Absolute offset of the image region `key` (without the format prefix) in the file.
    fn image(&self, key: &str) -> Result<usize> {
        self.img
            .get(format!("{IMAGE}.{key}").as_str())
            .map(|r| self.o_img + r.offset)
            .ok_or_else(|| {
                Error::Spec(format!(
                    "{IMAGE}.{key} is not a region of layout {}",
                    self.layout
                ))
            })
    }

    /// Absolute offset of the image region that holds record `record`.
    fn image_of_record(&self, record: &str) -> Result<usize> {
        self.img
            .values()
            .find(|r| r.record.as_deref() == Some(record) && r.count.is_none())
            .map(|r| self.o_img + r.offset)
            .ok_or_else(|| Error::Spec(format!("{IMAGE} has no region of record {record}")))
    }

    /// Absolute file offset of the document record of a document slot.
    fn slot_off(&self, k: &K, slot: usize) -> Result<usize> {
        let nmem = self.region("memory")?.count.unwrap_or(0);
        Ok(if slot < nmem {
            self.off("memory")? + slot * k.dr
        } else if slot < k.slot_5mhz {
            self.off("limit")? + (slot - nmem) * k.dr
        } else if slot < k.slot_emg {
            self.rs("five_mhz")? + (slot - k.slot_5mhz) * k.dr
        } else {
            self.rs("emergency")?
        })
    }

    /// Absolute file offset of the image record of an image slot.
    fn img_slot_off(&self, k: &K, slot: usize) -> Result<usize> {
        self.cats
            .iter()
            .find(|c| c.first_slot <= slot && slot < c.first_slot + c.count)
            .map(|c| self.o_img + c.offset + (slot - c.first_slot) * k.cr)
            .ok_or_else(|| Error::parse(0, FORMAT, format!("image slot {slot} is out of range")))
    }

    /// (category, index within it, display label) of an image slot.
    fn category(&self, slot: usize) -> Result<(&str, usize, String)> {
        self.cats
            .iter()
            .find(|c| slot < c.first_slot + c.count)
            .map(|c| {
                let i = slot - c.first_slot;
                (c.name.as_str(), i, image::slot_label(&c.name, i))
            })
            .ok_or_else(|| Error::parse(0, FORMAT, format!("slot {slot} is out of range")))
    }
}

/// Sizes and counts, all read from the spec.
struct K {
    hdr: usize,
    common: usize,
    info: usize,
    dr: usize,
    fr: usize,
    cr: usize,
    vfo_count: usize,
    home_count: usize,
    pmg_count: usize,
    qmb_count: usize,
    df_count: usize,
    slot_5mhz: usize,
    slot_emg: usize,
    /// Number of document slots (memory, limit, 5 MHz, EMG).
    nslot: usize,
    nimg: usize,
    df_home: usize,
    min_zero: usize,
    entry_records: Vec<String>,
    /// Category name -> word of the document (`Normal`, `PMS`, ...).
    labels: HashMap<String, String>,
    home_names: Vec<&'static str>,
    band_names: Vec<&'static str>,
}

fn enum_names(key: &str) -> Result<Vec<&'static str>> {
    Ok(pack_spec()
        .enumeration(key)
        .ok_or_else(|| Error::Spec(format!("enums.json has no enum {key}")))?
        .values
        .iter()
        .map(|v| v.name.as_str())
        .collect())
}

impl K {
    fn load(s: &'static Spec) -> Result<K> {
        let rec = |k: &str| -> Result<usize> {
            s.record(k)
                .map(|r| r.size)
                .ok_or_else(|| Error::Spec(format!("fields.json has no record {k}")))
        };
        let reg = |k: &str| -> Result<&'static Region> {
            s.region(&format!("{FORMAT}.{k}"))
                .ok_or_else(|| Error::Spec(format!("fields.json has no region {FORMAT}.{k}")))
        };
        let count = |k: &str| -> Result<usize> {
            reg(k)?
                .count
                .ok_or_else(|| Error::Spec(format!("region {FORMAT}.{k} has no count")))
        };
        let rule = |k: &str| -> Result<&'static Value> { normalise::params(k) };
        let slots = rule("rt_document_slots")?;
        let slot_5mhz = count("memory")? + count("limit")?;
        let slot_emg = slot_5mhz + count("rs_five_mhz")?;
        let listing = rule("rt_undecoded_listing")?;
        let usize_of = |v: &Value, w: &str| -> Result<usize> {
            v.as_u64()
                .map(|n| n as usize)
                .ok_or_else(|| Error::Spec(format!("normalisation.json: {w} is not a number")))
        };
        Ok(K {
            hdr: rec("ftx1_rt.header")?,
            common: rec("ftx1_rt.common")?,
            info: rec("ftx1.mem_ch_info")?,
            dr: rec(DR)?,
            fr: rec(FR)?,
            cr: rec(CR)?,
            vfo_count: count("vfo")?,
            home_count: count("home")?,
            pmg_count: count("rs_pmg")?,
            qmb_count: count("rs_qmb")?,
            df_count: count("rs_df")?,
            slot_5mhz,
            slot_emg,
            nslot: slot_emg + 1,
            nimg: usize_of(&slots["image_slots"], "image_slots")?,
            df_home: usize_of(&slots["home_filter_base"], "home_filter_base")?,
            min_zero: usize_of(&listing["min_zero_run"], "min_zero_run")?,
            entry_records: listing["entry_records"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect(),
            labels: slots["labels"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
                .collect(),
            home_names: enum_names("ftx1.home_band")?,
            band_names: enum_names("ftx1.band_stack_band")?,
        })
    }
}

// ---------------------------------------------------------------------------------------------------- helpers

/// What `act` has that `base` lacks or has differently; keys of `base` that `act` lacks become null.
fn delta(base: &Value, act: &Value) -> Value {
    match (base, act) {
        (Value::Object(b), Value::Object(a)) => {
            let mut out = Map::new();
            for (k, v) in a {
                match b.get(k) {
                    None => {
                        out.insert(k.clone(), v.clone());
                    }
                    Some(bv) if bv != v => {
                        let d = if bv.is_object() && v.is_object() {
                            delta(bv, v)
                        } else {
                            v.clone()
                        };
                        out.insert(k.clone(), d);
                    }
                    _ => {}
                }
            }
            for k in b.keys() {
                if !a.contains_key(k) {
                    out.insert(k.clone(), Value::Null);
                }
            }
            Value::Object(out)
        }
        _ => act.clone(),
    }
}

fn runs_json(items: impl IntoIterator<Item = (usize, Vec<u8>)>, first_key: &str) -> Vec<Value> {
    runs(items)
        .into_iter()
        .map(|(first, count, rec)| {
            let mut m = Map::new();
            m.insert(first_key.into(), first.into());
            m.insert("count".into(), count.into());
            m.insert("record_hex".into(), hex(&rec).into());
            Value::Object(m)
        })
        .collect()
}

fn object(v: Value) -> Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Map::new(),
    }
}

/// The text Python's `json.dumps(sort_keys=True)` writes for a document value, with non-ASCII characters escaped (as
/// UTF-16 surrogate pairs): the text the `radio_digest` of an override entry hashes.
fn py_dumps(v: &Value) -> String {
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

/// `radio_digest` of an override entry (rule `rt_vendor_only_keys.digest`): the first 16 hex digits of the SHA-256 of
/// the radio entry as Python JSON with sorted keys, without the derived keys `tx_hz` and `tx_derived_by`.
fn radio_digest(entry: &Map<String, Value>) -> String {
    let kept: Map<String, Value> = entry
        .iter()
        .filter(|(k, _)| !DERIVED_KEYS.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    sha256_hex(py_dumps(&Value::Object(kept)).as_bytes())[..16].to_owned()
}

/// A stored enum value as document value: the name, or the number when the table has no such value.
fn enum_out(f: &Field, raw: i64) -> Value {
    f.enum_key
        .as_deref()
        .and_then(|e| pack_spec().enum_name(e, raw))
        .map_or_else(|| Value::from(raw), |n| Value::String(n.to_owned()))
}

/// The bytes of `cells` concatenated, each cell read by `read(offset, size)`.
fn gather_with(
    cells: impl IntoIterator<Item = (usize, usize)>,
    read: impl Fn(usize, usize) -> Result<Vec<u8>>,
) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    for (o, n) in cells {
        out.extend(read(o, n)?);
    }
    Ok(out)
}

/// The bits of `buf` that no decoded field of `record` covers.
fn residual(record: &str, buf: &[u8]) -> Result<Vec<u8>> {
    codec().residual(record, buf)
}

/// Decode record `record` at `base` of `buf` into `out`.
fn decode_doc(record: &str, buf: &[u8], base: usize, out: &mut Map<String, Value>) -> Result<()> {
    codec().decode_doc(record, buf, base, out)
}

fn encode_doc(record: &str, doc: &Value, res: Option<&[u8]>) -> Result<Vec<u8>> {
    codec().encode_doc(record, doc, res)
}

/// Rule `derived_bitmaps_follow_slots`, parse side: the bits of the derived bitmaps for slots that no listed channel
/// owns go from `derived` to `extra` under the bitmap's key.
fn park_unowned_derived(
    derived: &mut Value,
    extra: &mut Map<String, Value>,
    owned: impl Fn(usize) -> bool,
) -> Result<()> {
    for key in image::mag_keys()? {
        let Some(Value::Array(list)) = derived.get_mut(&key) else {
            continue;
        };
        let (kept, parked): (Vec<Value>, Vec<Value>) = std::mem::take(list)
            .into_iter()
            .partition(|b| b.as_u64().is_none_or(|b| owned(b as usize)));
        *list = kept;
        if !parked.is_empty() {
            extra.insert(key, Value::Array(parked));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------------- the reader

struct ImageInfo {
    /// All bitmaps by the last part of their `doc_key`.
    bits: BTreeMap<String, Vec<usize>>,
    vfo_l: i64,
    vfo_r: i64,
}

struct Reader<'a> {
    s: &'static Spec,
    cv: &'static Conv,
    rules: &'static Rules,
    data: &'a [u8],
    g: Geo,
    k: K,
    /// The four stored repeater shifts of the settings copy in Hz (without any range check).
    shifts: [i64; 4],
    country: i64,
    usb: i64,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8], layout: &str, country: i64) -> Result<Reader<'a>> {
        let s = pack_spec();
        let cv = conv()?;
        let rules = cv.rules();
        let g = Geo::new(s, layout)?;
        if data.len() < g.total {
            return Err(Error::parse(
                data.len(),
                format!("{FORMAT}.{}", g.layout),
                format!(
                    "{} bytes, the {} layout needs {}",
                    data.len(),
                    g.layout,
                    g.total
                ),
            ));
        }
        let k = K::load(s)?;
        let marker = data
            .get(g.o_marker..g.o_marker + g.marker_len)
            .and_then(|m| std::str::from_utf8(m).ok())
            .unwrap_or_default();
        if !detection_rule()?.0.contains(&marker) {
            return Err(Error::parse(
                g.o_marker,
                format!("{FORMAT}.image_state_{}", g.layout),
                "no image-state marker",
            ));
        }
        let usb = s
            .enum_code("ftx1_rt.mode", &rules.five_mhz.2)
            .ok_or_else(|| Error::Spec("rt_five_mhz_usb: rt_mode is not in ftx1_rt.mode".into()))?;
        let mut r = Reader {
            s,
            cv,
            rules,
            data,
            g,
            k,
            shifts: [0; 4],
            country,
            usb,
        };
        r.shifts = r.band_shifts()?;
        Ok(r)
    }

    fn slice(&self, off: usize, n: usize) -> Result<&'a [u8]> {
        self.data.get(off..off + n).ok_or_else(|| {
            Error::parse(
                off,
                format!("{FORMAT}.{}", self.g.layout),
                "the data ends before the record",
            )
        })
    }

    fn rec(&self, off: usize) -> Result<&'a [u8]> {
        self.slice(off, self.k.dr)
    }

    /// Stored repeater shifts of the settings copy in Hz, in the order of the bands of `rt_band_shifts`.
    fn band_shifts(&self) -> Result<[i64; 4]> {
        let mut out = [0i64; 4];
        let keys = self.rules.band_doc_keys();
        if keys.len() != 4 {
            return Err(Error::Spec("rt_band_shifts must list four bands".into()));
        }
        for (slot, dk) in out.iter_mut().zip(keys) {
            let item = menu::item_by_doc_key(dk)
                .ok_or_else(|| Error::Spec(format!("menu_ftx1.json has no item for {dk}")))?;
            let raw = gather_with(item.rt_cells.iter().copied(), |o, n| {
                Ok(self.slice(self.g.o_rs + o, n)?.to_vec())
            })?;
            *slot = item.kilohertz(&raw) * 1000;
        }
        Ok(out)
    }

    fn doc_shifts(&self) -> [i64; 4] {
        self.rules.clamp_shifts(&self.shifts)
    }

    // ---- radio entries

    /// 89-byte radio record -> radio entry (dictionary keys), with `unknown_hex` for unnamed bits and `record_hex`
    /// when the keys do not rebuild the bytes.
    fn radio_entry(&self, buf: &[u8]) -> Result<Map<String, Value>> {
        let mut e = Map::new();
        decode_doc(CR, buf, 0, &mut e)?;
        let res = residual(CR, buf)?;
        if res.iter().any(|&b| b != 0) {
            e.insert("unknown_hex".into(), hex(&res).into());
        }
        let rebuilt = encode_doc(CR, &Value::Object(e.clone()), Some(&res));
        if rebuilt.map_or(true, |b| b != buf) {
            e.insert("record_hex".into(), hex(buf).into());
        }
        Ok(e)
    }

    /// Radio entry -> 89 record bytes: `record_hex` (exactly one record) wins while the keys still decode to the same
    /// entry.
    fn radio_record(&self, entry: &Map<String, Value>) -> Result<Vec<u8>> {
        let text = |k: &str| {
            entry
                .get(k)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        };
        let res = match text("unknown_hex") {
            Some(h) => {
                Some(from_hex(h).ok_or_else(|| Error::Document("unknown_hex is not hex".into()))?)
            }
            None => None,
        };
        let d: Map<String, Value> = entry
            .iter()
            .filter(|(k, _)| {
                !(k.as_str() == "unknown_hex"
                    || k.as_str() == "record_hex"
                    || ENTRY_HEAD.contains(&k.as_str())
                    || DERIVED_KEYS.contains(&k.as_str()))
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let d = Value::Object(d);
        if let Some(h) = text("record_hex") {
            let cr = self.k.cr;
            let base = from_hex(h)
                .filter(|b| b.len() == cr)
                .ok_or_else(|| Error::Document(format!("record_hex must be {cr} bytes of hex")))?;
            let mut again = Map::new();
            decode_doc(CR, &base, 0, &mut again)?;
            if Value::Object(again) == d {
                return Ok(base);
            }
            let res = residual(CR, &base)?;
            return encode_doc(CR, &d, Some(&res));
        }
        encode_doc(CR, &d, res.as_deref())
    }

    /// Radio entry of a document record (conversion document -> radio); `slot` adds the head of a listed channel.
    fn to_radio(
        &self,
        rec: &[u8],
        df: Option<&[u8]>,
        slot: Option<usize>,
    ) -> Result<Map<String, Value>> {
        let c = self.cv;
        let mut rec = rec.to_vec();
        let (first, last, _, adjust) = &self.rules.five_mhz;
        if let Some(sl) = slot {
            if (*first..=*last).contains(&sl) && c.g(&rec, "mode")? == self.usb {
                let rx = (c.g(&rec, "rx")? - adjust).max(0);
                c.p(&mut rec, "rx", rx)?;
            }
        }
        let zero = vec![0u8; self.k.fr];
        let m = c.rt_to_image(
            &rec,
            df.unwrap_or(&zero),
            &self.doc_shifts(),
            self.country,
            self.k.cr,
        )?;
        let e = self.radio_entry(&m)?;
        let mut head = Map::new();
        if let Some(sl) = slot {
            head.insert("slot".into(), sl.into());
            head.insert("number".into(), self.g.category(sl)?.2.into());
            head.insert("used".into(), (c.g(&rec, "used")? != 0).into());
            head.insert("scan_skip".into(), (c.g(&rec, "skip")? == 1).into());
            head.insert("mgrp".into(), (c.g(&rec, "mgrp")? != 0).into());
        }
        head.extend(e);
        Ok(head)
    }

    /// The legacy entry that the conversion radio -> document yields for a radio entry.
    fn to_rt(
        &self,
        r: &Map<String, Value>,
        slot: Option<usize>,
        home: bool,
    ) -> Result<Map<String, Value>> {
        let c = self.cv;
        let m = self.radio_record(r)?;
        let flag =
            |k: &str, default: bool| r.get(k).map_or(default, |v| v.as_bool().unwrap_or(default));
        let (rec, df) = c.image_to_rt(
            &m,
            &self.shifts,
            self.country,
            i64::from(flag("scan_skip", false)),
            i64::from(flag("mgrp", false)),
            self.k.dr,
            self.k.fr,
        )?;
        let mut rec = rec;
        c.p(&mut rec, "used", i64::from(flag("used", true)))?;
        let (first, last, _, adjust) = &self.rules.five_mhz;
        if let Some(sl) = slot {
            if (*first..=*last).contains(&sl) && c.g(&rec, "mode")? == self.usb {
                for n in ["rx", "tx"] {
                    let v = (c.g(&rec, n)? + adjust) & 0xFFFF_FFFF;
                    c.p(&mut rec, n, v)?;
                }
            }
        }
        let with_df = home || slot.is_some_and(|s| s < self.k.df_home);
        let mut y = Map::new();
        if home {
            y.insert("band".into(), r.get("band").cloned().unwrap_or(Value::Null));
            y.insert(
                "index".into(),
                r.get("index").cloned().unwrap_or(Value::Null),
            );
        } else if let Some(sl) = slot {
            let (cat, _, label) = self.g.category(sl)?;
            y.insert("slot".into(), sl.into());
            y.insert(
                "category".into(),
                self.k.labels.get(cat).cloned().unwrap_or_default().into(),
            );
            y.insert("number".into(), label.into());
        }
        y.extend(self.legacy(&rec, with_df.then_some(df.as_slice()), false)?);
        Ok(y)
    }

    /// RT-side entry of a 295-byte document record (and its 44-byte filter record).
    fn legacy(
        &self,
        rec: &[u8],
        df: Option<&[u8]>,
        record_hex: bool,
    ) -> Result<Map<String, Value>> {
        let c = self.cv;
        let gv = |n: &str| c.g(rec, n);
        let fe = |n: &str, raw: i64| -> Result<Value> { Ok(enum_out(c.dr_field(n)?, raw)) };
        let text_of = |n: &str| -> Result<String> {
            let f = c.dr_field(n)?;
            Ok(utf16le_text(&rec[f.offset..f.offset + f.size]))
        };
        let name = text_of("name")?;
        let dcs = gv("dcs_low")? | (gv("dcs_high")? << 8);
        let mut y = Map::new();
        y.insert("used".into(), (gv("used")? != 0).into());
        y.insert("scan_skip".into(), (gv("skip")? == 1).into());
        y.insert("mgrp".into(), (gv("mgrp")? != 0).into());
        y.insert("name".into(), name.clone().into());
        y.insert("freq_hz".into(), gv("rx")?.into());
        y.insert("tx_freq_hz".into(), gv("tx")?.into());
        y.insert("mode".into(), fe("mode", gv("mode")?)?);
        y.insert("ipo".into(), fe("ipo", gv("ipo")?)?);
        y.insert("att".into(), (gv("att")? != 0).into());
        y.insert("sdx".into(), (gv("sdx")? != 0).into());
        y.insert("tuner".into(), (gv("tuner")? != 0).into());
        y.insert("rpt".into(), fe("direction", gv("direction")?)?);
        y.insert("rpt_freq_raw".into(), gv("rpt_freq")?.into());
        y.insert("tone".into(), fe("tone_mode", gv("tone_mode")?)?);
        y.insert("ctcss_hz".into(), fe("ctcss_enc", gv("ctcss_enc")?)?);
        y.insert(
            "dcs".into(),
            self.s
                .enum_name("ftx1.dcs", dcs)
                .map_or_else(|| Value::from(dcs), |n| Value::String(n.to_owned())),
        );
        y.insert("dg_id_rx".into(), gv("dg_id_rx")?.into());
        y.insert("dg_id_tx".into(), gv("dg_id_tx")?.into());
        y.insert("dnr".into(), gv("dnr")?.into());
        y.insert("nb".into(), gv("nb")?.into());
        y.insert(
            "narrow".into(),
            json!({
                "ssb": gv("ssb_nar")? != 0,
                "cw": gv("cw_nar")? != 0,
                "rtty": gv("rtty_nar")? != 0,
                "data": gv("pkt_nar")? != 0,
                "digi": gv("digi_nar")? != 0,
            }),
        );
        // the document-only values (rule rt_vendor_only_keys): flags first, then the non-zero integers
        let mut rt = Map::new();
        for k in &self.rules.vendor_flags {
            if gv(k)? != 0 {
                rt.insert(k.clone(), true.into());
            }
        }
        for k in &self.rules.vendor_ints {
            let v = gv(k)?;
            if v != 0 {
                let key = self.rules.vendor_key.get(k).unwrap_or(k);
                rt.insert(key.clone(), v.into());
            }
        }
        if gv("ctcss_dec")? != 0 {
            rt.insert("ctcss_dec_hz".into(), fe("ctcss_dec", gv("ctcss_dec")?)?);
        }
        if gv("skip")? > 1 {
            rt.insert("skip_raw".into(), gv("skip")?.into());
        }
        let comment = text_of("comment")?;
        if !comment.is_empty() {
            rt.insert("comment".into(), comment.clone().into());
        }
        if !rt.is_empty() {
            y.insert("rt".into(), Value::Object(rt));
        }
        let res = residual(DR, rec)?;
        if res.iter().any(|&b| b != 0) {
            y.insert("unknown_hex".into(), hex(&res).into());
        }
        if record_hex {
            // the text fields rebuilt from their decoded text: any other byte difference needs the whole record
            let mut rebuilt = rec.to_vec();
            for (n, t) in [("name", &name), ("comment", &comment)] {
                let f = c.dr_field(n)?;
                let mut b: Vec<u8> = t.encode_utf16().flat_map(u16::to_le_bytes).collect();
                b.resize(f.size, 0);
                rebuilt[f.offset..f.offset + f.size].copy_from_slice(&b[..f.size]);
            }
            if rebuilt != rec {
                y.insert("record_hex".into(), hex(rec).into());
            }
        }
        if let Some(df) = df {
            let mut d = Map::new();
            decode_doc(FR, df, 0, &mut d)?;
            let d = Value::Object(d);
            y.insert("modes".into(), d["modes"].clone());
            let clar = d["rt"]["df_clar_raw"].as_i64().unwrap_or(0);
            if clar != 0 {
                let rt = y.entry("rt").or_insert_with(|| Value::Object(Map::new()));
                if let Value::Object(m) = rt {
                    m.insert("df_clar_raw".into(), clar.into());
                }
            }
            let dres = residual(FR, df)?;
            if dres[..42].iter().any(|&b| b != 0) {
                y.insert("df_unknown_hex".into(), hex(&dres[..42]).into());
            }
            if encode_doc(FR, &d, Some(&dres)).map_or(true, |b| b != df) {
                y.insert("df_hex".into(), hex(df).into());
            }
        }
        Ok(y)
    }

    /// What a radio entry does not say about the document entry: RT-only values, residual bits, overrides.
    fn vendor_entry(head: Map<String, Value>, d: &Value, r: &Map<String, Value>) -> Value {
        let mut d = object(d.clone());
        let mut res = Map::new();
        for k in RESIDUAL_KEYS {
            if let Some(v) = d.remove(k) {
                res.insert(k.into(), v);
            }
        }
        let mut ov = Map::new();
        let mut rt = Map::new();
        match d.get("rt") {
            Some(Value::Null) => {
                d.remove("rt");
                ov.insert("rt".into(), Value::Null);
            }
            Some(_) => rt = object(d.remove("rt").unwrap_or(Value::Null)),
            None => {}
        }
        if let Some(o) = rt.remove("offset") {
            ov.insert("rt".into(), json!({ "offset": o }));
        }
        ov.extend(d);
        let mut e = head;
        if let Some(c) = rt.remove("comment") {
            e.insert("comment".into(), c);
        }
        if !rt.is_empty() {
            e.insert("rt".into(), Value::Object(rt));
        }
        if !res.is_empty() {
            e.insert("residual".into(), Value::Object(res));
        }
        if !ov.is_empty() {
            e.insert("radio_digest".into(), radio_digest(r).into());
            e.insert("overrides".into(), Value::Object(ov));
        }
        Value::Object(e)
    }

    // ---- sections

    fn used_slots(&self) -> Result<Vec<usize>> {
        let mut out = Vec::new();
        for s in 0..self.k.nslot {
            if self.rec(self.g.slot_off(&self.k, s)?)?[0] & 1 != 0 {
                out.push(s);
            }
        }
        Ok(out)
    }

    fn df_at(&self, idx: usize) -> Result<&'a [u8]> {
        self.slice(self.g.rs("df")? + idx * self.k.fr, self.k.fr)
    }

    /// MEM-CH INFO of the image: the slot lists of the bitmaps and the VFO channel numbers.
    fn image_info(&self) -> Result<ImageInfo> {
        let o = self.g.image("mem_ch_info")?;
        let info = self.slice(o, self.k.info)?;
        let mut bits = BTreeMap::new();
        let (mut l, mut r) = (0, 0);
        for f in self.s.record_fields("ftx1.mem_ch_info") {
            let last = f
                .doc_key
                .as_deref()
                .and_then(|k| k.rsplit('.').next())
                .unwrap_or_default();
            if f.ty == "bitmap" {
                let raw = info
                    .get(f.offset..f.offset + f.size)
                    .ok_or_else(|| Error::parse(o + f.offset, "ftx1_image.mem_ch_info", "short"))?;
                let set: Vec<usize> = bitmap_bits(raw, false)
                    .iter()
                    .filter_map(|v| v.as_u64().map(|n| n as usize))
                    .collect();
                bits.insert(last.to_owned(), set);
            } else if f.ty == "u16be" {
                let v = raw_get(f, info, 0)?;
                match last {
                    "vfo_l_ch_no" => l = v,
                    "vfo_r_ch_no" => r = v,
                    _ => {}
                }
            }
        }
        Ok(ImageInfo {
            bits,
            vfo_l: l,
            vfo_r: r,
        })
    }

    fn info(&self) -> Result<Value> {
        let (g, k) = (&self.g, &self.k);
        let used = self.used_slots()?;
        let cat_of = |slot: usize| -> Result<String> { Ok(g.category(slot)?.0.to_owned()) };
        let mut slots_used = Map::new();
        let mut image_used = Map::new();
        for c in &g.cats {
            image_used.insert(c.name.clone(), 0.into());
            if c.name != "wx" {
                slots_used.insert(c.name.clone(), 0.into());
            }
        }
        for s in &used {
            let c = cat_of(*s)?;
            let n = slots_used.get(&c).and_then(Value::as_u64).unwrap_or(0);
            slots_used.insert(c, (n + 1).into());
        }
        let im = self.image_info()?;
        let set: HashSet<usize> = im.bits.get("used").into_iter().flatten().copied().collect();
        for s in (0..k.nimg).filter(|s| set.contains(s)) {
            let c = cat_of(s)?;
            let n = image_used.get(&c).and_then(Value::as_u64).unwrap_or(0);
            image_used.insert(c, (n + 1).into());
        }
        let vfo_used = (0..k.vfo_count)
            .map(|i| self.rec(g.off("vfo")? + i * k.dr).map(|r| r[0] & 1))
            .collect::<Result<Vec<_>>>()?
            .iter()
            .filter(|&&b| b != 0)
            .count();
        let state = std::str::from_utf8(self.slice(g.o_marker, g.marker_len)?).unwrap_or_default();
        Ok(json!({
            "format": FORMAT,
            "radio": "FTX-1",
            "layout": g.layout,
            "file_size": self.data.len(),
            "image_state": state,
            "radio_specific_offset": g.o_rs,
            "radio_specific_size": g.rs_size,
            "image_offset": g.o_img,
            "image_length": g.image_size,
            "tail_length": self.data.len() - g.o_tail,
            "slots_used": slots_used,
            "vfo_used": vfo_used,
            "home_count": k.home_count,
            "image_slots_used": image_used,
        }))
    }

    fn records89(&self, off: usize, n: usize) -> Result<Vec<Map<String, Value>>> {
        (0..n)
            .map(|i| self.radio_entry(self.slice(off + i * self.k.cr, self.k.cr)?))
            .collect()
    }

    fn indexed(entries: Vec<Map<String, Value>>) -> Value {
        Value::Array(
            entries
                .into_iter()
                .enumerate()
                .map(|(i, e)| {
                    let mut m = Map::new();
                    m.insert("index".into(), i.into());
                    m.extend(e);
                    Value::Object(m)
                })
                .collect(),
        )
    }

    /// Offset of the counted record field `key` inside a block of the file (`region_off` + field offset), and count.
    fn counted(&self, region_off: usize, key: &str) -> Result<(usize, usize)> {
        let f = self
            .s
            .field(key)
            .ok_or_else(|| Error::Spec(format!("fields.json has no field {key}")))?;
        Ok((region_off + f.offset, f.count.unwrap_or(1)))
    }

    fn blocks(&self) -> Result<Blocks> {
        let g = &self.g;
        let mut band_stack = Map::new();
        let bs_off = g.image("band_stack")?;
        for key in ["vfo_a", "vfo_b"] {
            let (off, n) = self.counted(bs_off, &format!("ftx1.band_stack.{key}"))?;
            let per = self.k.band_names.len();
            let list: Vec<Value> = self
                .records89(off, n)?
                .into_iter()
                .enumerate()
                .map(|(i, e)| {
                    let mut m = Map::new();
                    m.insert("index".into(), i.into());
                    m.insert("level".into(), (i / per).into());
                    m.insert("band".into(), self.k.band_names[i % per].into());
                    m.extend(e);
                    Value::Object(m)
                })
                .collect();
            band_stack.insert(key.into(), Value::Array(list));
        }
        let (off, _) = self.counted(g.image("pmg")?, "ftx1.pmg.channels")?;
        let pmg = Self::indexed(self.records89(off, self.k.pmg_count)?);
        let (off, _) = self.counted(g.image("qmb")?, "ftx1.qmb.channels")?;
        let qmb = Self::indexed(self.records89(off, self.k.qmb_count)?);
        let (off, n) = self.counted(g.image("vfo")?, "ftx1.vfo.work_channels")?;
        let vfo = Self::indexed(self.records89(off, n)?);
        let status_img = g.image_of_record("ftx1.status")?;
        let (off, n) = self.counted(status_img, "ftx1.status.band_memory")?;
        let status_band_memory = Self::indexed(self.records89(off, n)?);
        // the program's copies in the RadioSpecific structure
        let mut pmg_rs = Vec::new();
        for i in 0..self.k.pmg_count {
            let rec = self.rec(g.rs("pmg")? + i * self.k.dr)?;
            let df = self.slice(g.rs("pmg_df")? + i * self.k.fr, self.k.fr)?;
            let mut y = Map::new();
            y.insert("index".into(), i.into());
            y.extend(self.legacy(rec, Some(df), true)?);
            pmg_rs.push(Value::Object(y));
        }
        let rs_qmb = Self::indexed(self.records89(g.rs("qmb")?, self.k.qmb_count)?);
        let (off, n) = self.counted(g.rs("vfo")?, "ftx1.vfo.work_channels")?;
        let rs_vfo = Self::indexed(self.records89(off, n)?);
        let (off, n) = self.counted(g.rs("status")?, "ftx1.status.band_memory")?;
        let rs_sbm = Self::indexed(self.records89(off, n)?);
        Ok(Blocks {
            band_stack: Value::Object(band_stack),
            pmg,
            qmb,
            vfo,
            status_band_memory,
            rs: json!({"pmg": pmg_rs, "qmb": rs_qmb, "vfo": rs_vfo, "status_band_memory": rs_sbm}),
        })
    }

    /// The settings of the program's copy, by the storage rules of the menu dictionary; what the radio image holds
    /// differently and what the dictionary cannot express go to the vendor part.
    fn settings(&self) -> Result<Settings> {
        let g = &self.g;
        let mut nested = Map::new();
        let (mut simg, mut sraw, mut fraw, mut fimg) =
            (Map::new(), Map::new(), Map::new(), Map::new());
        for m in menu::items()? {
            let rs_b = gather_with(m.rt_cells.iter().copied(), |o, n| {
                Ok(self.slice(g.o_rs + o, n)?.to_vec())
            })?;
            let im_b = gather_with(m.cells.iter().map(|c| (c.offset, c.size)), |o, n| {
                Ok(self.slice(g.o_img + o, n)?.to_vec())
            })?;
            let (copy, image) = (m.decode(&rs_b), m.decode(&im_b));
            let path = m.doc_key.strip_prefix("settings.").unwrap_or(m.doc_key);
            if copy.shown {
                set_path(&mut nested, path, copy.value.clone());
            }
            if m.function {
                if !copy.shown {
                    let k = m
                        .doc_key
                        .strip_prefix("settings.function.")
                        .unwrap_or(m.doc_key);
                    fraw.insert(k.into(), copy.legacy.clone());
                }
                if image.legacy != copy.legacy {
                    let field = m.cells.first().map_or("", |c| c.field);
                    let name = self.vendor_name(field)?;
                    fimg.insert(name, image.legacy.clone());
                }
            } else {
                if !copy.shown {
                    sraw.insert(m.key.into(), copy.legacy.clone());
                }
                if image.legacy != copy.legacy {
                    simg.insert(m.key.into(), image.legacy.clone());
                }
            }
        }
        Ok(Settings {
            nested,
            settings_image: simg,
            settings_raw: sraw,
            function_raw: fraw,
            function_image: fimg,
        })
    }

    /// The name the RT program gives a field (`vendor_names.rtsystems`).
    fn vendor_name(&self, field_key: &str) -> Result<String> {
        self.s
            .field(field_key)
            .ok_or_else(|| Error::Spec(format!("fields.json has no field {field_key}")))?
            .vendor_names["rtsystems"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| Error::Spec(format!("{field_key} has no vendor_names.rtsystems")))
    }

    /// Fields of the radio blocks (`other.*`) that the program's copy holds, with those the image copy holds
    /// differently.
    fn other(
        &self,
        function_image: Map<String, Value>,
    ) -> Result<(Map<String, Value>, Map<String, Value>)> {
        let (rs_loc, im_loc) = (self.locate_other(true)?, self.locate_other(false)?);
        let mut other = Map::new();
        let mut fimg = function_image;
        for (dk, (f, base)) in &rs_loc {
            let v = codec().field_doc(f, self.data, *base)?;
            set_path(
                &mut other,
                dk.strip_prefix("other.").unwrap_or(dk),
                v.clone(),
            );
            let (fi, bi) = im_loc
                .get(dk)
                .ok_or_else(|| Error::Spec(format!("no image copy for {dk}")))?;
            let iv = codec().field_doc(fi, self.data, *bi)?;
            if iv != v {
                fimg.insert(self.vendor_name(&f.key)?, iv);
            }
        }
        Ok((other, fimg))
    }

    /// The fields below `other.` of the RadioSpecific structure (`rs`) or of the image, with the absolute offset of the
    /// record that holds them.
    fn locate_other(&self, rs: bool) -> Result<OtherFields> {
        let (s, g) = (self.s, &self.g);
        let mut out = BTreeMap::new();
        for r in &s.regions {
            let ok = if rs {
                r.format == FORMAT
                    && r.parent.as_deref() == Some("ftx1_rt.radio_specific")
                    && r.layouts.contains(&g.layout)
            } else {
                r.format == IMAGE && r.layouts.contains(&g.layout)
            };
            let Some(rk) = r.record.as_deref() else {
                continue;
            };
            if !ok || r.count.is_some_and(|c| c > 0) || s.record_fields(rk).is_empty() {
                continue;
            }
            let base = if rs { r.offset } else { g.o_img + r.offset };
            for f in s.record_fields(rk) {
                let dk = f.doc_key.as_deref().unwrap_or_default();
                if dk.starts_with("other.") && f.kind == "decoded" && f.ty != "record" {
                    out.insert(dk.to_owned(), (f, base));
                }
            }
        }
        Ok(out)
    }

    fn container(&self) -> Result<Value> {
        let (g, data) = (&self.g, self.data);
        let extra = self.slice(g.o_extra, g.extra_size)?;
        let tail = &data[g.o_tail..];
        let fill = match extra.first() {
            Some(&b) if extra.iter().all(|&x| x == b) => json!(b),
            _ => Value::Null,
        };
        Ok(json!({
            "kind": KIND,
            "total_size": data.len(),
            "image_state": std::str::from_utf8(self.slice(g.o_marker, g.marker_len)?).unwrap_or_default(),
            "rs_size": g.rs_size,
            "image_size": g.image_size + g.extra_size,
            "tail": {"offset": g.o_tail, "length": tail.len(), "all_zero": tail.iter().all(|&b| b == 0)},
            "image_extra_fill": fill,
        }))
    }

    /// Absolute runs of the bytes of a block record that no decoded field covers.
    fn block_raw(&self, record: &str, base: usize) -> Result<Vec<(usize, usize)>> {
        let size = self
            .s
            .record(record)
            .ok_or_else(|| Error::Spec(format!("unknown record {record}")))?
            .size;
        let mut dec = vec![false; size];
        for f in self.s.record_fields(record) {
            if f.kind == "decoded" {
                for b in dec.iter_mut().skip(f.offset).take(f.size) {
                    *b = true;
                }
            }
        }
        let mut runs = Vec::new();
        let mut i = 0;
        while i < size {
            if dec[i] {
                i += 1;
            } else {
                let j = (i..size).find(|&j| dec[j]).unwrap_or(size);
                runs.push((base + i, base + j));
                i = j;
            }
        }
        Ok(runs)
    }

    /// The bytes no decoded field covers (rule `rt_undecoded_listing`).
    fn unknown_hex(&self) -> Result<Vec<Value>> {
        let (g, k) = (&self.g, &self.k);
        let mut spans: Vec<(String, usize, usize)> = Vec::new();
        fn add(spans: &mut Vec<(String, usize, usize)>, name: &str, a: usize, b: usize) {
            if b <= a {
                return;
            }
            if let Some(last) = spans.last_mut() {
                if last.0 == name && last.2 == a {
                    last.2 = b;
                    return;
                }
            }
            spans.push((name.to_owned(), a, b));
        }
        let region = |spans: &mut Vec<(String, usize, usize)>,
                      r: &Region,
                      base: Option<usize>,
                      name: &str|
         -> Result<()> {
            let off = base.unwrap_or(0) + r.offset;
            match r.record.as_deref() {
                None if r.kind == "unknown" || r.kind == "zero" => {
                    add(spans, name, off, off + r.size)
                }
                Some(rk)
                    if !k.entry_records.iter().any(|e| e == rk)
                        && r.count.is_none_or(|c| c == 0) =>
                {
                    for (a, b) in self.block_raw(rk, off)? {
                        add(spans, name, a, b);
                    }
                }
                _ => {}
            }
            Ok(())
        };
        let mut top: Vec<&Region> =
            g.r.values()
                .copied()
                .filter(|r| r.parent.is_none())
                .collect();
        top.sort_by_key(|r| (r.offset, r.size));
        for r in top {
            let key = r.key.strip_prefix("ftx1_rt.").unwrap_or(&r.key);
            if key == "radio_specific" {
                let mut kids: Vec<&Region> =
                    g.r.values()
                        .copied()
                        .filter(|x| x.parent.as_deref() == Some(r.key.as_str()))
                        .collect();
                kids.sort_by_key(|x| x.offset);
                for kid in kids {
                    let name = kid.doc_name.clone().unwrap_or_else(|| {
                        format!("rs:{}", kid.vendor_name.as_deref().unwrap_or(&kid.key))
                    });
                    region(&mut spans, kid, None, &name)?;
                }
            } else if key == format!("image_{}", g.layout) {
                let mut leaves: Vec<&Region> = g
                    .img
                    .values()
                    .copied()
                    .filter(|x| {
                        !g.img
                            .values()
                            .any(|y| y.parent.as_deref() == Some(x.key.as_str()))
                    })
                    .collect();
                leaves.sort_by_key(|x| x.offset);
                for x in leaves {
                    let mut top = x;
                    while let Some(p) = top.parent.as_deref().and_then(|p| g.img.get(p)) {
                        top = p;
                    }
                    let name = format!(
                        "image:{}",
                        top.vendor_name
                            .as_deref()
                            .unwrap_or(&top.key)
                            .replace(' ', "-")
                    );
                    region(&mut spans, x, Some(g.o_img), &name)?;
                }
            } else if key.starts_with("image_extra") {
                let ex = self.slice(g.o_extra, g.extra_size)?;
                if ex.iter().any(|&b| ex.first().is_some_and(|f| *f != b)) {
                    add(&mut spans, "image:Extra", g.o_extra, g.o_extra + ex.len());
                }
            } else if key.starts_with("tail") {
                add(&mut spans, "tail", g.o_tail, self.data.len());
            } else if (r.kind == "unknown" || r.kind == "zero") && r.size > 0 {
                add(
                    &mut spans,
                    r.doc_name.as_deref().unwrap_or(key),
                    r.offset,
                    r.offset + r.size,
                );
            }
        }
        let mut out = Vec::new();
        for (name, a, b) in spans {
            for (off, len, zero) in segment(self.data, a, b, k.min_zero) {
                out.push(unknown_entry(&name, off, &self.data[off..off + len], zero));
            }
        }
        Ok(out)
    }

    /// The plain radio document of this file and the `vendor.rtsystems.rebuild` entry the lossless document adds.
    fn export(&self) -> Result<(Map<String, Value>, Value)> {
        let (g, k, data) = (&self.g, &self.k, self.data);
        let state = std::str::from_utf8(self.slice(g.o_marker, g.marker_len)?)
            .unwrap_or_default()
            .to_owned();
        let used = self.used_slots()?;
        let label = |cat: &str| k.labels.get(cat).cloned().unwrap_or_default();
        let mut lists: BTreeMap<String, Vec<Value>> = g
            .cats
            .iter()
            .map(|c| (c.name.clone(), Vec::new()))
            .collect();
        let mut vch = Vec::new();
        for &slot in &used {
            let rec = self.rec(g.slot_off(k, slot)?)?;
            let df = if slot < k.df_home {
                Some(self.df_at(slot)?)
            } else {
                None
            };
            let (cat, _, number) = g.category(slot)?;
            let mut y = Map::new();
            y.insert("slot".into(), slot.into());
            y.insert("category".into(), label(cat).into());
            y.insert("number".into(), number.into());
            y.extend(self.legacy(rec, df, true)?);
            let r = self.to_radio(rec, df, Some(slot))?;
            let inv = self.to_rt(&r, Some(slot), false)?;
            let mut d = object(delta(&Value::Object(inv), &Value::Object(y)));
            for key in ["slot", "number", "category"] {
                d.remove(key);
            }
            if !d.is_empty() {
                let mut head = Map::new();
                head.insert("slot".into(), slot.into());
                vch.push(Self::vendor_entry(head, &Value::Object(d), &r));
            }
            lists
                .entry(cat.to_owned())
                .or_default()
                .push(Value::Object(r));
        }
        // the image side
        let im = self.image_info()?;
        let used_set: HashSet<usize> = im.bits.get("used").into_iter().flatten().copied().collect();
        let bit = |name: &str, slot: usize| im.bits.get(name).is_some_and(|l| l.contains(&slot));
        let used_img: Vec<usize> = (0..k.nimg).filter(|i| used_set.contains(i)).collect();
        let (mut img_ch, mut unused_img) = (Vec::new(), Vec::new());
        for slot in 0..k.nimg {
            let rec = self.slice(g.img_slot_off(k, slot)?, k.cr)?;
            if used_set.contains(&slot) {
                let (cat, _, number) = g.category(slot)?;
                let mut e = Map::new();
                e.insert("slot".into(), slot.into());
                e.insert("category".into(), label(cat).into());
                e.insert("number".into(), number.into());
                e.insert("used".into(), true.into());
                e.insert("scan_skip".into(), bit("scan_skip", slot).into());
                e.insert("mgrp".into(), bit("mgrp", slot).into());
                e.extend(self.radio_entry(rec)?);
                if cat == "wx" {
                    e.remove("category");
                    lists
                        .entry(cat.to_owned())
                        .or_default()
                        .push(Value::Object(e));
                } else {
                    img_ch.push(Value::Object(e));
                }
            } else {
                unused_img.push((slot, rec.to_vec()));
            }
        }
        let take = |lists: &mut BTreeMap<String, Vec<Value>>, name: &str| {
            lists.remove(name).unwrap_or_default()
        };
        let channels = take(&mut lists, "normal");
        let pms = take(&mut lists, "pms");
        let special = json!({
            "five_mhz": take(&mut lists, "five_mhz"),
            "emg": take(&mut lists, "emg"),
            "wx": take(&mut lists, "wx"),
        });
        let (mut home, mut vhome) = (Vec::new(), Vec::new());
        for i in 0..k.home_count {
            let rec = self.rec(g.off("home")? + i * k.dr)?;
            let df = self.df_at(k.df_home + i)?;
            let band = k.home_names.get(i).copied().unwrap_or_default();
            let mut y = Map::new();
            y.insert("band".into(), band.into());
            y.insert("index".into(), i.into());
            y.extend(self.legacy(rec, Some(df), true)?);
            let mut r = Map::new();
            r.insert("band".into(), band.into());
            r.insert("index".into(), i.into());
            r.extend(self.to_radio(rec, Some(df), None)?);
            let inv = self.to_rt(&r, None, true)?;
            let mut d = object(delta(&Value::Object(inv), &Value::Object(y)));
            d.remove("band");
            d.remove("index");
            if !d.is_empty() {
                let mut head = Map::new();
                head.insert("band".into(), band.into());
                vhome.push(Self::vendor_entry(head, &Value::Object(d), &r));
            }
            home.push(Value::Object(r));
        }
        let blocks = self.blocks()?;
        let st = self.settings()?;
        let (mut other, fimg) = self.other(st.function_image)?;
        other.insert(
            "status_band_memory".into(),
            blocks.status_band_memory.clone(),
        );

        // vendor.rtsystems
        let header = {
            let mut m = Map::new();
            decode_doc("ftx1_rt.header", self.slice(0, k.hdr)?, 0, &mut m)?;
            get_path(&Value::Object(m), "vendor.rtsystems.header")
                .cloned()
                .unwrap_or(Value::Null)
        };
        let common = {
            let mut m = Map::new();
            let o = g.off("common")?;
            decode_doc("ftx1_rt.common", self.slice(o, k.common)?, 0, &mut m)?;
            get_path(&Value::Object(m), "vendor.rtsystems.common")
                .cloned()
                .unwrap_or(Value::Null)
        };
        let mut v = Map::new();
        v.insert("header".into(), header);
        v.insert("common".into(), common);
        v.insert("container".into(), self.container()?);
        v.insert(
            "conversion".into(),
            json!({"radio_country": self.country, "rpt_shifts_hz": self.shifts}),
        );
        v.insert("channels".into(), Value::Array(vch));
        v.insert("home".into(), Value::Array(vhome));
        let unused_docs: Vec<(usize, Vec<u8>)> = (0..k.nslot)
            .filter(|s| !used.contains(s))
            .map(|s| Ok((s, self.rec(g.slot_off(k, s)?)?.to_vec())))
            .collect::<Result<_>>()?;
        v.insert(
            "unused_slot_records".into(),
            runs_json(unused_docs, "first_slot").into(),
        );
        let mut vfo = Vec::new();
        let mut unused_vfo = Vec::new();
        let half = k.vfo_count / 2;
        for i in 0..k.vfo_count {
            let rec = self.rec(g.off("vfo")? + i * k.dr)?;
            if rec[0] & 1 != 0 {
                let mut y = Map::new();
                y.insert("index".into(), i.into());
                y.insert(
                    "number".into(),
                    format!("{}-{}", ['A', 'B'][(i / half).min(1)], i % half + 1).into(),
                );
                y.extend(self.legacy(rec, None, true)?);
                vfo.push(Value::Object(y));
            } else {
                unused_vfo.push((i, rec.to_vec()));
            }
        }
        v.insert("vfo".into(), Value::Array(vfo));
        v.insert(
            "unused_vfo_records".into(),
            runs_json(unused_vfo, "first_index").into(),
        );
        let listed_df: HashSet<usize> = used
            .iter()
            .copied()
            .filter(|&s| s < k.df_home)
            .chain(k.df_home..k.df_home + 5)
            .collect();
        let unused_df: Vec<(usize, Vec<u8>)> = (0..k.df_count)
            .filter(|i| !listed_df.contains(i))
            .map(|i| Ok((i, self.df_at(i)?.to_vec())))
            .collect::<Result<_>>()?;
        v.insert(
            "unused_filter_records".into(),
            runs_json(unused_df, "first_index").into(),
        );
        let mut mi = Map::new();
        let derived: Map<String, Value> = im
            .bits
            .iter()
            .filter(|(key, _)| !["used", "scan_skip", "mgrp"].contains(&key.as_str()))
            .map(|(key, l)| (key.clone(), json!(l)))
            .collect();
        let mut derived = Value::Object(derived);
        let mut extra = Map::new();
        let in_used: HashSet<usize> = used_img.iter().copied().collect();
        // rule derived_bitmaps_follow_slots: derived bits of slots without a listed channel are extra bits, too
        park_unowned_derived(&mut derived, &mut extra, |s| {
            s < k.nimg && in_used.contains(&s)
        })?;
        mi.insert("derived_bits".into(), derived);
        for key in ["used", "scan_skip", "mgrp"] {
            let mut e: Vec<usize> = im
                .bits
                .get(key)
                .into_iter()
                .flatten()
                .copied()
                .filter(|i| !in_used.contains(i) || *i >= k.nimg)
                .collect();
            if key == "used" {
                e.retain(|i| *i >= k.nimg);
            }
            if !e.is_empty() {
                extra.insert(key.into(), json!(e));
            }
        }
        if !extra.is_empty() {
            mi.insert("extra_bits".into(), Value::Object(extra));
        }
        let mut image_home = Vec::new();
        for i in 0..5usize.min(k.home_count) {
            let off = g.image("home")? + i * k.cr;
            let mut m = Map::new();
            m.insert(
                "band".into(),
                k.home_names.get(i).copied().unwrap_or_default().into(),
            );
            m.insert("index".into(), i.into());
            m.extend(self.radio_entry(self.slice(off, k.cr)?)?);
            image_home.push(Value::Object(m));
        }
        v.insert(
            "image".into(),
            json!({
                "state": state,
                "mem_ch_info": mi,
                "channels": img_ch,
                "home": image_home,
                "unused_slot_records": runs_json(unused_img, "first_slot"),
            }),
        );
        v.insert("blocks_rs".into(), blocks.rs.clone());
        for (key, m) in [
            ("settings_image", &st.settings_image),
            ("settings_raw", &st.settings_raw),
            ("function_raw", &st.function_raw),
        ] {
            if !m.is_empty() {
                v.insert(key.into(), Value::Object(m.clone()));
            }
        }
        if !fimg.is_empty() {
            v.insert("fields_image".into(), Value::Object(fimg));
        }
        v.insert("unknown_hex".into(), Value::Array(self.unknown_hex()?));
        let rebuild = json!({
            "header_b64": base64::engine::general_purpose::STANDARD.encode(self.slice(0, k.hdr)?),
            "note": REBUILD_NOTE,
        });
        let mut doc = Map::new();
        doc.insert("radio".into(), "FTX-1".into());
        doc.insert("layout".into(), g.layout.clone().into());
        doc.insert(
            "source".into(),
            json!({"format": FORMAT, "file": {"size": data.len(), "sha256": sha256_hex(data)}, "image_state": state}),
        );
        doc.insert("channels".into(), Value::Array(channels));
        doc.insert("pms".into(), Value::Array(pms));
        doc.insert("special".into(), special);
        doc.insert("home".into(), Value::Array(home));
        doc.insert(
            "memory_info".into(),
            json!({"vfo_l_ch_no": im.vfo_l, "vfo_r_ch_no": im.vfo_r}),
        );
        doc.insert("band_stack".into(), blocks.band_stack);
        doc.insert("pmg".into(), blocks.pmg);
        doc.insert("qmb".into(), blocks.qmb);
        doc.insert("vfo".into(), blocks.vfo);
        doc.insert("settings".into(), Value::Object(st.nested));
        doc.insert("other".into(), Value::Object(other));
        doc.insert("vendor".into(), json!({ "rtsystems": v }));
        Ok((doc, rebuild))
    }
}

/// For the tests: the `other.*` fields held in both copies of a document: `(document key, offset in the program's copy,
/// offset in the image, size)`.
#[cfg(test)]
pub(crate) fn other_locations(
    bytes: &[u8],
    layout: &str,
) -> Result<Vec<(String, usize, usize, usize)>> {
    let rd = Reader::new(bytes, layout, normalise::default_country()?)?;
    let (rs, im) = (rd.locate_other(true)?, rd.locate_other(false)?);
    Ok(rs
        .iter()
        .filter_map(|(dk, (f, base))| {
            let (fi, bi) = im.get(dk)?;
            Some((dk.clone(), base + f.offset, bi + fi.offset, f.size))
        })
        .collect())
}

/// Fields by document key with the absolute offset of the record that holds each.
type OtherFields = BTreeMap<String, (&'static Field, usize)>;

struct Blocks {
    band_stack: Value,
    pmg: Value,
    qmb: Value,
    vfo: Value,
    status_band_memory: Value,
    rs: Value,
}

struct Settings {
    nested: Map<String, Value>,
    settings_image: Map<String, Value>,
    settings_raw: Map<String, Value>,
    function_raw: Map<String, Value>,
    function_image: Map<String, Value>,
}
