//! Unit tests of the RT document format (`ftx1_rt`) with made-up bytes, built in code from the spec and compared with
//! `jayt-core`. They read no file and no real data.

use rigpack_codec::{Detected, ExportMode, ExportOptions, ImportOptions, Kit, Pack};
use serde_json::Value;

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

#[test]
fn build_and_import_are_unsupported_and_the_round_trip_is_a_note() {
    let b = blank("new");
    let kit = KIT.parse(&b).unwrap();
    assert!(matches!(
        KIT.build(&kit),
        Err(rigpack_codec::Error::Unsupported(_))
    ));
    for mode in [ExportMode::Plain, ExportMode::Lossless] {
        let doc = kit.export(ExportOptions { mode }).unwrap();
        assert!(matches!(
            KIT.import(&doc, &ImportOptions::default()),
            Err(rigpack_codec::Error::Unsupported(_))
        ));
    }
    let report = KIT.check(&b).unwrap();
    assert!(report.findings.iter().all(|f| f.code != "round-trip"));
}
