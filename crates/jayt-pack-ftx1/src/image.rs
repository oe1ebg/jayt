//! Format `ftx1_image`: the FTX-1 radio image in its `old` and `new` layouts: the memory channels, HOME, the MEM-CH
//! INFO block and the listing of the bytes left undecoded. Every offset, count, bit and key comes from the spec. The
//! rules are those of the core library's module of the same name, without a template.
//!
//! Rules that live in code (named where they are used): the document section each slot category goes to, the display
//! label `number` of a slot, and which slots of an image count as listed channels (the MEM-CH INFO `used` bit).

use std::collections::{BTreeMap, BTreeSet};

use rigpack_codec::format::walker::{
    apply_unknown_hex, doc_name, from_hex, get_path, hex, runs, segment, set_path, sha256_hex,
    undecoded_regions, unknown_entry, At, Codec, EncodeOptions,
};
use rigpack_codec::{Decoded, Detected, Error, FieldTypes, Parsed, Result, Secrets};
use serde_json::{Map, Value};

use crate::normalise;
use crate::spec::{pack_spec, Region};

/// The record of a channel (memory, HOME, band stack share it).
pub(crate) const CHANNEL: &str = "ftx1.channel_record";
pub(crate) const MEM_CH_INFO: &str = "ftx1.mem_ch_info";
pub(crate) const FORMAT: &str = "ftx1_image";

/// The codec of the pack: its spec and no field types of its own (every field is of a built-in type).
pub(crate) fn codec() -> Codec<'static> {
    Codec::new(pack_spec(), FieldTypes::NONE)
}

/// A bare image is detected by the size of a layout.
pub(crate) fn detect(bytes: &[u8]) -> Option<Detected> {
    let f = pack_spec().format(FORMAT)?;
    let layout = f.layouts.iter().find(|l| l.size == bytes.len())?;
    let mut d = Detected::new(FORMAT, &layout.name, f.radio.clone(), bytes.len());
    d.pack = crate::PACK_ID.to_owned();
    Some(d)
}

pub(crate) fn region(key: &str) -> Result<&'static Region> {
    pack_spec()
        .region(&format!("{FORMAT}.{key}"))
        .ok_or_else(|| Error::Spec(format!("{FORMAT}.{key} is not a region")))
}

pub(crate) fn record_size() -> Result<usize> {
    pack_spec()
        .record(CHANNEL)
        .map(|r| r.size)
        .ok_or_else(|| Error::Spec(format!("record {CHANNEL} missing")))
}

/// The part of a radio document that an image supplies, with the facts `info` needs.
pub(crate) struct ImageDocument {
    /// Everything but `radio`, `layout`, `source` and what a container adds.
    pub doc: Map<String, Value>,
    pub layout: String,
    /// Listed entries per category name.
    pub slots: Map<String, Value>,
    pub home_count: usize,
}

/// Decode `image`, which lies at offset `base` of its file; `container` names the undecoded listing.
pub(crate) fn document(image: &[u8], container: &str, base: usize) -> Result<ImageDocument> {
    let layout = layout_of_len(image.len())?.0;
    let dec = decode(image, container, base)?;
    let mut doc = dec.doc;
    set_path(
        &mut doc,
        "vendor.adms19.unused_slot_records",
        Value::Array(dec.unused_slot_records),
    );
    doc.insert("unknown_hex".into(), Value::Array(dec.unknown));
    normalise::apply_tx(&mut doc, image)?;
    let slots: Map<String, Value> = dec
        .counts
        .iter()
        .map(|(k, v)| (k.clone(), (*v).into()))
        .collect();
    Ok(ImageDocument {
        doc,
        layout,
        slots,
        home_count: dec.home_count,
    })
}

/// Parse a bare image (rule `ftx1_image_document`). Plain and lossless documents are the same.
pub(crate) fn parse(detected: &Detected, bytes: &[u8]) -> Result<Parsed> {
    let listing = normalise::params("ftx1_image_document")?["listing_container"]
        .as_str()
        .ok_or_else(|| Error::Spec("ftx1_image_document.listing_container missing".into()))?;
    let img = document(bytes, listing, 0)?;
    let layout = img.layout;
    let mut doc = img.doc;
    doc.insert("radio".into(), detected.radio.clone().into());
    doc.insert("layout".into(), layout.clone().into());
    doc.insert(
        "source".into(),
        serde_json::json!({"format": FORMAT, "file": {"size": bytes.len(), "sha256": sha256_hex(bytes)}}),
    );
    let info = serde_json::json!({
        "format": FORMAT, "radio": detected.radio, "layout": layout, "file_size": bytes.len(),
        "slots_used": img.slots, "home_count": img.home_count,
    });
    Ok(
        Parsed::new(detected.clone(), bytes.to_vec()).with_decoded(Decoded {
            plain: Value::Object(doc),
            lossless_extra: Vec::new(),
            info,
            secrets: Secrets::new(),
        }),
    )
}

/// `(name, size)` of the layout of `ftx1_image` whose size is `len`.
pub(crate) fn layout_of_len(len: usize) -> Result<(String, usize)> {
    pack_spec()
        .format(FORMAT)
        .and_then(|f| f.layouts.iter().find(|l| l.size == len))
        .map(|l| (l.name.clone(), l.size))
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
pub(crate) struct Category {
    /// `normal`, `pms`, `five_mhz`, `emg`, `wx`: the last part of the region key.
    pub name: String,
    pub first_slot: usize,
    pub count: usize,
    pub offset: usize,
}

/// The categories of `layout` in slot order.
pub(crate) fn categories(layout: &str) -> Result<Vec<Category>> {
    let parent = format!("{FORMAT}.mem_ch_{layout}");
    let mut children: Vec<&Region> = pack_spec()
        .regions
        .iter()
        .filter(|r| r.parent.as_deref() == Some(parent.as_str()))
        .collect();
    children.sort_by_key(|r| r.offset);
    let mut first = 0;
    let mut out = Vec::new();
    for r in children {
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
struct ImageDecoded {
    /// `channels`, `pms`, `special.*`, `home`, `memory_info` and the vendor part keyed by `doc_key`
    /// (`vendor.adms19.mem_ch_info`, with `extra_bits` when present).
    doc: Map<String, Value>,
    /// Runs of unused slots with identical record content (`first_slot`, `count`, `record_hex`).
    unused_slot_records: Vec<Value>,
    /// The `unknown_hex` listing of the regions the container leaves undecoded.
    unknown: Vec<Value>,
    /// Listed entries per category name.
    counts: BTreeMap<String, usize>,
    home_count: usize,
}

/// A channel entry of the radio document: the record decoded below `head`, its unnamed bits as `unknown_hex`.
pub(crate) fn entry(rec: &[u8], at: At, head: Map<String, Value>) -> Result<Value> {
    let mut m = head;
    codec().decode_record(CHANNEL, rec, at, &mut m)?;
    if let Some(h) = codec().residual_hex(CHANNEL, rec)? {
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
    Ok(pack_spec()
        .record_fields(MEM_CH_INFO)
        .into_iter()
        .filter(|f| f.ty == "bitmap")
        .filter_map(|f| f.doc_key.as_deref())
        .filter(|k| k.contains("derived_bits.mag_"))
        .filter_map(|k| k.rsplit('.').next().map(str::to_owned))
        .collect())
}

/// Rule `derived_bitmaps_follow_slots`, parse side: the bits of the derived bitmaps for slots that no listed channel
/// owns (`owned` false) leave the document and go to `extra` under the bitmap's key.
pub(crate) fn park_unowned_derived(
    doc: &mut Map<String, Value>,
    extra: &mut Map<String, Value>,
    owned: impl Fn(usize) -> bool,
) -> Result<()> {
    let root = Value::Object(std::mem::take(doc));
    let derived = get_path(&root, DERIVED_PATH).cloned();
    if let Value::Object(m) = root {
        *doc = m;
    }
    let Some(mut derived) = derived else {
        return Ok(());
    };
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
    set_path(doc, DERIVED_PATH, derived);
    Ok(())
}

/// Rule `derived_bitmaps_follow_slots`, build side: the derived bitmaps to write. They start from the document's
/// `derived_bits`, lose the bits of slots that have no channel (`owned` false) and gain the `extra` bits of the same
/// key.
pub(crate) fn derived_for_slots(
    doc_derived: Option<&Value>,
    extra: Option<&Value>,
    owned: impl Fn(usize) -> bool,
) -> Result<Value> {
    let mut derived = doc_derived
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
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

/// Decode the memory channels, HOME, MEM-CH INFO and the undecoded listing of the `container` document from `image`,
/// which lies at offset `base` of its file (errors name file offsets; `unknown_hex` offsets are image offsets).
fn decode(image: &[u8], container: &str, base: usize) -> Result<ImageDecoded> {
    let s = pack_spec();
    let lname = layout_of_len(image.len())?.0;
    let lname = lname.as_str();
    let rec_size = record_size()?;

    // MEM-CH INFO: slot flags, memory_info, the derived bitmaps
    let mi = region("mem_ch_info")?;
    let mut info = Map::new();
    let mi_bytes = image
        .get(mi.offset..mi.offset + mi.size)
        .ok_or_else(|| Error::parse(base + mi.offset, &mi.key, "image ends before the region"))?;
    codec().decode_record(
        MEM_CH_INFO,
        mi_bytes,
        At::new(base + mi.offset, &mi.key),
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
                    base + off,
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
            list.push(entry(rec, At::new(base + off, &region_key), head)?);
            *counts.entry(cat.name.clone()).or_default() += 1;
        }
        // an empty category still has its list
        set_path(&mut doc, &section_path(&cat.name), Value::Array(list));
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
            .ok_or_else(|| Error::parse(base + off, &home.key, "image ends before the record"))?;
        let mut head = Map::new();
        let band = bands
            .values
            .iter()
            .find(|v| v.value == i as i64)
            .map_or(Value::from(i), |v| Value::String(v.name.clone()));
        head.insert("band".into(), band);
        head.insert("index".into(), i.into());
        home_list.push(entry(rec, At::new(base + off, &home.key), head)?);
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
    park_unowned_derived(&mut doc, &mut extra, |s| s < total && used.contains(&s))?;
    if !extra.is_empty() {
        set_path(
            &mut doc,
            "vendor.adms19.mem_ch_info.extra_bits",
            Value::Object(extra),
        );
    }

    let unused_slot_records = runs(slot_records.into_iter().map(|(i, r)| (i, r.to_vec())))
        .into_iter()
        .map(|(first, count, rec)| {
            serde_json::json!({"first_slot": first, "count": count, "record_hex": hex(&rec)})
        })
        .collect();

    // the undecoded listing (rule rt_undecoded_listing: zero runs of at least min_zero_run bytes)
    let min_zero = s
        .normalisation_rule("rt_undecoded_listing")
        .and_then(|r| r["params"]["min_zero_run"].as_u64())
        .ok_or_else(|| Error::Spec("rt_undecoded_listing.min_zero_run missing".into()))?
        as usize;
    let mut unknown = Vec::new();
    for r in undecoded_regions(s, FORMAT, lname, container) {
        let name = doc_name(r, lname);
        for (off, len, zero) in segment(image, r.offset, r.offset + r.size, min_zero) {
            unknown.push(unknown_entry(&name, off, &image[off..off + len], zero));
        }
    }

    Ok(ImageDecoded {
        doc,
        unused_slot_records,
        unknown,
        counts,
        home_count,
    })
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
    codec().decode_record(
        CHANNEL,
        &vec![0u8; record_size()?],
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
fn layout_for(doc: &Value, base: Option<&[u8]>) -> Result<(String, usize)> {
    if let Some(name) = doc.get("layout").and_then(Value::as_str) {
        return pack_spec()
            .format(FORMAT)
            .and_then(|f| f.layouts.iter().find(|l| l.name == name))
            .map(|l| (l.name.clone(), l.size))
            .ok_or_else(|| {
                Error::Document(format!("layout {name:?} is not a layout of {FORMAT}"))
            });
    }
    if let Some(b) = base {
        return layout_of_len(b.len());
    }
    if let Some(n) = get_path(doc, "vendor.adms19.container.image_length").and_then(Value::as_u64) {
        return layout_of_len(n as usize);
    }
    Err(Error::Document(
        "the document names no layout and no template image gives one".into(),
    ))
}

/// Build the radio image of a document (R9 import): the inverse of the decoding for the memory channels, HOME, the
/// MEM-CH INFO block and the `unknown_hex` ranges. `base` is the image of the template, if one was given.
///
/// * the image starts as the template image, else as zeros; the `unknown_hex` entries are written at their `offset`;
///   ranges the document does not list keep the template's bytes;
/// * a listed channel is encoded into its slot; keys the entry lacks keep the template's record of the slot, and
///   without a template a missing key is a document error; an unknown key is a document error; `unknown_hex` of the
///   entry restores the bits no field names; `tx_hz` and `tx_derived_by` are ignored;
/// * a slot with no entry takes its record from `vendor.adms19.unused_slot_records`, else the blank record (0xFF);
/// * the MEM-CH INFO bitmaps `used`, `scan_skip`, `mgrp` are rebuilt from the entries (`used` unless the entry says
///   `used: false`) plus `vendor.adms19.mem_ch_info.extra_bits`;
/// * HOME entries are matched by `index` (else by position); without a template all of them must be there.
pub(crate) fn import(doc: &Value, template: Option<&[u8]>) -> Result<Vec<u8>> {
    let tpl = template.map(crate::adms::template_of).transpose()?;
    let merged = crate::adms::merge_template(doc, tpl.as_ref())?;
    encode(&merged, tpl.as_ref().and_then(|t| t.image.as_deref()))
}

pub(crate) fn encode(doc: &Value, base: Option<&[u8]>) -> Result<Vec<u8>> {
    let s = pack_spec();
    if let Some(r) = doc.get("radio").and_then(Value::as_str) {
        if r != "FTX-1" {
            return Err(Error::Document(format!(
                "a {FORMAT} image is for the FTX-1, the document is for {r}"
            )));
        }
    }
    let (lname, size) = layout_for(doc, base)?;
    let lname = lname.as_str();
    let rec_size = record_size()?;
    let mut image = match base {
        Some(b) if b.len() == size => b.to_vec(),
        Some(b) => {
            return Err(Error::Document(format!(
                "the template image has {} bytes, layout {lname} needs {size}",
                b.len()
            )))
        }
        None => vec![0u8; size],
    };
    let strict = base.is_none();
    // the undecoded listing
    apply_unknown_hex(&mut image, doc.get("unknown_hex"), 0)?;

    // channel entries by slot
    let known = entry_keys()?;
    let cats = categories(lname)?;
    let total: usize = cats.iter().map(|c| c.count).sum();
    let mut entries: BTreeMap<usize, &Value> = BTreeMap::new();
    for cat in &cats {
        match get_path(doc, &section_path(&cat.name)) {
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
    if let Some(runs) = get_path(doc, "vendor.adms19.unused_slot_records") {
        for r in runs.as_array().map_or(&[][..], Vec::as_slice) {
            let first = r.get("first_slot").and_then(Value::as_u64);
            let count = r.get("count").and_then(Value::as_u64);
            let rec = r
                .get("record_hex")
                .and_then(Value::as_str)
                .and_then(from_hex)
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
        bit_list(get_path(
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
        let bits = s
            .field("ftx1.mem_ch_info.used")
            .map(|f| f.size * 8)
            .ok_or_else(|| Error::Spec("field ftx1.mem_ch_info.used missing".into()))?;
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
    let from_base = match get_path(doc, DERIVED_PATH) {
        Some(_) => None,
        None => {
            let mut m = Map::new();
            codec().decode_record(MEM_CH_INFO, mi_buf, At::new(mi.offset, &mi.key), &mut m)?;
            get_path(&Value::Object(m), DERIVED_PATH).cloned()
        }
    };
    let derived = derived_for_slots(
        get_path(doc, DERIVED_PATH).or(from_base.as_ref()),
        get_path(doc, "vendor.adms19.mem_ch_info.extra_bits"),
        |s| s < total && used.contains(&s),
    )?;
    set_path(&mut info, DERIVED_PATH, derived);
    codec().encode_record(
        MEM_CH_INFO,
        &Value::Object(info),
        mi_buf,
        0,
        EncodeOptions::KEEP,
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

/// Encode one channel entry into the record bytes `rec` (the template's record, or zeros without a template, where
/// every key is required).
pub(crate) fn encode_entry(e: &Value, rec: &mut [u8], strict: bool) -> Result<()> {
    if strict {
        rec.fill(0);
    }
    let opts = if strict {
        EncodeOptions::STRICT
    } else {
        EncodeOptions::KEEP
    };
    codec().encode_record(CHANNEL, e, rec, 0, opts)?;
    codec().apply_residual(CHANNEL, rec, e.get("unknown_hex").and_then(Value::as_str))
}
