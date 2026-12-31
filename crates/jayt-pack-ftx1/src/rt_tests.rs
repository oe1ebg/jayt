//! Unit tests of the RT document format (`ftx1_rt`) with made-up bytes, built in code from the spec and compared with
//! `jayt-core`. They read no file and no real data.

use rigpack_codec::{
    Detected, Error, ExportMode, ExportOptions, ImportOptions, Kit, Pack, PackOptions,
};
use serde_json::{json, Value};

use crate::image::{self, CHANNEL};
use crate::rt::{self, FORMAT};
use crate::rt_conv::{conv, DR};
use crate::{detect, ftx1_spec, menu, parse, FTX1};

static KIT: Kit = Kit::new(&[&FTX1]);

const LAYOUTS: [&str; 2] = ["old", "new"];

fn region(key: &str) -> &'static rigpack_spec::Region {
    ftx1_spec().region(&format!("{FORMAT}.{key}")).unwrap()
}

fn size_of(layout: &str) -> usize {
    ftx1_spec()
        .format(FORMAT)
        .unwrap()
        .layout(layout)
        .unwrap()
        .size
}

/// A made-up document: the marker of the layout, the unused image channel slots filled with 0xFF (the way a radio
/// image holds them), everything else zero.
fn blank(layout: &str) -> Vec<u8> {
    let mut b = vec![0u8; size_of(layout)];
    let marker = region(&format!("image_state_{layout}"));
    b[marker.offset..marker.offset + marker.size].copy_from_slice(b"READIMAGE");
    let base = region(&format!("image_{layout}")).offset;
    let size = image::record_size().unwrap();
    for c in image::categories(layout).unwrap() {
        let at = base + c.offset;
        b[at..at + c.count * size].fill(0xFF);
    }
    b
}

/// The file offsets of the embedded image of `layout`.
fn image_range(layout: &str) -> std::ops::Range<usize> {
    let at = region(&format!("image_{layout}")).offset;
    at..at
        + ftx1_spec()
            .format("ftx1_image")
            .unwrap()
            .layout(layout)
            .unwrap()
            .size
}

/// The offset of the document record of a document slot (memory, limit, 5 MHz and EMG slots).
fn slot_at(slot: usize) -> usize {
    let size = ftx1_spec().record(DR).unwrap().size;
    let (memory, limit) = (region("memory"), region("limit"));
    let nmem = memory.count.unwrap();
    let nlimit = limit.count.unwrap();
    if slot < nmem {
        memory.offset + slot * size
    } else if slot < nmem + nlimit {
        limit.offset + (slot - nmem) * size
    } else {
        region("rs_five_mhz").offset + (slot - nmem - nlimit) * size
    }
}

/// Write the fields `values` of a used document record into the file at `slot`.
fn put_slot(bytes: &mut [u8], slot: usize, values: &[(&str, i64)]) {
    let c = conv().unwrap();
    let at = slot_at(slot);
    let size = ftx1_spec().record(DR).unwrap().size;
    let rec = &mut bytes[at..at + size];
    c.p(rec, "used", 1).unwrap();
    for (name, v) in values {
        c.p(rec, name, *v).unwrap();
    }
}

/// The largest value that the field `name` of the document record can hold.
fn max_of(name: &str) -> i64 {
    let f = ftx1_spec()
        .field(&format!("{DR}.{name}"))
        .unwrap_or_else(|| panic!("{name}"));
    match rigpack_spec::mask_of(f).unwrap() {
        Some(m) => (m >> m.trailing_zeros()) as i64,
        None => (1i64 << (8 * f.size.min(4))) - 1,
    }
}

/// The value of the enum entry `name` of `key`.
fn code(key: &str, name: &str) -> i64 {
    ftx1_spec().enum_code(key, name).unwrap()
}

/// Store the stored shift settings of the four bands (in kHz) into the settings copy.
fn put_shifts(bytes: &mut [u8], khz: [i64; 4]) {
    let rs = region("radio_specific").offset;
    let keys = crate::rt_conv::rules().unwrap().band_doc_keys();
    for (dk, k) in keys.into_iter().zip(khz) {
        let item = menu::item_by_doc_key(dk).unwrap();
        let mul = item.kilohertz(&[1]);
        let stored = (k / mul) as u64;
        let width: usize = item.rt_cells.iter().map(|c| c.1).sum();
        let be = stored.to_be_bytes();
        let mut at = 0;
        for (off, size) in &item.rt_cells {
            bytes[rs + off..rs + off + size]
                .copy_from_slice(&be[8 - width + at..8 - width + at + size]);
            at += size;
        }
    }
}

fn core_doc(bytes: &[u8], mode: jayt_core::ExportMode) -> Value {
    jayt_core::parse(bytes)
        .unwrap()
        .export(jayt_core::ExportOptions {
            mode,
            country: None,
        })
        .unwrap()
}

/// The plain document, the lossless document and the info facts equal those of the core; the document has no `pack` key
/// and the lossless one alone has `rebuild`.
fn same_as_core(bytes: &[u8]) -> Value {
    let kit = KIT.parse(bytes).unwrap();
    let plain = kit
        .export(ExportOptions {
            mode: ExportMode::Plain,
        })
        .unwrap();
    assert_eq!(plain, core_doc(bytes, jayt_core::ExportMode::Plain));
    let lossless = kit
        .export(ExportOptions {
            mode: ExportMode::Lossless,
        })
        .unwrap();
    assert_eq!(lossless, core_doc(bytes, jayt_core::ExportMode::Lossless));
    assert!(plain.get("pack").is_none());
    assert!(plain["vendor"]["rtsystems"].get("rebuild").is_none());
    assert!(lossless["vendor"]["rtsystems"].get("rebuild").is_some());
    assert_eq!(
        kit.info().unwrap(),
        jayt_core::parse(bytes).unwrap().info().unwrap()
    );
    plain
}

type Row = (String, String, Option<usize>, String);

/// `(code, severity, offset, region)` of the findings of both paths outside the embedded image, equal in order. The
/// findings inside the image are the business of the image tests.
fn findings(bytes: &[u8], layout: &str) -> Vec<Row> {
    let image = image_range(layout);
    let keep = |o: Option<usize>| !o.is_some_and(|o| image.contains(&o));
    let row = |c: &str, s: String, o: Option<usize>, r: &str| {
        (c.to_owned(), s.to_lowercase(), o, r.to_owned())
    };
    let kit: Vec<Row> = KIT
        .check(bytes)
        .unwrap()
        .findings
        .iter()
        .filter(|f| keep(f.offset))
        .map(|f| row(&f.code, format!("{:?}", f.severity), f.offset, &f.region))
        .collect();
    let core: Vec<Row> = jayt_core::check_report(bytes)
        .unwrap()
        .findings
        .iter()
        .filter(|f| keep(f.offset))
        .map(|f| row(&f.code, format!("{:?}", f.severity), f.offset, &f.region))
        .collect();
    assert_eq!(kit, core);
    kit
}

fn has(rows: &[Row], code: &str, offset: usize) -> bool {
    rows.iter().any(|r| r.0 == code && r.2 == Some(offset))
}

// ------------------------------------------------------------------------------------------------ detection

#[test]
fn the_pack_lists_the_format_and_the_kit_validates_it() {
    KIT.validate().unwrap();
    assert!(FTX1.formats().iter().any(|f| f.key() == FORMAT));
}

#[test]
fn a_document_is_detected_by_the_marker_at_the_position_of_a_layout() {
    for layout in LAYOUTS {
        let b = blank(layout);
        let d = detect(&b).unwrap();
        let core = jayt_core::detect(&b).unwrap();
        assert_eq!((d.format.as_str(), d.layout.as_str()), (FORMAT, layout));
        assert_eq!((d.format, d.layout), (core.format, core.layout));
    }
    // an old document that the new struct re-saved: padded with zeros to the size of the new layout
    let mut padded = blank("old");
    padded.resize(size_of("new"), 0);
    let d = detect(&padded).unwrap();
    assert_eq!((d.format.as_str(), d.layout.as_str()), (FORMAT, "old"));
    let core = jayt_core::detect(&padded).unwrap();
    assert_eq!(
        (d.format.as_str(), d.layout.as_str()),
        (core.format.as_str(), core.layout.as_str())
    );
    same_as_core(&padded);
    assert_eq!(findings(&padded, "old"), findings(&blank("old"), "old"));
    // both markers: the larger layout wins
    let mut both = blank("new");
    let old = region("image_state_old");
    both[old.offset..old.offset + old.size].copy_from_slice(b"READIMAGE");
    assert_eq!(detect(&both).unwrap().layout, "new");
}

#[test]
fn an_unknown_marker_or_a_short_file_is_no_document() {
    let marker = region("image_state_old");
    let mut unknown = blank("old");
    unknown[marker.offset..marker.offset + marker.size].copy_from_slice(b"XXXXXXXXX");
    let short = blank("old")[..size_of("old") - 1].to_vec();
    for bytes in [&unknown, &short] {
        assert!(detect(bytes).is_err());
        assert!(jayt_core::detect(bytes).is_err());
        assert!(parse(bytes).is_err());
    }
    // the loose identification accepts a marker at a layout position whatever the length: the check names the format
    assert!(FTX1.formats().iter().any(|f| f.identify_loose(&short)));
    assert!(!FTX1.formats().iter().any(|f| f.identify_loose(&unknown)));
    assert_eq!(KIT.check(&short).unwrap().format.as_deref(), Some(FORMAT));
    let rows = findings(&short, "old");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].2, Some(0));
    let none = blank("old")[..100].to_vec();
    assert!(!FTX1.formats().iter().any(|f| f.identify_loose(&none)));
}

#[test]
fn a_file_shorter_than_its_layout_or_without_a_marker_is_refused_with_a_location() {
    let d = |layout: &str, len: usize| Detected::new(FORMAT, layout, "FTX-1", len);
    for layout in LAYOUTS {
        let e = rt::parse(&d(layout, 100), &[0u8; 100]).unwrap_err();
        assert!(e.location().is_some(), "{e}");
        let zeros = vec![0u8; size_of(layout)];
        let e = rt::parse(&d(layout, zeros.len()), &zeros).unwrap_err();
        assert!(e.to_string().contains("no image-state marker"), "{e}");
        assert!(e.location().is_some_and(|l| l.region.contains(layout)));
    }
}

// ------------------------------------------------------------------------------------------ info and documents

#[test]
fn blank_documents_of_both_layouts_give_the_documents_and_info_of_the_core() {
    for layout in LAYOUTS {
        let doc = same_as_core(&blank(layout));
        assert_eq!(doc["channels"], serde_json::json!([]));
        assert_eq!(doc["home"].as_array().unwrap().len(), 5);
        assert_eq!(doc["vendor"]["rtsystems"]["conversion"]["radio_country"], 4);
        let info = KIT.parse(&blank(layout)).unwrap().info().unwrap();
        assert_eq!(info["layout"], layout);
        assert_eq!(info["slots_used"]["normal"], 0);
    }
    // an old document with a zero tail behind its structure
    let mut tail = blank("old");
    tail.resize(size_of("old") + 40, 0);
    let doc = same_as_core(&tail);
    assert_eq!(
        doc["vendor"]["rtsystems"]["container"]["tail"]["length"],
        40
    );
}

#[test]
fn the_direction_rules_give_the_documents_of_the_core() {
    for layout in LAYOUTS {
        let mut b = blank(layout);
        // (slot, receive, transmit, offset, direction number): an automatic shift that is degraded, one that is
        // promoted from a plain shift, a split, a plain shift and a simplex channel
        let cases: [(usize, i64, i64, i64, i64); 6] = [
            (0, 145_700_000, 145_700_000, 500_000, 6),
            (1, 145_700_000, 145_100_000, 600_000, 1),
            (2, 145_600_000, 145_000_000, 100_000, 1),
            (3, 29_600_000, 29_500_000, 100_000, 1),
            (4, 145_500_000, 145_500_000, 0, 0),
            (5, 433_500_000, 438_500_000, 5_000_000, 4),
        ];
        for (slot, rx, tx, off, dir) in cases {
            put_slot(
                &mut b,
                slot,
                &[
                    ("rx", rx),
                    ("tx", tx),
                    ("offset", off),
                    ("direction", dir),
                    ("mode", 5),
                ],
            );
        }
        let doc = same_as_core(&b);
        assert_eq!(doc["channels"].as_array().unwrap().len(), 6);
        assert!(doc["channels"][0]["tx_hz"].is_i64());
        // the split carries its own transmit frequency
        assert_eq!(doc["channels"][2]["tx_derived_by"], "split");
        // the findings of both paths are equal, and no value of these channels is a bad one
        let rows = findings(&b, layout);
        assert!(rows.iter().all(|r| r.0 != "value"), "{rows:?}");
    }
}

#[test]
fn a_mode_or_tone_without_a_counterpart_and_the_5_mhz_adjustment_give_the_documents_of_the_core() {
    let mut b = blank("new");
    // a mode and a tone that the radio has no value of the same name for
    put_slot(
        &mut b,
        0,
        &[
            ("rx", 145_500_000),
            ("tx", 145_500_000),
            ("mode", max_of("mode")),
            ("tone_mode", max_of("tone_mode")),
        ],
    );
    // a 5 MHz channel in upper sideband: receive frequency minus the adjustment
    let usb = code("ftx1_rt.mode", "USB");
    put_slot(
        &mut b,
        1099,
        &[("rx", 5_332_000), ("tx", 5_332_000), ("mode", usb)],
    );
    let doc = same_as_core(&b);
    assert_eq!(doc["special"]["five_mhz"].as_array().unwrap().len(), 1);
    let adjust = ftx1_spec().normalisation_rule("rt_five_mhz_usb").unwrap()["params"]["adjust_hz"]
        .as_i64()
        .unwrap();
    assert_eq!(
        doc["special"]["five_mhz"][0]["freq_hz"].as_i64().unwrap(),
        5_332_000 - adjust
    );
}

#[test]
fn stored_shifts_outside_the_valid_range_give_the_documents_of_the_core() {
    let rule = &ftx1_spec().normalisation_rule("rt_band_shifts").unwrap()["params"];
    let factory: Vec<i64> = rule["bands"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["factory_shift_hz"].as_i64().unwrap())
        .collect();
    for layout in LAYOUTS {
        let rows = [
            // none stored: every shift is 0, outside the range
            [0, 0, 0, 0],
            // valid shifts in kHz
            [100, 500, 600, 5_000],
            // one valid, the others 0
            [0, 0, 600, 0],
        ];
        for khz in rows {
            let mut b = blank(layout);
            put_shifts(&mut b, khz);
            put_slot(
                &mut b,
                0,
                &[
                    ("rx", 145_600_000),
                    ("tx", 145_000_000),
                    ("offset", 600_000),
                    ("direction", 1),
                ],
            );
            let doc = same_as_core(&b);
            let conv = &doc["vendor"]["rtsystems"]["conversion"];
            assert_eq!(conv["radio_country"], 4);
            // the stored shifts are recorded as stored, in Hz
            let stored: Vec<i64> = khz.iter().map(|k| k * 1000).collect();
            assert_eq!(conv["rpt_shifts_hz"], serde_json::json!(stored));
            // tx_hz and tx_derived_by of the document equal the core's, also when all four stored shifts are 0
            assert!(doc["channels"][0]["tx_hz"].is_i64());
            assert!(doc["channels"][0]["tx_derived_by"].is_string());
        }
    }
    assert_eq!(factory.len(), 4);
}

/// A stored shift above 100 MHz, or of 0, is replaced by the factory shift of its band before the direction is judged;
/// a shift of exactly 100 MHz is valid and used as stored.
#[test]
fn a_stored_shift_out_of_range_is_replaced_by_the_factory_shift_and_the_largest_valid_one_is_not() {
    // stored shift of the 144 and 430 MHz bands in kHz -> how the document derives the transmit frequency
    let cases = [
        (0, "band-shift"),
        (100_050, "band-shift"),
        (100_000, "split"),
    ];
    // channels with the factory shift of their band, outside the ranges of the automatic repeater shift
    let channels = [
        (0, 146_500_000, 145_900_000, 600_000),
        (1, 445_000_000, 440_000_000, 5_000_000),
    ];
    for layout in LAYOUTS {
        for (khz, derived_by) in cases {
            let mut b = blank(layout);
            put_shifts(&mut b, [100, 500, khz, khz]);
            for (slot, rx, tx, off) in channels {
                put_slot(
                    &mut b,
                    slot,
                    &[
                        ("rx", rx),
                        ("tx", tx),
                        ("offset", off),
                        ("direction", 1),
                        ("mode", 5),
                    ],
                );
            }
            let doc = same_as_core(&b);
            for (slot, ..) in channels {
                let channel = &doc["channels"][slot];
                assert_eq!(
                    channel["tx_derived_by"], derived_by,
                    "{layout} {khz} {slot}"
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------- findings

#[test]
fn container_findings_equal_those_of_the_core() {
    for layout in LAYOUTS {
        let clean = findings(&blank(layout), layout);
        // a wrong header constant: the radio name
        let mut b = blank(layout);
        let name = ftx1_spec().field("ftx1_rt.header.radio_name").unwrap();
        b[name.offset] = b'Z';
        let rows = findings(&b, layout);
        assert!(has(&rows, "unknown-version", name.offset), "{rows:?}");
        // a wrong header checksum
        let mut b = blank(layout);
        let cs = ftx1_spec().field("ftx1_rt.header.checksum").unwrap();
        b[cs.offset] ^= 0x55;
        let rows = findings(&b, layout);
        assert!(has(&rows, "structure", cs.offset), "{rows:?}");
        // a section table that disagrees with the layout (the offset of the memory section)
        let mut b = blank(layout);
        let off = ftx1_spec()
            .record_fields("ftx1_rt.header")
            .into_iter()
            .find(|f| f.key.ends_with("memory_offset"))
            .unwrap();
        b[off.offset] ^= 1;
        let rows = findings(&b, layout);
        assert!(has(&rows, "structure", off.offset), "{rows:?}");
        // an unknown structure version
        let mut b = blank(layout);
        let v = ftx1_spec().field("ftx1_rt.common.struct_version").unwrap();
        let at = region("common").offset + v.offset;
        b[at] = 0x7F;
        let rows = findings(&b, layout);
        assert!(has(&rows, "unknown-version", at), "{rows:?}");
        // an unknown program version
        let mut b = blank(layout);
        let at = region("common").offset;
        let mut majors = Vec::new();
        for f in ftx1_spec().record_fields("ftx1_rt.common") {
            if f.doc_part.is_some()
                && f.doc_key
                    .as_deref()
                    .is_some_and(|k| k.ends_with(".version"))
            {
                b[at + f.offset] = 0x63;
                if f.key.ends_with("_major") {
                    majors.push(at + f.offset);
                }
            }
        }
        assert_eq!(majors.len(), 4);
        let rows = findings(&b, layout);
        for major in majors {
            assert!(!has(&clean, "unknown-version", major), "{clean:?}");
            assert!(has(&rows, "unknown-version", major), "{rows:?}");
        }
    }
}

#[test]
fn a_bad_value_in_a_stored_copy_gives_no_finding_but_one_in_the_document_and_the_image_does() {
    for layout in LAYOUTS {
        // a code that no enum has, in the two copies that hold channel records: checked in the image, not in the copy
        for key in ["rs_vfo", "rs_status"] {
            let copy = region(key);
            let mut b = blank(layout);
            b[copy.offset..copy.offset + copy.size].fill(0xEE);
            let rows = findings(&b, layout);
            assert!(rows.iter().all(|r| r.0 != "value"), "{key}: {rows:?}");
            same_as_core(&b);
        }
        // the same bad value in a document field outside a copy is a finding in both paths
        let mut b = blank(layout);
        let f = ftx1_spec()
            .record_fields("ftx1_rt.document_record")
            .into_iter()
            .find(|f| f.enum_key.is_some() && f.size == 1 && f.kind == "decoded")
            .unwrap();
        let at = slot_at(0) + f.offset;
        put_slot(&mut b, 0, &[("rx", 145_000_000)]);
        assert!(!has(&findings(&b, layout), "value", at));
        b[at] = 0xEE;
        let rows = findings(&b, layout);
        assert!(has(&rows, "value", at), "{rows:?}");
        same_as_core(&b);
    }
}

#[test]
fn bytes_in_the_zero_tail_and_in_a_zero_region_are_findings_in_both_paths() {
    let mut b = blank("old");
    b.resize(size_of("old") + 8, 0);
    let end = b.len() - 1;
    b[end] = 7;
    let rows = findings(&b, "old");
    assert!(has(&rows, "unknown-bytes", end), "{rows:?}");
    let mut b = blank("new");
    let dtmf = region("dtmf");
    b[dtmf.offset + 3] = 1;
    let rows = findings(&b, "new");
    assert!(has(&rows, "unknown-bytes", dtmf.offset + 3), "{rows:?}");
}

#[test]
fn a_bad_value_in_an_image_channel_has_the_path_and_the_offset_of_the_core() {
    for layout in LAYOUTS {
        let mut b = blank(layout);
        // a used image channel (slot 0) with a mode code that no enum has
        let img = region(&format!("image_{layout}")).offset;
        let cat = &image::categories(layout).unwrap()[0];
        let rec_at = img + cat.offset;
        let size = image::record_size().unwrap();
        b[rec_at..rec_at + size].fill(0);
        let info = ftx1_spec().field("ftx1.mem_ch_info.used").unwrap();
        let info_at =
            img + ftx1_spec().region("ftx1_image.mem_ch_info").unwrap().offset + info.offset;
        b[info_at] |= 1;
        let mode = ftx1_spec().field(&format!("{CHANNEL}.mode")).unwrap();
        b[rec_at + mode.offset] = 0xEE;
        let kit = KIT.check(&b).unwrap();
        let core = jayt_core::check_report(&b).unwrap();
        let pick = |paths: Vec<(String, Option<String>)>| -> Vec<(String, String)> {
            paths
                .into_iter()
                .filter_map(|(c, p)| p.map(|p| (c, p)))
                .filter(|(_, p)| p.starts_with("$.vendor.rtsystems.image."))
                .collect()
        };
        let kit_paths = pick(
            kit.findings
                .iter()
                .map(|f| (f.code.clone(), f.path.clone()))
                .collect(),
        );
        let core_paths = pick(
            core.findings
                .iter()
                .map(|f| (f.code.clone(), f.path.clone()))
                .collect(),
        );
        assert!(!core_paths.is_empty(), "{layout}");
        assert_eq!(kit_paths, core_paths);
        // the offsets are file offsets inside the image
        let image = image_range(layout);
        assert!(kit
            .findings
            .iter()
            .filter(|f| f
                .path
                .as_deref()
                .is_some_and(|p| p.starts_with("$.vendor.rtsystems.image.")))
            .all(|f| f.offset.is_some_and(|o| image.contains(&o))));
    }
}

// ------------------------------------------------------------------------------------------------ build and import

fn export_of(bytes: &[u8], mode: ExportMode) -> Value {
    KIT.parse(bytes)
        .unwrap()
        .export(ExportOptions { mode })
        .unwrap()
}

fn lossless(bytes: &[u8]) -> Value {
    export_of(bytes, ExportMode::Lossless)
}

fn import(doc: &Value) -> Result<Vec<u8>, Error> {
    KIT.import(doc, &ImportOptions::default())
}

/// Parse then build, and lossless export then import, return the input bytes, and the check has no `round-trip` finding.
fn round_trips(bytes: &[u8]) {
    let built = KIT.build(&KIT.parse(bytes).unwrap()).unwrap();
    assert!(built == bytes, "parse then build differs");
    let back = import(&lossless(bytes)).unwrap();
    assert!(back == bytes, "lossless export then import differs");
    let report = KIT.check(bytes).unwrap();
    assert!(report.findings.iter().all(|f| f.code != "round-trip"));
}

fn put_at(bytes: &mut [u8], at: usize, values: &[(&str, i64)]) {
    let c = conv().unwrap();
    let size = ftx1_spec().record(DR).unwrap().size;
    let rec = &mut bytes[at..at + size];
    c.p(rec, "used", 1).unwrap();
    for (name, v) in values {
        c.p(rec, name, *v).unwrap();
    }
}

/// A made-up document with used records of every kind: memory, limit, 5 MHz, EMG, VFO and HOME.
fn used(layout: &str) -> Vec<u8> {
    let mut b = blank(layout);
    let nmem = region("memory").count.unwrap();
    let nlimit = region("limit").count.unwrap();
    let values = [("rx", 145_500_000), ("tx", 145_500_000), ("mode", 5)];
    for slot in [0, 1, nmem, nmem + nlimit] {
        put_slot(&mut b, slot, &values);
    }
    put_at(&mut b, region("rs_emergency").offset, &values);
    put_at(&mut b, region("vfo").offset, &values);
    put_at(&mut b, region("home").offset, &values);
    b
}

#[test]
fn blank_and_used_documents_of_both_layouts_round_trip() {
    for layout in LAYOUTS {
        round_trips(&blank(layout));
        let b = used(layout);
        round_trips(&b);
        let doc = lossless(&b);
        assert_eq!(doc["channels"].as_array().unwrap().len(), 2);
        assert_eq!(
            doc["vendor"]["rtsystems"]["vfo"].as_array().unwrap().len(),
            1
        );
        // the import of the plain document equals the import of jayt
        let plain = export_of(&b, ExportMode::Plain);
        let core = jayt_core::import(&plain, jayt_core::ImportOptions::default()).unwrap();
        assert!(import(&plain).unwrap() == core);
    }
}

/// The sections of a lossless RT document whose lists have a fixed size: the name that a message uses, the lists.
const SECTIONS: [(&str, &[&str]); 5] = [
    ("HOME", &["home"]),
    ("PMG", &["pmg"]),
    ("QMB", &["qmb"]),
    ("VFO", &["vfo"]),
    ("band stack", &["band_stack.vfo_a", "band_stack.vfo_b"]),
];

fn list_mut<'a>(d: &'a mut Value, path: &str) -> &'a mut Value {
    path.split('.').fold(d, |v, k| &mut v[k])
}

fn without_list(base: &Value, path: &str) -> Value {
    let mut d = base.clone();
    let (parent, key) = path.rsplit_once('.').unwrap_or(("", path));
    let holder = if parent.is_empty() {
        &mut d
    } else {
        list_mut(&mut d, parent)
    };
    holder.as_object_mut().unwrap().remove(key);
    d
}

fn import_with(d: &Value, template: Option<Vec<u8>>) -> Result<(Vec<u8>, Vec<String>), Error> {
    KIT.import_with_notes(
        d,
        &ImportOptions {
            template,
            ..ImportOptions::default()
        },
    )
    .map(|(b, n)| (b, n.into_iter().map(|n| n.text).collect()))
}

/// With a template file, a list of a fixed-size section that the document lacks, or holds only in part, is not refused:
/// the entries it lacks keep the bytes of the template, as the core builds it.
#[test]
fn a_document_without_all_entries_of_a_section_builds_with_a_template_as_the_core_does() {
    let b = used("old");
    let base = lossless(&b);
    let mut cases = Vec::new();
    for (_, paths) in SECTIONS {
        for path in paths {
            cases.push((format!("no {path}"), without_list(&base, path)));
            let mut empty = base.clone();
            *list_mut(&mut empty, path) = json!([]);
            cases.push((format!("empty {path}"), empty));
            let mut one = base.clone();
            let first = list_mut(&mut one, path)[0].clone();
            *list_mut(&mut one, path) = json!([first]);
            cases.push((format!("one {path} entry"), one));
        }
    }
    for (what, d) in cases {
        let core = jayt_core::import(
            &d,
            jayt_core::ImportOptions {
                template: Some(b.clone()),
                ..jayt_core::ImportOptions::default()
            },
        );
        let pack = import_with(&d, Some(b.clone()));
        assert_eq!(pack.is_ok(), core.is_ok(), "{what}");
        if let (Ok((p, notes)), Ok(c)) = (pack, core) {
            assert!(p == c, "{what}: other bytes");
            assert!(
                notes.iter().all(|n| !n.contains("lacks entries")),
                "{what}: {notes:?}"
            );
        }
    }
}

/// Without a template nothing supplies HOME: a document with no HOME, an empty one or fewer than five entries is
/// refused, and the message names HOME (owner decision of 2026-12-30).
#[test]
fn an_import_without_a_template_refuses_a_missing_or_short_home() {
    let b = used("old");
    let base = lossless(&b);
    let n = base["home"].as_array().unwrap().len();
    assert!(n >= 2, "the fixture has {n} HOME entries");
    let mut cases = vec![("no home", without_list(&base, "home"))];
    let mut empty = base.clone();
    empty["home"] = json!([]);
    cases.push(("empty home", empty));
    let mut short = base.clone();
    short["home"].as_array_mut().unwrap().pop();
    cases.push(("four home entries", short));
    for (what, d) in cases {
        match import_with(&d, None) {
            Err(Error::Document(m)) => assert!(m.contains("HOME"), "{what}: {m}"),
            other => panic!("{what}: {:?}", other.map(|b| b.0.len())),
        }
        // the same document builds with a template file
        assert!(import_with(&d, Some(b.clone())).is_ok(), "{what}");
    }
}

/// Without a template a whole PMG, QMB, VFO or band stack section that is missing or empty is refused and named. When
/// both band stack lists are missing the message names both.
#[test]
fn an_import_without_a_template_names_both_band_stack_lists_when_both_are_missing() {
    let b = used("old");
    let base = lossless(&b);
    let both = without_list(&without_list(&base, "band_stack.vfo_a"), "band_stack.vfo_b");
    match import_with(&both, None) {
        Err(Error::Document(m)) => {
            assert!(
                m.contains("band_stack.vfo_a") && m.contains("band_stack.vfo_b"),
                "{m}"
            )
        }
        other => panic!("{:?}", other.map(|b| b.0.len())),
    }
    assert!(import_with(&both, Some(b)).is_ok());
}

/// Without a template a whole PMG, QMB, VFO or band stack section that is missing or empty is refused and named.
#[test]
fn an_import_without_a_template_refuses_a_missing_section_and_names_it() {
    let b = used("old");
    let base = lossless(&b);
    for (section, paths) in SECTIONS.into_iter().skip(1) {
        for path in paths {
            let mut empty = base.clone();
            *list_mut(&mut empty, path) = json!([]);
            for (what, d) in [("missing", without_list(&base, path)), ("empty", empty)] {
                match import_with(&d, None) {
                    Err(Error::Document(m)) => {
                        assert!(m.contains(section), "{what} {path}: {m}");
                        // only the lists that are missing are named
                        for other in paths {
                            assert_eq!(m.contains(other), other == path, "{what} {path}: {m}");
                        }
                    }
                    other => panic!("{what} {path}: {:?}", other.map(|b| b.0.len())),
                }
                assert!(import_with(&d, Some(b.clone())).is_ok(), "{what} {path}");
            }
        }
    }
}

/// Without a template the missing entries of a section that is there in part do not stop the import: it gives one
/// note per section, and the note names the missing entries. A complete document gives no such note.
#[test]
fn an_import_without_a_template_notes_the_missing_entries_of_a_section() {
    let b = used("old");
    let base = lossless(&b);
    let (_, notes) = import_with(&base, None).unwrap();
    assert!(
        notes.iter().all(|n| !n.contains("lacks entries")),
        "{notes:?}"
    );
    for (section, paths) in SECTIONS.into_iter().skip(1) {
        let mut d = base.clone();
        for path in paths {
            list_mut(&mut d, path).as_array_mut().unwrap().remove(1);
        }
        let (bytes, notes) = import_with(&d, None).unwrap();
        let of_section: Vec<_> = notes
            .iter()
            .filter(|n| n.starts_with(&format!("{section}: ")) && n.contains("lacks entries"))
            .collect();
        assert_eq!(of_section.len(), 1, "{section}: {notes:?}");
        assert!(
            paths
                .iter()
                .all(|p| of_section[0].contains(&format!("{p}: index 1"))),
            "{}",
            of_section[0]
        );
        // only this section has a note, and the file is the one of the core
        assert_eq!(
            notes.iter().filter(|n| n.contains("lacks entries")).count(),
            1
        );
        let core = jayt_core::import(&d, jayt_core::ImportOptions::default()).unwrap();
        assert!(bytes == core, "{section}: other bytes");
    }
}

#[test]
fn an_incomplete_document_is_refused_not_filled() {
    let b = used("old");
    let base = lossless(&b);
    let refused = |d: &serde_json::Value| import(d).is_err();
    let mut d = base.clone();
    d.as_object_mut().unwrap().remove("settings");
    d["vendor"]["rtsystems"]
        .as_object_mut()
        .unwrap()
        .remove("settings_raw");
    assert!(refused(&d), "no settings");
    for key in ["home", "pmg", "qmb", "vfo"] {
        let mut d = base.clone();
        d[key] = serde_json::json!(5);
        assert!(refused(&d), "{key} not a list");
    }
    let mut d = base.clone();
    d["channels"] = serde_json::json!(5);
    assert!(refused(&d), "channels not a list");
    let mut d = base;
    d["vendor"]["rtsystems"]["container"]["total_size"] = serde_json::json!(1u64 << 63);
    assert!(refused(&d), "huge total_size");
}

#[test]
fn a_padded_old_document_and_a_tail_round_trip() {
    let mut padded = used("old");
    padded.resize(size_of("new"), 0);
    round_trips(&padded);
    for fill in [0u8, 0x5A] {
        for layout in LAYOUTS {
            let mut b = used(layout);
            b.extend([fill; 40]);
            b.push(1);
            round_trips(&b);
        }
    }
}

/// Set the bits that no decoded field names of the record of `record` at `at`.
fn set_unnamed_bits(bytes: &mut [u8], record: &str, at: usize) {
    let size = ftx1_spec().record(record).unwrap().size;
    let mask = image::codec().residual_mask_sized(record, size).unwrap();
    assert!(mask.iter().any(|&m| m != 0), "{record} has no unnamed bits");
    for (b, m) in bytes[at..at + size].iter_mut().zip(mask) {
        *b |= m;
    }
}

#[test]
fn unnamed_bits_and_bytes_behind_a_text_terminator_round_trip() {
    for layout in LAYOUTS {
        let mut b = used(layout);
        // a document record, a filter record
        set_unnamed_bits(&mut b, DR, slot_at(0));
        set_unnamed_bits(&mut b, "ftx1_rt.filter_record", region("rs_df").offset);
        round_trips(&b);
        // an image record: slot 0 of the image is listed as used, its record holds the unnamed bits only
        let used_bitmap = ftx1_spec()
            .record_fields(image::MEM_CH_INFO)
            .into_iter()
            .find(|f| f.ty == "bitmap" && f.doc_key.as_deref() == Some("used"))
            .expect("the used bitmap");
        let base = region(&format!("image_{layout}")).offset;
        let at = base + ftx1_spec().region("ftx1_image.mem_ch_info").unwrap().offset;
        let mut c = b.clone();
        c[at + used_bitmap.offset] |= 1;
        let rec = base + image::categories(layout).unwrap()[0].offset;
        let size = image::record_size().unwrap();
        c[rec..rec + size].fill(0);
        set_unnamed_bits(&mut c, CHANNEL, rec);
        round_trips(&c);
        // a text field with bytes behind its terminator
        let f = conv().unwrap().dr_field("name").unwrap();
        let name = slot_at(0) + f.offset;
        b[name..name + 6].copy_from_slice(&[b'A', 0, 0, 0, b'B', 0]);
        round_trips(&b);
    }
}

/// Write `bytes` into the cells `(offset, size)` at `base`.
fn put_cells(b: &mut [u8], base: usize, cells: impl Iterator<Item = (usize, usize)>, bytes: &[u8]) {
    let mut at = 0;
    for (o, n) in cells {
        b[base + o..base + o + n].copy_from_slice(&bytes[at..at + n]);
        at += n;
    }
}

/// The first item of the menu dictionary that holds a number of two values in both copies, with the stored bytes of
/// its low value in the program's copy and of its high value in the image.
fn two_values(function: bool) -> Option<(&'static menu::MenuItem, Vec<u8>, Vec<u8>)> {
    for m in menu::items().unwrap() {
        let (min, max) = (m.value["min"].as_i64(), m.value["max"].as_i64());
        if m.function != function
            || m.value["type"] != "int"
            || m.rt_cells.is_empty()
            || m.cells.iter().any(|c| c.mask.is_some())
        {
            continue;
        }
        let (Some(min), Some(max)) = (min, max) else {
            continue;
        };
        let enc = |v: i64, w: usize| m.encode_width(&json!(v), w).ok();
        let (rw, iw) = (m.rt_width(), m.stored_len());
        if let (Some(a), Some(b), Some(c), Some(d)) =
            (enc(min, rw), enc(max, rw), enc(min, iw), enc(max, iw))
        {
            if a != b && c != d {
                return Some((m, a, d));
            }
        }
    }
    None
}

/// A document in which a menu item differs between the program's copy and the image: the copy holds the low value,
/// the image the high one.
fn differing_item(layout: &str, function: bool) -> (Vec<u8>, &'static menu::MenuItem) {
    let (m, low, high) = two_values(function).expect("a menu item that two values tell apart");
    let mut b = used(layout);
    let rs = region("radio_specific").offset;
    put_cells(&mut b, rs, m.rt_cells.iter().copied(), &low);
    let img = region(&format!("image_{layout}")).offset;
    put_cells(
        &mut b,
        img,
        m.cells.iter().map(|c| (c.offset, c.size)),
        &high,
    );
    (b, m)
}

#[test]
fn a_menu_setting_that_differs_between_the_copy_and_the_image_survives() {
    for layout in LAYOUTS {
        for function in [false, true] {
            let (b, m) = differing_item(layout, function);
            round_trips(&b);
            // the document keeps the image value apart from the program's copy
            let v = &lossless(&b)["vendor"]["rtsystems"];
            let kept = if function {
                &v["fields_image"]
            } else {
                &v["settings_image"]
            };
            assert!(
                kept.as_object().is_some_and(|o| !o.is_empty()),
                "{}: the image value is not kept",
                m.key
            );
            // the copy is read from the program's copy, the image from the image
            let out = import(&lossless(&b)).unwrap();
            let rs = region("radio_specific").offset;
            let img = region(&format!("image_{layout}")).offset;
            let take = |base: usize, cells: Vec<(usize, usize)>| -> Vec<u8> {
                cells
                    .into_iter()
                    .flat_map(|(o, n)| out[base + o..base + o + n].to_vec())
                    .collect()
            };
            let copy = take(rs, m.rt_cells.clone());
            let image = take(img, m.cells.iter().map(|c| (c.offset, c.size)).collect());
            assert_ne!(copy, image);
        }
    }
}

#[test]
fn a_menu_item_without_a_value_is_refused_even_when_the_image_copy_is_kept() {
    for layout in LAYOUTS {
        let (b, m) = differing_item(layout, false);
        let mut doc = lossless(&b);
        let v = &doc["vendor"]["rtsystems"];
        assert!(
            v["settings_image"].get(m.key).is_some(),
            "{}: the image value is not kept",
            m.key
        );
        walker_set(&mut doc, m.doc_key, Value::Null);
        if let Some(raw) = doc["vendor"]["rtsystems"]["settings_raw"].as_object_mut() {
            raw.remove(m.key);
        }
        let message = refused(&doc, m.key);
        assert!(message.contains(m.doc_key), "{message}");
    }
}

#[test]
fn an_other_field_that_differs_between_the_copy_and_the_image_survives() {
    for layout in LAYOUTS {
        let b = used(layout);
        let fields = rt::other_locations(&b, layout).unwrap();
        // a one-byte field that both copies hold: the program's copy gets 1, the image 2
        let (dk, rs, img, _) = fields
            .iter()
            .find(|(dk, rs, img, size)| {
                *size == 1 && rs != img && dk.starts_with("other.function.")
            })
            .expect("a one-byte other field")
            .clone();
        let mut c = b.clone();
        c[rs] = 1;
        c[img] = 2;
        round_trips(&c);
        let v = &lossless(&c)["vendor"]["rtsystems"]["fields_image"];
        assert!(v.as_object().is_some_and(|o| !o.is_empty()), "{dk}");
    }
}

#[test]
fn a_record_area_copy_that_differs_from_the_image_survives() {
    let size = image::record_size().unwrap();
    let dr = ftx1_spec().record(DR).unwrap().size;
    let field = |k: &str| ftx1_spec().field(k).unwrap().offset;
    for layout in LAYOUTS {
        let b = used(layout);
        // the program's copies of the QMB, VFO and status band-memory records, and of the PMG records
        let places = [
            ("qmb", region("rs_qmb").offset, size),
            (
                "vfo",
                region("rs_vfo").offset + field("ftx1.vfo.work_channels"),
                size,
            ),
            (
                "status",
                region("rs_status").offset + field("ftx1.status.band_memory"),
                size,
            ),
            ("pmg", region("rs_pmg").offset, dr),
        ];
        for (what, at, n) in places {
            let mut c = b.clone();
            c[at..at + n].fill(0x5A);
            c[at] = 0x5B;
            round_trips(&c);
            assert!(
                KIT.build(&KIT.parse(&c).unwrap()).unwrap()[at..at + n] == c[at..at + n],
                "{what}"
            );
        }
    }
}

#[test]
fn a_changed_repeater_shift_setting_converts_the_channels_with_the_new_shift_as_the_core_does() {
    let b = used("new");
    let mut plain = export_of(&b, ExportMode::Plain);
    let key = crate::rt_conv::rules().unwrap().band_doc_keys()[0];
    let before = rigpack_codec::format::walker::get_path(&plain, key).and_then(Value::as_i64);
    let item = menu::item_by_doc_key(key).unwrap();
    let max = item.value["max"].as_i64().unwrap();
    let changed = if before == Some(max) { 0 } else { max };
    walker_set(&mut plain, key, json!(changed));
    let ours = import(&plain).unwrap();
    let core = jayt_core::import(&plain, jayt_core::ImportOptions::default()).unwrap();
    assert!(ours == core);
    assert!(ours != b);
}

fn walker_set(doc: &mut Value, path: &str, v: Value) {
    rigpack_codec::format::walker::set_path(doc.as_object_mut().unwrap(), path, v);
}

/// The first channel of the lossless document of `used`, with its vendor entry: a radio value is changed so that the
/// `radio_digest` no longer matches, and the import equals the import of the core.
#[test]
fn a_changed_radio_value_drops_the_overrides_and_keeps_the_rt_values_as_the_core_does() {
    let mut b = blank("new");
    // an automatic shift that is degraded gives a document value that the radio value cannot tell (an override)
    put_slot(
        &mut b,
        0,
        &[
            ("rx", 145_700_000),
            ("tx", 145_700_000),
            ("offset", 500_000),
            ("direction", 6),
            ("mode", 5),
        ],
    );
    let mut doc = lossless(&b);
    let ve = &mut doc["vendor"]["rtsystems"]["channels"][0];
    assert!(ve.get("overrides").is_some(), "{ve}");
    ve["comment"] = json!("kept");
    ve["rt"] = json!({"skip_raw": 3});
    let kept = import(&doc).unwrap();
    assert!(kept == jayt_core::import(&doc, jayt_core::ImportOptions::default()).unwrap());
    // the radio values change: the digest no longer matches
    doc["channels"][0]["freq_hz"] = json!(145_800_000);
    let changed = import(&doc).unwrap();
    assert!(changed == jayt_core::import(&doc, jayt_core::ImportOptions::default()).unwrap());
    assert!(changed != kept);
    let again = lossless(&changed);
    let ve = &again["vendor"]["rtsystems"]["channels"][0];
    assert_eq!(ve["comment"], "kept");
    assert_eq!(ve["rt"], json!({"skip_raw": 3}));
    // the override of the old radio values (the degraded automatic shift) is gone, and no channel value carries it
    assert!(ve.get("overrides").is_none(), "{ve}");
    let ch = &again["channels"][0];
    assert_eq!(ch["freq_hz"], 145_800_000);
    assert_ne!(
        ch["rpt"],
        doc["vendor"]["rtsystems"]["channels"][0]["overrides"]["rpt"]
    );
}

#[test]
fn derived_bitmap_bits_of_slots_without_a_channel_are_dropped_and_extra_bits_kept() {
    let mut doc = lossless(&used("new"));
    let mi = &mut doc["vendor"]["rtsystems"]["image"]["mem_ch_info"];
    mi["derived_bits"]["mag_all"] = json!([700]);
    mi["extra_bits"] = json!({"mag_vhf": [701]});
    let ours = import(&doc).unwrap();
    assert!(ours == jayt_core::import(&doc, jayt_core::ImportOptions::default()).unwrap());
    let back = lossless(&ours);
    let mi = &back["vendor"]["rtsystems"]["image"]["mem_ch_info"];
    assert_eq!(mi["derived_bits"]["mag_all"], json!([]));
    assert_eq!(mi["extra_bits"]["mag_vhf"], json!([701]));
}

#[test]
fn a_recorded_country_other_than_the_default_gives_the_bytes_of_the_core() {
    // a channel with the automatic repeater shift on 145.7 MHz: the default country of the document (4) has an ARS
    // range there, countries 1, 2 and 6 have none, so the transmit frequency the conversion writes differs
    let mut base = lossless(&used("new"));
    assert_eq!(
        base["vendor"]["rtsystems"]["conversion"]["radio_country"],
        4
    );
    base["channels"][0]["freq_hz"] = json!(145_700_000);
    base["channels"][0]["rpt"] = json!("ARS");
    let default = import(&base).unwrap();
    assert!(default == jayt_core::import(&base, jayt_core::ImportOptions::default()).unwrap());
    let mut built = 0;
    for country in [1, 2, 6] {
        let mut doc = base.clone();
        doc["vendor"]["rtsystems"]["conversion"]["radio_country"] = json!(country);
        let ours = import(&doc);
        let core = jayt_core::import(&doc, jayt_core::ImportOptions::default());
        match (ours, core) {
            (Ok(o), Ok(c)) => {
                assert!(o == c, "country {country}");
                assert!(
                    o != default,
                    "country {country} gives the bytes of the default country"
                );
                built += 1;
            }
            (Err(_), Err(_)) => {}
            (o, c) => panic!("country {country}: {:?} / {:?}", o.is_ok(), c.is_ok()),
        }
    }
    assert!(built > 0, "no country other than the default was built");
}

// ------------------------------------------------------------------------------------------------ the header

fn header_of(bytes: &[u8]) -> Value {
    export_of(bytes, ExportMode::Plain)["vendor"]["rtsystems"]["header"].clone()
}

#[test]
fn a_header_that_changed_is_rebuilt_with_its_checksum_and_one_that_did_not_is_kept() {
    let b = used("new");
    let hdr = ftx1_spec().record("ftx1_rt.header").unwrap().size;
    let mut doc = lossless(&b);
    doc["vendor"]["rtsystems"]["header"]["radio_name"] = json!("NEWNAME");
    let out = import(&doc).unwrap();
    assert_eq!(header_of(&out)["radio_name"], "NEWNAME");
    let sum = out[..hdr - 1].iter().fold(0u8, |a, &x| a.wrapping_add(x));
    assert_eq!(out[hdr - 1], sum);
    assert_ne!(&out[..hdr], &b[..hdr]);
    // unchanged fields: the header bytes of the source, also with a wrong checksum
    let mut wrong = b.clone();
    wrong[hdr - 1] = 7;
    round_trips(&wrong);
    assert_eq!(import(&lossless(&wrong)).unwrap()[hdr - 1], 7);
    // a raw header that is no base64 or has the wrong length is ignored
    for raw in ["!!not base64!!", "AAAA"] {
        let mut doc = lossless(&blank("new"));
        doc["vendor"]["rtsystems"]["rebuild"]["header_b64"] = json!(raw);
        assert!(import(&doc).unwrap() == blank("new"));
    }
    // no header: refused
    let mut doc = lossless(&b);
    doc["vendor"]["rtsystems"]
        .as_object_mut()
        .unwrap()
        .remove("header");
    assert!(matches!(import(&doc), Err(Error::Document(_))));
}

// ------------------------------------------------------------------------------------------------ refusals

fn refused(doc: &Value, what: &str) -> String {
    match import(doc) {
        Err(Error::Document(m)) => m,
        other => panic!(
            "{what}: expected a document error, got {:?}",
            other.map(|b| b.len())
        ),
    }
}

#[test]
fn a_template_of_another_format_is_refused_and_an_rt_template_is_merged() {
    let doc = lossless(&blank("new"));
    let options = ImportOptions {
        template: Some(blank("new")),
        ..ImportOptions::default()
    };
    // an RT file as the template: the document builds the file again
    let got = KIT.import(&doc, &options).unwrap();
    assert_eq!(got, blank("new"));
    // a file of another format is no template of an RT import
    let other = ImportOptions {
        template: Some(vec![0u8; 129_011]),
        ..ImportOptions::default()
    };
    match KIT.import(&doc, &other) {
        Err(Error::Document(m)) => {
            assert!(m.contains("template") && m.contains("RT Systems"), "{m}")
        }
        other => panic!("{:?}", other.map(|b| b.len())),
    }
}

#[test]
fn an_incomplete_or_invalid_document_is_refused_and_says_what_is_wrong() {
    let b = used("new");
    let good = lossless(&b);
    let edit = |f: &dyn Fn(&mut Value)| {
        let mut d = good.clone();
        f(&mut d);
        d
    };
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "no vendor section",
            edit(&|d| d["vendor"].as_object_mut().unwrap().clear()),
            "vendor.rtsystems",
        ),
        (
            "no vendor at all",
            edit(&|d| {
                d.as_object_mut().unwrap().remove("vendor");
            }),
            "vendor.rtsystems",
        ),
        (
            "no country",
            edit(&|d| {
                d["vendor"]["rtsystems"]["conversion"]
                    .as_object_mut()
                    .unwrap()
                    .remove("radio_country");
            }),
            "country",
        ),
        (
            "no layout",
            edit(&|d| {
                d.as_object_mut().unwrap().remove("layout");
            }),
            "layout",
        ),
        (
            "unknown layout",
            edit(&|d| d["layout"] = json!("huge")),
            "layout",
        ),
        (
            "no image state",
            edit(&|d| {
                d["source"].as_object_mut().unwrap().remove("image_state");
                d["vendor"]["rtsystems"]["container"]
                    .as_object_mut()
                    .unwrap()
                    .remove("image_state");
            }),
            "image state",
        ),
        (
            "image state of the wrong length",
            edit(&|d| d["source"]["image_state"] = json!("READ")),
            "image state",
        ),
        (
            "total size below the layout",
            edit(&|d| d["vendor"]["rtsystems"]["container"]["total_size"] = json!(100)),
            "total_size",
        ),
        (
            "unknown range outside the file",
            edit(&|d| {
                d["vendor"]["rtsystems"]["unknown_hex"] =
                    json!([{"offset": 99_999_999, "length": 2, "unknown_hex": "0000"}]);
            }),
            "unknown_hex",
        ),
        (
            "run beyond the last slot",
            edit(&|d| {
                let rec = "00".repeat(ftx1_spec().record(DR).unwrap().size);
                d["vendor"]["rtsystems"]["unused_slot_records"] =
                    json!([{"first_slot": 1_000_000, "count": 5, "record_hex": rec}]);
            }),
            "beyond",
        ),
        (
            "slot out of range",
            edit(&|d| d["channels"] = json!([{"slot": 1_000_000}])),
            "slot",
        ),
        (
            "index out of range",
            edit(&|d| {
                d["home"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"index": 99, "band": "x"}));
            }),
            "home entry",
        ),
        (
            "entry that is not an object",
            edit(&|d| d["channels"] = json!([5])),
            "object",
        ),
        (
            "entry without a slot or a number",
            edit(&|d| d["channels"] = json!([{"name": "x"}])),
            "slot or a number",
        ),
        (
            "entry with an unknown number label",
            edit(&|d| d["channels"] = json!([{"number": "no such label"}])),
            "labelled",
        ),
    ];
    for (what, doc, word) in cases {
        let m = refused(&doc, what);
        assert!(m.contains(word), "{what}: {m}");
    }
}

// ------------------------------------------------------------------------------------------------ rt_filter_limits

fn limit_params() -> (i64, i64, i64, i64) {
    let p = crate::normalise::params("rt_filter_limits").unwrap();
    let of = |key: &str, what: &str| {
        p["values"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["key"] == key)
            .unwrap()[what]
            .as_i64()
            .unwrap()
    };
    (
        of("cont_hz", "min"),
        of("cont_hz", "max"),
        of("notch_hz", "min"),
        of("notch_hz", "max"),
    )
}

#[test]
fn filter_limits_clamp_the_positions_and_the_notes_equal_those_of_the_core() {
    let (cmin, cmax, nmin, nmax) = limit_params();
    let doc = json!({
        "channels": [
            {"modes": {"ssb": {"cont_hz": cmin - 1, "notch_hz": nmax + 1}}},
            {"modes": {"ssb": {"cont_hz": cmin - 1, "notch_hz": nmin + 1}, "cw": {"cont_hz": cmax + 7, "notch_hz": 0}}}
        ],
        "home": [{"modes": {"am": {"cont_hz": 0, "notch_hz": nmin - 1}}}],
        "special": {"five_mhz": [], "emg": []},
        "pms": []
    });
    let mut clamped = doc.clone();
    let notes = rt::clamp_limits(&mut clamped).unwrap();
    let m = |p: &str| clamped.pointer(p).and_then(Value::as_i64);
    assert_eq!(m("/channels/0/modes/ssb/cont_hz"), Some(cmin));
    assert_eq!(m("/channels/0/modes/ssb/notch_hz"), Some(nmax));
    // a value inside the limits and a stored 0 do not change
    assert_eq!(m("/channels/1/modes/ssb/notch_hz"), Some(nmin + 1));
    assert_eq!(m("/channels/1/modes/cw/notch_hz"), Some(0));
    assert_eq!(m(&format!("/{}/0/modes/am/cont_hz", "home")), Some(0));
    assert_eq!(m("/channels/1/modes/cw/cont_hz"), Some(cmax));
    assert_eq!(m(&format!("/{}/0/modes/am/notch_hz", "home")), Some(nmin));
    // one note per distinct change, the same text and order as the core
    assert_eq!(notes.len(), 4);
    let core = jayt_core::format::ftx1_rt::filter_limit_notes(&doc).unwrap();
    assert_eq!(notes, core);
    assert_eq!(rt::filter_limit_notes(&doc).unwrap(), core);
    // a document with a vendor.rtsystems section is not clamped and gives no notes
    let mut with = doc.clone();
    with["vendor"] = json!({"rtsystems": {}});
    assert!(rt::filter_limit_notes(&with).unwrap().is_empty());
    assert!(no_limit_notes(&with));
}

fn no_limit_notes(doc: &Value) -> bool {
    jayt_core::format::ftx1_rt::filter_limit_notes(doc)
        .unwrap()
        .is_empty()
}

#[test]
fn a_document_without_the_vendor_section_is_clamped_and_then_refused() {
    let (cmin, ..) = limit_params();
    let mut doc = lossless(&blank("new"));
    doc.as_object_mut().unwrap().remove("vendor");
    doc["channels"] = json!([{"slot": 0, "modes": {"ssb": {"cont_hz": cmin - 1}}}]);
    // without a country the usage error comes first; with one, the rule says why an RT file cannot be built from defaults
    let m = refused(&doc, "no vendor section and no country");
    assert!(m.contains("missing-country"), "{m}");
    let e = KIT
        .import(
            &doc,
            &ImportOptions {
                to: Some("ftx1_rt".into()),
                options: PackOptions::from([("country".to_owned(), "c1".to_owned())]),
                ..ImportOptions::default()
            },
        )
        .unwrap_err();
    let want = crate::normalise::params("template_free").unwrap()["formats"]["ftx1_rt"]["refusal"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(matches!(&e, Error::Document(m) if *m == want), "{e}");
}

/// A radio entry whose `record_hex` is longer than a radio record is refused, also when its first bytes decode to the
/// entry: written whole it would overwrite the bytes behind the record.
#[test]
fn a_radio_record_hex_of_the_wrong_length_is_refused() {
    let b = used("new");
    let good = lossless(&b);
    let cr = image::record_size().unwrap();
    let home = good["vendor"]["rtsystems"]["image"]["home"][0].clone();
    assert!(home.get("record_hex").is_none(), "{home}");
    // the made-up image home record is all zero: a record_hex of exactly one record rebuilds the same file
    let mut exact = good.clone();
    exact["vendor"]["rtsystems"]["image"]["home"][0]["record_hex"] = json!("00".repeat(cr));
    assert!(import(&exact).unwrap() == b);
    // the same entry as an image channel of slot 0
    let mut channel = home.clone();
    for key in ["band", "index"] {
        channel.as_object_mut().unwrap().remove(key);
    }
    channel["slot"] = json!(0);
    for (what, long) in [
        ("1 byte more", "00".repeat(cr) + "AA"),
        ("1 byte less", "00".repeat(cr - 1)),
    ] {
        let mut d = good.clone();
        d["vendor"]["rtsystems"]["image"]["home"][0]["record_hex"] = json!(long);
        let m = refused(&d, what);
        assert!(
            m.contains("record_hex") && m.contains(&cr.to_string()),
            "{what}: {m}"
        );
        let mut d = good.clone();
        let mut c = channel.clone();
        c["record_hex"] = json!(long);
        d["vendor"]["rtsystems"]["image"]["channels"] = json!([c]);
        let m = refused(&d, what);
        assert!(
            m.contains("record_hex") && m.contains(&cr.to_string()),
            "{what}: {m}"
        );
    }
}

/// The fill byte of the image's extra area is one byte: a larger value is refused, not cut to its low byte.
#[test]
fn an_image_extra_fill_above_one_byte_is_refused() {
    let b = used("new");
    let mut d = lossless(&b);
    d["vendor"]["rtsystems"]["container"]["image_extra_fill"] = json!(255);
    assert!(import(&d).is_ok());
    for fill in [256, 511] {
        d["vendor"]["rtsystems"]["container"]["image_extra_fill"] = json!(fill);
        let m = refused(&d, "fill");
        assert!(
            m.contains("image_extra_fill") && m.contains("255"),
            "{fill}: {m}"
        );
    }
}
