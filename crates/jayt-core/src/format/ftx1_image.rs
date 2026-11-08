//! Format `ftx1_image`: the FTX-1 radio image (129,011 bytes in the `new` layout, 117,248 in the `old` one), embedded
//! verbatim in the ADMS-19 container, the RT Systems document and the microSD files. This module decodes the parts of
//! an image that the radio document holds as common sections: the memory channels, HOME, the MEM-CH INFO block and
//! the listing of the bytes a container leaves undecoded. Every offset, count, bit and key comes from `fields.json`;
//! the container modules call [`decode`].
//!
//! Rules that live in code (named where they are used): the document section each slot category goes to, the display
//! label `number` of a slot, and which slots of an image count as listed channels (the MEM-CH INFO `used` bit).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use super::walker::{self, At};
use crate::detect::Detected;
use crate::document::{Decoded, Parsed};
use crate::error::{Error, Result};
use crate::spec::{spec, Layout};

/// The record of a channel (memory, HOME, band stack share it).
const CHANNEL: &str = "ftx1.channel_record";
const MEM_CH_INFO: &str = "ftx1.mem_ch_info";
const FORMAT: &str = "ftx1_image";

/// The container whose undecoded listing a bare image's document uses: a bare image decodes the same sections as the
/// ADMS-19 document (spec/README.md "Bare FTX-1 image").
const LISTING_AS: &str = "ftx1_adms";

/// Parse a bare image (rule `ftx1_image_document`): the radio sections of the ADMS-19 document of the same image, with
/// `source.format` `ftx1_image`, and none of the container's keys. Plain and lossless documents are the same.
pub fn parse(detected: &Detected, bytes: &[u8]) -> Result<Parsed> {
    let layout = layout_of_len(bytes.len())?;
    let dec = decode(bytes, LISTING_AS)?;
    let mut doc = dec.doc;
    doc.insert("radio".into(), detected.radio.clone().into());
    doc.insert("layout".into(), layout.name.clone().into());
    doc.insert(
        "source".into(),
        serde_json::json!({"format": FORMAT, "file": {"size": bytes.len(), "sha256": walker::sha256_hex(bytes)}}),
    );
    walker::set_path(
        &mut doc,
        "vendor.adms19.unused_slot_records",
        Value::Array(dec.unused_slot_records),
    );
    doc.insert("unknown_hex".into(), Value::Array(dec.unknown));
    let slots: Map<String, Value> = dec
        .counts
        .iter()
        .map(|(k, v)| (k.clone(), (*v).into()))
        .collect();
    let info = serde_json::json!({
        "format": FORMAT, "radio": detected.radio, "layout": layout.name, "file_size": bytes.len(),
        "slots_used": slots, "home_count": dec.home_count,
    });
    Ok(
        Parsed::new(detected.clone(), bytes.to_vec()).with_decoded(Decoded {
            plain: Value::Object(doc),
            lossless_extra: Vec::new(),
            info,
            shifts: dec.shifts,
        }),
    )
}

/// Build the bare image back from a parse (R8): the document of the parse through [`encode`], no template.
pub(crate) fn build(parsed: &Parsed) -> Result<Vec<u8>> {
    let d = parsed
        .decoded()
        .ok_or(Error::Unsupported("build of this format"))?;
    encode(&d.plain, None)
}

/// The layout of `ftx1_image` whose size is `len`.
pub fn layout_of_len(len: usize) -> Result<&'static Layout> {
    spec()?
        .format(FORMAT)
        .and_then(|f| f.layouts.iter().find(|l| l.size == len))
        .ok_or_else(|| {
            Error::parse(
                0,
                FORMAT,
                format!("{len} bytes is the size of no layout of {FORMAT}"),
            )
        })
}

/// One slot category of the memory channels (region child of `mem_ch_<layout>`).
#[derive(Debug, Clone)]
pub struct Category {
    /// `normal`, `pms`, `five_mhz`, `emg`, `wx`: the last part of the region key.
    pub name: String,
    pub first_slot: usize,
    pub count: usize,
    pub offset: usize,
}

/// The categories of `layout` in slot order.
pub fn categories(layout: &str) -> Result<Vec<Category>> {
    let s = spec()?;
    let mut first = 0;
    let mut out = Vec::new();
    for r in walker::child_regions(s, &format!("{FORMAT}.mem_ch_{layout}"), layout) {
        let count = r.count.unwrap_or(1);
        out.push(Category {
            name: r.key.rsplit('.').next().unwrap_or_default().to_owned(),
            first_slot: first,
            count,
            offset: r.offset,
        });
        first += count;
    }
    if out.is_empty() {
        return Err(Error::Spec(format!(
            "{FORMAT}: no memory channel categories in layout {layout}"
        )));
    }
    Ok(out)
}

/// Document list of a category (rule in code: Normal -> `channels`, PMS -> `pms`, the rest under `special`).
pub(crate) fn section_path(category: &str) -> String {
    match category {
        "normal" => "channels".to_owned(),
        "pms" => "pms".to_owned(),
        other => format!("special.{other}"),
    }
}

/// Display label of slot `idx` of a category (rule in code, schema `slot_entry.number`): the channel number, L1/U1 to
/// L50/U50, `5MHz-n`, `EMG-n`, `WX-n`.
pub fn slot_label(category: &str, idx: usize) -> String {
    match category {
        "normal" => (idx + 1).to_string(),
        "pms" => format!(
            "{}{}",
            if idx.is_multiple_of(2) { 'L' } else { 'U' },
            idx / 2 + 1
        ),
        "five_mhz" => format!("5MHz-{}", idx + 1),
        "emg" => format!("EMG-{}", idx + 1),
        other => format!("{}-{}", other.to_uppercase(), idx + 1),
    }
}

/// What [`decode`] found.
#[derive(Debug)]
pub struct ImageDecoded {
    /// `channels`, `pms`, `special.*`, `home`, `memory_info` and the vendor part keyed by `doc_key`
    /// (`vendor.adms19.mem_ch_info`, with `extra_bits` when present).
    pub doc: Map<String, Value>,
    /// Runs of unused slots with identical record content (`first_slot`, `count`, `record_hex`).
    pub unused_slot_records: Vec<Value>,
    /// The `unknown_hex` listing of the regions the container leaves undecoded.
    pub unknown: Vec<Value>,
    /// Listed entries per category name.
    pub counts: BTreeMap<String, usize>,
    pub home_count: usize,
    /// Stored band shifts (see [`crate::normalise::band_shifts_of_image`]).
    pub shifts: Option<[i64; 4]>,
}

/// A channel entry of the radio document: the record decoded below `head`, its unnamed bits as `unknown_hex`.
pub(crate) fn entry(rec: &[u8], at: At, head: Map<String, Value>) -> Result<Value> {
    let mut m = head;
    walker::decode_record(CHANNEL, rec, at, &mut m)?;
    if let Some(h) = walker::residual_hex(CHANNEL, rec)? {
        m.insert("unknown_hex".into(), h.into());
    }
    Ok(Value::Object(m))
}

/// Where the derived (`mag_*`) bitmaps of MEM-CH INFO live in a document (the `doc_key` of their fields).
pub(crate) const DERIVED_PATH: &str = "vendor.adms19.mem_ch_info.derived_bits";

/// The document keys of the derived `mag_*` bitmaps of MEM-CH INFO: the bitmap fields of `ftx1.mem_ch_info` whose
/// `doc_key` lies below `derived_bits` and starts with `mag_` (the bitmaps the check rule `bitmap_mag_unused` looks at;
/// the `reserved*` bitmaps are not slot bitmaps and stay as they are).
pub(crate) fn mag_keys() -> Result<Vec<String>> {
    Ok(spec()?
        .fields_of(MEM_CH_INFO)
        .filter(|f| f.ty == "bitmap")
        .filter_map(|f| f.doc_key.as_deref())
        .filter(|k| k.contains("derived_bits.mag_"))
        .filter_map(|k| k.rsplit('.').next().map(str::to_owned))
        .collect())
}

/// Rule `derived_bitmaps_follow_slots`, parse side: the bits of the derived bitmaps `derived` (an object of bit lists)
/// for slots that no listed channel owns (`owned` false: the slot's `used` bit is clear, or the bit is beyond the
/// slots) leave `derived` and go to `extra` under the bitmap's key, so that a build puts them back and a build of an
/// edited document, which has no channel in such a slot, does not.
pub(crate) fn park_unowned_derived(
    derived: &mut Value,
    extra: &mut Map<String, Value>,
    owned: impl Fn(usize) -> bool,
) -> Result<()> {
    for key in mag_keys()? {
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

/// [`park_unowned_derived`] on the derived bitmaps at [`DERIVED_PATH`] of a document under construction.
pub(crate) fn park_unowned_derived_in(
    doc: &mut Map<String, Value>,
    extra: &mut Map<String, Value>,
    owned: impl Fn(usize) -> bool,
) -> Result<()> {
    let mut root = Value::Object(std::mem::take(doc));
    let done = match walker::get_path_mut(&mut root, DERIVED_PATH) {
        Some(d) => park_unowned_derived(d, extra, owned),
        None => Ok(()),
    };
    if let Value::Object(m) = root {
        *doc = m;
    }
    done
}

/// Rule `derived_bitmaps_follow_slots`, build side: the derived bitmaps to write. They start from the document's
/// `derived_bits`, else from what `record` (the MEM-CH INFO bytes of the template, or zeros) holds, lose the bits of
/// slots that have no channel (`owned` false) and gain the `extra` bits of the same key.
pub(crate) fn derived_for_slots(
    record: &[u8],
    at: At,
    doc_derived: Option<&Value>,
    extra: Option<&Value>,
    owned: impl Fn(usize) -> bool,
) -> Result<Value> {
    let mut derived = match doc_derived {
        Some(d) => d.clone(),
        None => {
            let mut m = Map::new();
            walker::decode_record(MEM_CH_INFO, record, at, &mut m)?;
            walker::get_path(&Value::Object(m), DERIVED_PATH)
                .cloned()
                .unwrap_or_else(|| Value::Object(Map::new()))
        }
    };
    let Some(map) = derived.as_object_mut() else {
        return Err(Error::Document(format!("{DERIVED_PATH} is not an object")));
    };
    for key in mag_keys()? {
        let mut set: BTreeSet<usize> = bits_of(map.get(&key).cloned())
            .into_iter()
            .filter(|&b| owned(b))
            .collect();
        set.extend(bits_of(extra.and_then(|e| e.get(&key)).cloned()));
        if !set.is_empty() || map.contains_key(&key) {
            map.insert(
                key,
                Value::Array(set.into_iter().map(Value::from).collect()),
            );
        }
    }
    Ok(derived)
}

/// The bit indexes of a decoded bitmap value.
pub(crate) fn bits_of(v: Option<Value>) -> BTreeSet<usize> {
    match v {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(|x| x.as_u64().map(|n| n as usize))
            .collect(),
        _ => BTreeSet::new(),
    }
}

/// Decode the memory channels, HOME, MEM-CH INFO and the undecoded listing of the `container` document from `image`.
pub fn decode(image: &[u8], container: &str) -> Result<ImageDecoded> {
    let s = spec()?;
    let layout = layout_of_len(image.len())?;
    let lname = layout.name.as_str();
    let rec_size = s.record(CHANNEL).map_or(89, |r| r.size);
    let region = |key: &str| {
        s.region(&format!("{FORMAT}.{key}"))
            .ok_or_else(|| Error::Spec(format!("{FORMAT}.{key} is not a region")))
    };

    // MEM-CH INFO: slot flags, memory_info, the derived bitmaps
    let mi = region("mem_ch_info")?;
    let mut info = Map::new();
    let mi_bytes = image
        .get(mi.offset..mi.offset + mi.size)
        .ok_or_else(|| Error::parse(mi.offset, &mi.key, "image ends before the region"))?;
    walker::decode_record(
        MEM_CH_INFO,
        mi_bytes,
        At::new(mi.offset, &mi.key),
        &mut info,
    )?;
    let used = bits_of(info.remove("used"));
    let scan_skip = bits_of(info.remove("scan_skip"));
    let mgrp = bits_of(info.remove("mgrp"));

    let mut doc = info;
    let cats = categories(lname)?;
    let total: usize = cats.iter().map(|c| c.count).sum();
    let mut counts = BTreeMap::new();
    let mut slot_records: Vec<(usize, &[u8])> = Vec::new();
    for cat in &cats {
        counts.insert(cat.name.clone(), 0);
        let mut list = Vec::new();
        for i in 0..cat.count {
            let slot = cat.first_slot + i;
            let off = cat.offset + i * rec_size;
            let rec = image.get(off..off + rec_size).ok_or_else(|| {
                Error::parse(
                    off,
                    format!("{FORMAT}.mem_ch_{lname}.{}", cat.name),
                    "image ends before the record",
                )
            })?;
            if !used.contains(&slot) {
                slot_records.push((slot, rec));
                continue;
            }
            let mut head = Map::new();
            head.insert("slot".into(), slot.into());
            head.insert("number".into(), slot_label(&cat.name, i).into());
            head.insert("used".into(), true.into());
            head.insert("scan_skip".into(), scan_skip.contains(&slot).into());
            head.insert("mgrp".into(), mgrp.contains(&slot).into());
            let region_key = format!("{FORMAT}.mem_ch_{lname}.{}", cat.name);
            list.push(entry(rec, At::new(off, &region_key), head)?);
            *counts.entry(cat.name.clone()).or_default() += 1;
        }
        // an empty category still has its list
        walker::set_path(&mut doc, &section_path(&cat.name), Value::Array(list));
    }

    // HOME
    let home = region("home")?;
    let bands = s
        .enumeration("ftx1.home_band")
        .ok_or_else(|| Error::Spec("enum ftx1.home_band missing".into()))?;
    let mut home_list = Vec::new();
    for i in 0..home.count.unwrap_or(1) {
        let off = home.offset + i * rec_size;
        let rec = image
            .get(off..off + rec_size)
            .ok_or_else(|| Error::parse(off, &home.key, "image ends before the record"))?;
        let mut head = Map::new();
        let band = bands
            .values
            .iter()
            .find(|v| v.value == i as i64)
            .map_or(Value::from(i), |v| Value::String(v.name.clone()));
        head.insert("band".into(), band);
        head.insert("index".into(), i.into());
        home_list.push(entry(rec, At::new(off, &home.key), head)?);
    }
    let home_count = home_list.len();
    doc.insert("home".into(), Value::Array(home_list));

    // slots no listed channel owns: unlisted bits, kept as extra_bits (padding bits beyond the slots included)
    let mut extra = Map::new();
    for (key, set, owned) in [
        ("used", &used, true),
        ("scan_skip", &scan_skip, false),
        ("mgrp", &mgrp, false),
    ] {
        let list: Vec<Value> = set
            .iter()
            .filter(|&&s| {
                if owned {
                    s >= total
                } else {
                    s >= total || !used.contains(&s)
                }
            })
            .map(|&s| Value::from(s))
            .collect();
        if !list.is_empty() {
            extra.insert(key.into(), Value::Array(list));
        }
    }
    // rule derived_bitmaps_follow_slots: derived bits of slots without a listed channel are extra bits, too
    park_unowned_derived_in(&mut doc, &mut extra, |s| s < total && used.contains(&s))?;
    if !extra.is_empty() {
        walker::set_path(
            &mut doc,
            "vendor.adms19.mem_ch_info.extra_bits",
            Value::Object(extra),
        );
    }

    let unused_slot_records = walker::runs(slot_records.into_iter().map(|(i, r)| (i, r.to_vec())))
        .into_iter()
        .map(|(first, count, rec)| {
            serde_json::json!({"first_slot": first, "count": count, "record_hex": walker::hex(&rec)})
        })
        .collect();

    // the undecoded listing (rule rt_undecoded_listing: zero runs of at least min_zero_run bytes)
    let min_zero = s
        .normalisation_rule("rt_undecoded_listing")
        .and_then(|r| r["params"]["min_zero_run"].as_u64())
        .ok_or_else(|| Error::Spec("rt_undecoded_listing.min_zero_run missing".into()))?
        as usize;
    let mut unknown = Vec::new();
    for r in walker::undecoded_regions(s, FORMAT, lname, container) {
        let name = walker::doc_name(r, lname);
        for (off, len, zero) in walker::segment(image, r.offset, r.offset + r.size, min_zero) {
            unknown.push(walker::unknown_entry(
                &name,
                off,
                &image[off..off + len],
                zero,
            ));
        }
    }

    Ok(ImageDecoded {
        doc,
        unused_slot_records,
        unknown,
        counts,
        home_count,
        shifts: crate::normalise::band_shifts_of_image(image)?,
    })
}

// ------------------------------------------------------------------------------------------------------- encode

/// Import to a bare FTX-1 image (R9): [`encode`] of the document merged with the template.
pub fn import(doc: &Value, template: Option<&[u8]>) -> Result<Vec<u8>> {
    let tpl = template.map(super::ftx1_adms::template_of).transpose()?;
    let merged = super::ftx1_adms::merge_template(doc, tpl.as_ref());
    encode(&merged, tpl.as_ref().and_then(|t| t.image.as_deref()))
}

/// Keys an entry of a channel list or HOME may carry besides the record's own `doc_key`s: the slot bookkeeping of
/// [`decode`] and the derived values `tx_hz`/`tx_derived_by` (ignored on input, rule `tx_derivation`).
const ENTRY_EXTRA: [&str; 10] = [
    "slot",
    "number",
    "used",
    "scan_skip",
    "mgrp",
    "band",
    "index",
    "unknown_hex",
    "tx_hz",
    "tx_derived_by",
];
/// The record of a blank slot: every byte 0xFF (the `frequency not set` placeholder of `check.json`; the unused slots of the
/// vendor program's files). Used for a slot the document neither lists nor describes in `unused_slot_records`.
const BLANK_BYTE: u8 = 0xFF;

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

/// The `doc_key`s a channel entry may carry, found by decoding a zero record.
pub(crate) fn entry_keys() -> Result<BTreeSet<String>> {
    let mut m = Map::new();
    walker::decode_record(
        CHANNEL,
        &vec![0u8; spec()?.record(CHANNEL).map_or(89, |r| r.size)],
        At::new(0, CHANNEL),
        &mut m,
    )?;
    let mut keys = BTreeSet::new();
    leaf_paths(&m, "", &mut keys);
    Ok(keys)
}

/// Refuse a key of an entry that no field of the record owns (a typo must not be dropped silently).
pub(crate) fn check_entry_keys(e: &Value, known: &BTreeSet<String>, prefix: &str) -> Result<()> {
    let Value::Object(m) = e else {
        return Err(Error::Document(format!(
            "{prefix}: an entry must be an object"
        )));
    };
    for (k, v) in m {
        let p = if prefix.is_empty() {
            if ENTRY_EXTRA.contains(&k.as_str()) {
                continue;
            }
            k.clone()
        } else {
            format!("{prefix}.{k}")
        };
        if known.contains(&p) {
            continue;
        }
        if v.is_object() && known.iter().any(|x| x.starts_with(&format!("{p}."))) {
            check_entry_keys(v, known, &p)?;
        } else {
            return Err(Error::Document(format!(
                "{p}: no field of the channel record has this key"
            )));
        }
    }
    Ok(())
}

/// The slot an entry of category `cat` describes: its `slot`, else the position its `number` label names.
fn entry_slot(cat: &Category, e: &Value) -> Result<usize> {
    let slot = if let Some(n) = e.get("slot").and_then(Value::as_u64) {
        n as usize
    } else if let Some(label) = e.get("number").and_then(Value::as_str) {
        (0..cat.count)
            .find(|&i| slot_label(&cat.name, i) == label)
            .map(|i| cat.first_slot + i)
            .ok_or_else(|| {
                Error::Document(format!("{}: no slot is labelled {label:?}", cat.name))
            })?
    } else {
        return Err(Error::Document(format!(
            "{}: an entry needs a slot or a number",
            cat.name
        )));
    };
    if slot < cat.first_slot || slot >= cat.first_slot + cat.count {
        return Err(Error::Document(format!(
            "{}: slot {slot} is outside {}..{}",
            cat.name,
            cat.first_slot,
            cat.first_slot + cat.count
        )));
    }
    Ok(slot)
}

fn bit_list(v: Option<&Value>) -> BTreeSet<usize> {
    bits_of(v.cloned())
}

/// The layout a document is for: `layout` by name, else the size of the template image, else the image length of the
/// container facts.
fn layout_for(doc: &Value, base: Option<&[u8]>) -> Result<&'static Layout> {
    let s = spec()?;
    if let Some(name) = doc.get("layout").and_then(Value::as_str) {
        return s
            .format(FORMAT)
            .and_then(|f| f.layouts.iter().find(|l| l.name == name))
            .ok_or_else(|| {
                Error::Document(format!("layout {name:?} is not a layout of {FORMAT}"))
            });
    }
    if let Some(b) = base {
        return layout_of_len(b.len());
    }
    if let Some(n) =
        walker::get_path(doc, "vendor.adms19.container.image_length").and_then(Value::as_u64)
    {
        return layout_of_len(n as usize);
    }
    Err(Error::Document(
        "the document names no layout and no template image gives one".into(),
    ))
}

/// Build the radio image of a document (R9 import): the inverse of [`decode`] for the memory channels, HOME and the
/// MEM-CH INFO block, plus the `unknown_hex` ranges. `base` is the image of the template, if one was given.
///
/// Rules (each is the inverse of a rule of [`decode`], or a merge rule named here):
///
/// * the image starts as the template image, else as zeros; the `unknown_hex` entries (`zero`, or `unknown_hex` hex)
///   are written at their `offset` (`sha256` of a zero piece is derived and ignored); ranges the document does not list
///   keep the template's bytes;
/// * a listed channel (any of `channels`, `pms`, `special.*`) is encoded into its slot; keys the entry lacks keep the
///   template's record of the slot, and without a template a missing key is a document error; an unknown key is a
///   document error; `unknown_hex` of the entry restores the bits no field names (absent: zero); `tx_hz` and
///   `tx_derived_by` are ignored;
/// * a slot with no entry takes its record from `vendor.adms19.unused_slot_records`, else the blank record (0xFF);
/// * the MEM-CH INFO bitmaps `used`, `scan_skip`, `mgrp` are rebuilt from the entries (`used` unless the entry says
///   `used: false`) plus `vendor.adms19.mem_ch_info.extra_bits`; `memory_info` and the derived bitmaps come from the
///   document, else from the template, else zero;
/// * HOME entries are matched by `index` (else by position); without a template all of them must be there.
pub fn encode(doc: &Value, base: Option<&[u8]>) -> Result<Vec<u8>> {
    let s = spec()?;
    if let Some(r) = doc.get("radio").and_then(Value::as_str) {
        if r != "FTX-1" {
            return Err(Error::Document(format!(
                "a {FORMAT} image is for the FTX-1, the document is for {r}"
            )));
        }
    }
    let layout = layout_for(doc, base)?;
    let lname = layout.name.as_str();
    let rec_size = s.record(CHANNEL).map_or(89, |r| r.size);
    let mut image = match base {
        Some(b) if b.len() == layout.size => b.to_vec(),
        Some(b) => {
            return Err(Error::Document(format!(
                "the template image has {} bytes, layout {lname} needs {}",
                b.len(),
                layout.size
            )))
        }
        None => vec![0u8; layout.size],
    };
    let strict = base.is_none();
    let region = |key: &str| {
        s.region(&format!("{FORMAT}.{key}"))
            .ok_or_else(|| Error::Spec(format!("{FORMAT}.{key} is not a region")))
    };

    // the undecoded listing
    walker::apply_unknown_hex(&mut image, doc.get("unknown_hex"), 0)?;

    // channel entries by slot
    let known = entry_keys()?;
    let cats = categories(lname)?;
    let total: usize = cats.iter().map(|c| c.count).sum();
    let mut entries: BTreeMap<usize, &Value> = BTreeMap::new();
    for cat in &cats {
        match walker::get_path(doc, &section_path(&cat.name)) {
            None => {}
            Some(Value::Array(list)) => {
                for e in list {
                    let slot = entry_slot(cat, e)?;
                    if entries.insert(slot, e).is_some() {
                        return Err(Error::Document(format!("slot {slot} is listed twice")));
                    }
                }
            }
            Some(_) => {
                return Err(Error::Document(format!(
                    "{} must be a list",
                    section_path(&cat.name)
                )))
            }
        }
    }
    let mut unused: BTreeMap<usize, Vec<u8>> = BTreeMap::new();
    if let Some(runs) = walker::get_path(doc, "vendor.adms19.unused_slot_records") {
        for r in runs.as_array().map_or(&[][..], Vec::as_slice) {
            let first = r.get("first_slot").and_then(Value::as_u64);
            let count = r.get("count").and_then(Value::as_u64);
            let rec = r
                .get("record_hex")
                .and_then(Value::as_str)
                .and_then(walker::from_hex)
                .filter(|b| b.len() == rec_size);
            let (Some(first), Some(count), Some(rec)) = (first, count, rec) else {
                return Err(Error::Document(
                    "unused_slot_records: each run needs first_slot, count and record_hex".into(),
                ));
            };
            if first
                .checked_add(count)
                .is_none_or(|end| end > total as u64)
            {
                return Err(Error::Document(format!(
                    "unused_slot_records: first_slot {first} and count {count} reach beyond the last of {total} slots"
                )));
            }
            for slot in first as usize..(first + count) as usize {
                unused.insert(slot, rec.clone());
            }
        }
    }

    // MEM-CH INFO bitmaps from the entries
    let extra = |key: &str| {
        bit_list(walker::get_path(
            doc,
            &format!("vendor.adms19.mem_ch_info.extra_bits.{key}"),
        ))
    };
    let (mut used, mut scan_skip, mut mgrp) = (extra("used"), extra("scan_skip"), extra("mgrp"));
    for (&slot, e) in &entries {
        let flag = |k: &str, default: bool| e.get(k).and_then(Value::as_bool).unwrap_or(default);
        if flag("used", true) {
            used.insert(slot);
        }
        if flag("scan_skip", false) {
            scan_skip.insert(slot);
        }
        if flag("mgrp", false) {
            mgrp.insert(slot);
        }
    }
    if let Some(&bad) = used.iter().chain(&scan_skip).chain(&mgrp).max() {
        let bits = walker::plans()?
            .field("ftx1.mem_ch_info.used")
            .map_or(1128, |f| f.size * 8);
        if bad >= bits {
            return Err(Error::Document(format!(
                "slot bit {bad} is outside the {bits} bits of the MEM-CH INFO bitmaps"
            )));
        }
    }
    let list = |set: &BTreeSet<usize>| Value::Array(set.iter().map(|&b| Value::from(b)).collect());
    let mut info = Map::new();
    info.insert("used".into(), list(&used));
    info.insert("scan_skip".into(), list(&scan_skip));
    info.insert("mgrp".into(), list(&mgrp));
    if let Some(m) = doc.get("memory_info") {
        info.insert("memory_info".into(), m.clone());
    }
    let mi = region("mem_ch_info")?;
    let mi_buf = image
        .get_mut(mi.offset..mi.offset + mi.size)
        .ok_or_else(|| Error::parse(mi.offset, &mi.key, "image ends before the region"))?;
    // rule derived_bitmaps_follow_slots: a slot without a channel has no bit in a derived bitmap
    let slot_total: usize = cats.iter().map(|c| c.count).sum();
    let derived = derived_for_slots(
        mi_buf,
        At::new(mi.offset, &mi.key),
        walker::get_path(doc, DERIVED_PATH),
        walker::get_path(doc, "vendor.adms19.mem_ch_info.extra_bits"),
        |s| s < slot_total && used.contains(&s),
    )?;
    walker::set_path(&mut info, DERIVED_PATH, derived);
    walker::encode_record(
        MEM_CH_INFO,
        &Value::Object(info),
        mi_buf,
        0,
        walker::EncodeOptions::KEEP,
    )?;

    // the memory channels
    for cat in &cats {
        for i in 0..cat.count {
            let slot = cat.first_slot + i;
            let off = cat.offset + i * rec_size;
            let dst = image.get_mut(off..off + rec_size).ok_or_else(|| {
                Error::parse(
                    off,
                    format!("{FORMAT}.mem_ch_{lname}.{}", cat.name),
                    "image ends before the record",
                )
            })?;
            if let Some(e) = entries.get(&slot) {
                check_entry_keys(e, &known, "")?;
                encode_entry(e, dst, strict)?;
            } else if let Some(rec) = unused.get(&slot) {
                dst.copy_from_slice(rec);
            } else {
                dst.fill(BLANK_BYTE);
            }
        }
    }
    debug_assert!(total <= 1128);

    // HOME
    let home = region("home")?;
    let list = match doc.get("home") {
        None => &[][..],
        Some(Value::Array(a)) => a.as_slice(),
        Some(_) => return Err(Error::Document("home must be a list".into())),
    };
    let mut by_index: BTreeMap<usize, &Value> = BTreeMap::new();
    for (pos, e) in list.iter().enumerate() {
        let idx = e
            .get("index")
            .and_then(Value::as_u64)
            .map_or(pos, |n| n as usize);
        if by_index.insert(idx, e).is_some() {
            return Err(Error::Document(format!("HOME entry {idx} is listed twice")));
        }
    }
    for i in 0..home.count.unwrap_or(1) {
        let off = home.offset + i * rec_size;
        let dst = image
            .get_mut(off..off + rec_size)
            .ok_or_else(|| Error::parse(off, &home.key, "image ends before the record"))?;
        match by_index.get(&i) {
            Some(e) => {
                check_entry_keys(e, &known, "")?;
                encode_entry(e, dst, strict)?;
            }
            None if strict => {
                return Err(Error::Document(format!(
                    "home has no entry {i} and no template supplies one"
                )))
            }
            None => {}
        }
    }
    Ok(image)
}

/// Encode one channel entry into the record bytes `rec` (the template's record, or zeros without a template).
pub(crate) fn encode_entry(e: &Value, rec: &mut [u8], strict: bool) -> Result<()> {
    if strict {
        rec.fill(0);
    }
    walker::encode_record(
        CHANNEL,
        e,
        rec,
        0,
        if strict {
            walker::EncodeOptions::STRICT
        } else {
            walker::EncodeOptions::KEEP
        },
    )?;
    walker::apply_residual(CHANNEL, rec, e.get("unknown_hex").and_then(Value::as_str))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn blank_image() -> Vec<u8> {
        let mut img = vec![0u8; 129_011];
        for c in categories("new").unwrap() {
            img[c.offset..c.offset + c.count * 89].fill(0xFF);
        }
        img
    }

    #[test]
    fn layouts_and_categories_come_from_the_spec() {
        assert_eq!(layout_of_len(129_011).unwrap().name, "new");
        assert_eq!(layout_of_len(117_248).unwrap().name, "old");
        assert!(layout_of_len(5).is_err());
        let c = categories("new").unwrap();
        let names: Vec<_> = c
            .iter()
            .map(|c| (c.name.as_str(), c.first_slot, c.count))
            .collect();
        assert_eq!(
            names,
            [
                ("normal", 0, 999),
                ("pms", 999, 100),
                ("five_mhz", 1099, 15),
                ("emg", 1114, 1),
                ("wx", 1115, 10)
            ]
        );
        assert!(categories("nope").is_err());
        assert!(parse(
            &Detected {
                format: FORMAT.into(),
                layout: "new".into(),
                radio: "FTX-1".into(),
                size: 0,
                image_state: None,
                sd_kind: None,
                notes: vec![]
            },
            &[]
        )
        .is_err());
    }

    #[test]
    fn a_bare_image_parses_exports_and_builds_back_in_both_layouts() {
        for (img, layout) in [
            (blank_image(), "new"),
            (
                {
                    let mut o = vec![0u8; 117_248];
                    for c in categories("old").unwrap() {
                        o[c.offset..c.offset + c.count * 89].fill(0xFF);
                    }
                    o
                },
                "old",
            ),
        ] {
            let d = crate::detect(&img).unwrap();
            assert_eq!(d.format, FORMAT);
            let p = parse(&d, &img).unwrap();
            let doc = p.export(crate::ExportOptions::default()).unwrap();
            assert_eq!(doc["source"]["format"], FORMAT);
            assert_eq!(doc["source"]["file"]["size"], img.len());
            assert_eq!(doc["layout"], layout);
            assert!(doc.get("model_code").is_none());
            assert!(doc["vendor"]["adms19"].get("container").is_none());
            assert_eq!(p.info().unwrap()["file_size"], img.len());
            assert_eq!(p.build().unwrap(), img);
            // the plain document, with no template, builds the same bytes
            assert_eq!(encode(&doc, None).unwrap(), img);
        }
        // a parse that decoded nothing cannot build
        let d = crate::detect(&blank_image()).unwrap();
        assert!(build(&Parsed::new(d, blank_image())).is_err());
    }

    #[test]
    fn labels() {
        assert_eq!(slot_label("normal", 0), "1");
        assert_eq!(slot_label("pms", 0), "L1");
        assert_eq!(slot_label("pms", 1), "U1");
        assert_eq!(slot_label("pms", 99), "U50");
        assert_eq!(slot_label("five_mhz", 2), "5MHz-3");
        assert_eq!(slot_label("emg", 0), "EMG-1");
        assert_eq!(slot_label("wx", 9), "WX-10");
        assert_eq!(section_path("emg"), "special.emg");
    }

    #[test]
    fn an_empty_image_has_empty_lists_and_one_run_of_unused_slots() {
        let d = decode(&blank_image(), "ftx1_adms").unwrap();
        assert_eq!(d.doc["channels"], json!([]));
        assert_eq!(d.doc["special"]["wx"], json!([]));
        assert_eq!(d.home_count, 5);
        assert_eq!(d.unused_slot_records.len(), 1);
        assert_eq!(d.unused_slot_records[0]["count"], json!(1125));
        assert!(d.unknown.iter().all(|e| e["zero"] == json!(true)));
        assert_eq!(d.shifts, None);
    }

    #[test]
    fn a_used_slot_is_listed_with_flags_and_unlisted_bits_are_extra() {
        let mut img = blank_image();
        let mi = spec()
            .unwrap()
            .region("ftx1_image.mem_ch_info")
            .unwrap()
            .offset;
        let c = &categories("new").unwrap()[1]; // pms
        img[c.offset..c.offset + 89].fill(0);
        img[c.offset + 55..c.offset + 59].copy_from_slice(&144_000_000u32.to_be_bytes());
        img[c.offset + 83] = 0; // keep tx word zero
        img[mi + 4 + 124] |= 1 << 7; // used bit 999
        img[mi + 4 + 140] |= 1 << 5; // used bit 1125: padding
        img[mi + 145] |= 1 << 1; // scan_skip bit 1: slot unused -> extra
        img[c.offset + 1] |= 0x10; // an unnamed bit -> unknown_hex
        let d = decode(&img, "ftx1_adms").unwrap();
        let pms = d.doc["pms"].as_array().unwrap();
        assert_eq!(pms.len(), 1);
        assert_eq!(pms[0]["slot"], json!(999));
        assert_eq!(pms[0]["number"], json!("L1"));
        assert_eq!(pms[0]["freq_hz"], json!(144_000_000));
        assert!(pms[0]["unknown_hex"].is_string());
        assert_eq!(
            d.doc["vendor"]["adms19"]["mem_ch_info"]["extra_bits"],
            json!({"used": [1125], "scan_skip": [1]})
        );
        assert_eq!(d.counts["pms"], 1);
        assert_eq!(d.unused_slot_records.len(), 2);
    }

    #[test]
    fn a_short_image_is_a_parse_error() {
        assert!(decode(&[0u8; 100], "ftx1_adms").is_err());
        let mut img = blank_image();
        img.truncate(129_011);
        assert!(decode(&img, "x").is_ok());
    }

    // ---- encode

    fn doc_of(img: &[u8]) -> Value {
        let d = decode(img, "ftx1_adms").unwrap();
        let mut doc = d.doc;
        doc.insert("radio".into(), "FTX-1".into());
        doc.insert("layout".into(), "new".into());
        walker::set_path(
            &mut doc,
            "vendor.adms19.unused_slot_records",
            Value::Array(d.unused_slot_records),
        );
        doc.insert("unknown_hex".into(), Value::Array(d.unknown));
        Value::Object(doc)
    }

    fn used_image() -> Vec<u8> {
        let mut img = blank_image();
        let mi = spec()
            .unwrap()
            .region("ftx1_image.mem_ch_info")
            .unwrap()
            .offset;
        let cats = categories("new").unwrap();
        for (ci, slot) in [(0usize, 3usize), (1, 999 + 1), (3, 1114)] {
            let c = &cats[ci];
            let off = c.offset + (slot - c.first_slot) * 89;
            img[off..off + 89].fill(0);
            img[off + 55..off + 59].copy_from_slice(&144_000_000u32.to_be_bytes());
            img[off + 1] |= 0x10;
            img[mi + 4 + slot / 8] |= 1 << (slot % 8);
        }
        img[mi + 145] |= 1; // scan_skip bit 0 of an unused slot: extra_bits
        img
    }

    #[test]
    fn a_decoded_image_encodes_to_itself() {
        for img in [blank_image(), used_image()] {
            let doc = doc_of(&img);
            assert_eq!(encode(&doc, None).unwrap(), img);
            // with the image as the template, too
            assert_eq!(encode(&doc, Some(&img)).unwrap(), img);
            assert_eq!(import(&doc, Some(&img)).unwrap(), img);
        }
    }

    #[test]
    fn entries_are_found_by_slot_or_by_label_and_unknown_keys_are_refused() {
        let img = used_image();
        let doc = doc_of(&img);
        let mut by_label = doc.clone();
        by_label["channels"][0]
            .as_object_mut()
            .unwrap()
            .remove("slot");
        assert_eq!(encode(&by_label, None).unwrap(), img);
        let mut no_id = doc.clone();
        let e = no_id["channels"][0].as_object_mut().unwrap();
        e.remove("slot");
        e.remove("number");
        assert!(encode(&no_id, None).is_err());
        let mut wrong_label = by_label.clone();
        wrong_label["channels"][0]["number"] = json!("nope");
        assert!(encode(&wrong_label, None).is_err());
        let mut out_of_range = doc.clone();
        out_of_range["channels"][0]["slot"] = json!(999);
        assert!(encode(&out_of_range, None).is_err());
        let mut typo = doc.clone();
        typo["channels"][0]["freq_hz_"] = json!(1);
        assert!(encode(&typo, None).is_err());
        let mut nested = doc.clone();
        nested["channels"][0]["modes"]["SSB"]["nope"] = json!(1);
        assert!(encode(&nested, None).is_err());
        let mut obj = doc.clone();
        obj["channels"][0] = json!(5);
        assert!(encode(&obj, None).is_err());
        // derived keys are ignored
        let mut derived = doc.clone();
        derived["channels"][0]["tx_hz"] = json!(1);
        derived["channels"][0]["tx_derived_by"] = json!("x");
        assert_eq!(encode(&derived, None).unwrap(), img);
        // a used:false entry is written but not marked used
        let mut unused = doc.clone();
        unused["channels"][0]["used"] = json!(false);
        let out = encode(&unused, None).unwrap();
        assert_ne!(out, img);
        assert_eq!(decode(&out, "x").unwrap().counts["normal"], 0);
    }

    #[test]
    fn document_errors_of_the_image_encoder() {
        let img = used_image();
        let doc = doc_of(&img);
        let bad = |f: &dyn Fn(&mut Value)| {
            let mut d = doc.clone();
            f(&mut d);
            assert!(encode(&d, None).is_err());
        };
        bad(&|d| d["radio"] = json!("FT-3185"));
        bad(&|d| d["layout"] = json!("nope"));
        bad(&|d| d["channels"] = json!(5));
        bad(&|d| d["home"] = json!(5));
        bad(&|d| d["unknown_hex"] = json!(5));
        bad(&|d| d["unknown_hex"][0]["offset"] = json!(10_000_000));
        bad(&|d| d["unknown_hex"][0] = json!({"length": 1}));
        bad(&|d| d["unknown_hex"][0] = json!({"offset": 0}));
        bad(&|d| d["unknown_hex"][0] = json!({"offset": 0, "length": 2, "unknown_hex": "00"}));
        bad(&|d| d["vendor"]["adms19"]["unused_slot_records"][0]["record_hex"] = json!("00"));
        // a run beyond the last slot is refused, not dropped
        bad(&|d| d["vendor"]["adms19"]["unused_slot_records"][0]["count"] = json!(100_000));
        bad(&|d| d["vendor"]["adms19"]["mem_ch_info"]["extra_bits"] = json!({"used": [5000]}));
        bad(&|d| {
            let e = d["home"][1].clone();
            d["home"].as_array_mut().unwrap().push(e);
            d["home"][5]["index"] = json!(1);
        });
        bad(&|d| {
            let e = d["channels"][0].clone();
            d["channels"].as_array_mut().unwrap().push(e);
        });
        // no layout at all
        let mut d = doc.clone();
        d.as_object_mut().unwrap().remove("layout");
        assert!(encode(&d, None).is_err());
        d["vendor"]["adms19"]["container"] = json!({"image_length": 129_011});
        assert_eq!(encode(&d, None).unwrap(), img);
        // home needs all entries without a template; a template fills in
        let mut few = doc.clone();
        few["home"] = json!([]);
        assert!(encode(&few, None).is_err());
        assert_eq!(encode(&few, Some(&img)).unwrap(), img);
        // a template of the wrong size
        assert!(encode(&doc, Some(&[0u8; 117_248])).is_err());
        // the old layout comes from the template size
        let mut old = doc.clone();
        old.as_object_mut().unwrap().remove("layout");
        assert!(encode(&old, Some(&[0u8; 5])).is_err());
    }

    #[test]
    fn a_slot_nobody_describes_is_the_blank_record() {
        let img = used_image();
        let mut doc = doc_of(&img);
        doc["channels"] = json!([]);
        doc["vendor"]["adms19"]["unused_slot_records"] = json!([]);
        doc["unknown_hex"] = json!([]);
        let out = encode(&doc, None).unwrap();
        let c = &categories("new").unwrap()[0];
        assert!(out[c.offset..c.offset + 89].iter().all(|&b| b == 0xFF));
        // the template's bytes for ranges the document does not list stay
        let out = encode(&doc, Some(&img)).unwrap();
        let mgmt = spec()
            .unwrap()
            .region("ftx1_image.mgmt")
            .map(|r| r.offset)
            .unwrap_or(0);
        assert_eq!(out[mgmt], img[mgmt]);
    }

    // ---- rule derived_bitmaps_follow_slots

    fn bit_offset(key: &str, slot: usize) -> (usize, u8) {
        let s = spec().unwrap();
        let mi = s.region("ftx1_image.mem_ch_info").unwrap().offset;
        let f = s
            .fields
            .iter()
            .find(|f| f.key == format!("ftx1.mem_ch_info.{key}"))
            .unwrap();
        (mi + f.offset + slot / 8, 1 << (slot % 8))
    }

    fn bit(img: &[u8], key: &str, slot: usize) -> bool {
        let (o, m) = bit_offset(key, slot);
        img[o] & m != 0
    }

    fn set_bit(img: &mut [u8], key: &str, slot: usize) {
        let (o, m) = bit_offset(key, slot);
        img[o] |= m;
    }

    /// `used_image` (used slots 3, 1000 and 1114) with the derived bitmaps the vendor program would write.
    fn magnitude_image() -> Vec<u8> {
        let mut img = used_image();
        for slot in [3, 1000, 1114] {
            set_bit(&mut img, "mag_all", slot);
        }
        set_bit(&mut img, "mag_vhf", 3);
        set_bit(&mut img, "mag_uhf", 1000);
        img
    }

    fn delete(doc: &mut Value, list: &str, slot: i64) {
        doc[list]
            .as_array_mut()
            .unwrap()
            .retain(|e| e["slot"] != json!(slot));
    }

    #[test]
    fn the_derived_bitmaps_are_the_mag_fields_of_the_spec() {
        assert_eq!(
            mag_keys().unwrap(),
            ["mag_all", "mag_hf", "mag_50", "mag_air", "mag_vhf", "mag_uhf", "mag_mgrp"]
        );
    }

    #[test]
    fn a_deleted_channel_loses_its_bits_in_every_derived_bitmap() {
        let img = magnitude_image();
        let mut doc = doc_of(&img);
        assert_eq!(encode(&doc, Some(&img)).unwrap(), img);
        delete(&mut doc, "channels", 3);
        for template in [Some(&img[..]), None] {
            let out = encode(&doc, template).unwrap();
            for key in mag_keys().unwrap() {
                assert!(!bit(&out, &key, 3), "{key} {}", template.is_some());
            }
            assert!(!bit(&out, "used", 3));
            // the record of the slot is the blank record
            let c = &categories("new").unwrap()[0];
            assert!(out[c.offset + 3 * 89..c.offset + 4 * 89]
                .iter()
                .all(|&b| b == 0xFF));
            // the other slots keep their bits (the document lists them)
            assert!(bit(&out, "mag_all", 1000) && bit(&out, "mag_uhf", 1000));
            assert!(bit(&out, "mag_all", 1114));
        }
        // the file checks clean
        let out = encode(&doc, Some(&img)).unwrap();
        assert!(crate::check::check(&out)
            .unwrap()
            .iter()
            .all(|f| f.rule != "bitmap_mag_unused"));
    }

    #[test]
    fn a_plain_document_builds_on_the_derived_bitmaps_of_the_template_without_the_deleted_slot() {
        let img = magnitude_image();
        let mut doc = doc_of(&img);
        doc["vendor"] = json!({});
        delete(&mut doc, "channels", 3);
        let out = encode(&doc, Some(&img)).unwrap();
        assert!(!bit(&out, "mag_all", 3) && !bit(&out, "mag_vhf", 3));
        assert!(
            bit(&out, "mag_all", 1000) && bit(&out, "mag_uhf", 1000) && bit(&out, "mag_all", 1114)
        );
        assert!(crate::check::check(&out)
            .unwrap()
            .iter()
            .all(|f| f.rule != "bitmap_mag_unused"));
        // without a template nothing is left to carry
        let out = encode(&doc, None).unwrap();
        assert!(!bit(&out, "mag_all", 1000));
    }

    #[test]
    fn a_derived_bit_of_a_slot_without_a_channel_in_the_file_is_kept_as_an_extra_bit() {
        let mut img = magnitude_image();
        set_bit(&mut img, "mag_all", 50); // the vendor program disagrees with itself: kept
        set_bit(&mut img, "mag_hf", 1127); // padding
        let mut doc = doc_of(&img);
        let info = doc["vendor"]["adms19"]["mem_ch_info"].clone();
        assert_eq!(info["extra_bits"]["mag_all"], json!([50]));
        assert_eq!(info["extra_bits"]["mag_hf"], json!([1127]));
        assert_eq!(info["derived_bits"]["mag_all"], json!([3, 1000, 1114]));
        assert_eq!(encode(&doc, Some(&img)).unwrap(), img);
        let bare = encode(&doc, None).unwrap();
        assert!(bit(&bare, "mag_all", 50));
        // with the channel deleted the parked bits stay: they were never the channel's
        delete(&mut doc, "channels", 3);
        let out = encode(&doc, Some(&img)).unwrap();
        assert!(bit(&out, "mag_all", 50) && bit(&out, "mag_hf", 1127) && !bit(&out, "mag_all", 3));
    }

    #[test]
    fn derived_bits_that_are_not_an_object_are_refused() {
        let img = magnitude_image();
        let mut doc = doc_of(&img);
        doc["vendor"]["adms19"]["mem_ch_info"]["derived_bits"] = json!([1]);
        assert!(encode(&doc, Some(&img)).is_err());
    }
}
