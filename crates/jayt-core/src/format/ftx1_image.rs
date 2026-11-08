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
use crate::document::Parsed;
use crate::error::{Error, Result};
use crate::spec::{spec, Layout};

/// The record of a channel (memory, HOME, band stack share it).
const CHANNEL: &str = "ftx1.channel_record";
const MEM_CH_INFO: &str = "ftx1.mem_ch_info";
const FORMAT: &str = "ftx1_image";

/// Parse a bare image: not offered as a document yet (no expected document is specified for it).
pub fn parse(_detected: &Detected, _bytes: &[u8]) -> Result<Parsed> {
    Err(Error::Unsupported("parse of ftx1_image"))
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
}
