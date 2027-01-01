//! RT documents against `jayt-core` beyond the fixtures as they are: detection deviations, imports of changed
//! documents, templates, check violations and the kit findings in an RT document. Every changed file is made here from
//! a synthetic fixture.

use rigpack_codec::{ExportMode, ExportOptions, ImportOptions};
use serde_json::{json, Value};

use super::*;

fn fixture(name: &str) -> Vec<u8> {
    fs::read(conformance().join("files").join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn base() -> Vec<u8> {
    fixture("synthetic_ft3185_rt_settings.FT3185")
}

fn offset(region: &str) -> usize {
    ft3185_spec()
        .region(region)
        .unwrap_or_else(|| panic!("{region}"))
        .offset
}

/// The header checksum (the sum of bytes 0 to 92).
fn rechecksum(bytes: &mut [u8]) {
    bytes[93] = bytes[..93].iter().fold(0u8, |a, &x| a.wrapping_add(x));
}

fn with(mut bytes: Vec<u8>, at: usize, patch: &[u8]) -> Vec<u8> {
    bytes[at..at + patch.len()].copy_from_slice(patch);
    bytes
}

fn lossless(bytes: &[u8]) -> Value {
    KIT.parse(bytes)
        .unwrap()
        .export(ExportOptions {
            mode: ExportMode::Lossless,
        })
        .unwrap()
}

/// Import `doc` through both paths: the same bytes, or both refuse.
fn import_both(doc: &Value, template: Option<&[u8]>, what: &str) -> Option<Vec<u8>> {
    let kit = KIT.import(
        doc,
        &ImportOptions {
            template: template.map(<[u8]>::to_vec),
            ..ImportOptions::default()
        },
    );
    let core = jayt_core::import(
        doc,
        jayt_core::ImportOptions {
            to: None,
            template: template.map(<[u8]>::to_vec),
            ..jayt_core::ImportOptions::default()
        },
    );
    match (kit, core) {
        (Ok(k), Ok(c)) => {
            assert!(k == c, "{what}: {}", first_difference(&k, &c));
            Some(k)
        }
        (Err(_), Err(_)) => None,
        (k, c) => panic!(
            "{what}: kit {:?}, jayt {:?}",
            k.map(|b| b.len()),
            c.map(|b| b.len())
        ),
    }
}

#[test]
fn detection_and_loose_identification_follow_the_core() {
    let b = base();
    let size = b.len();
    let marker = offset("ft3185_rt.image_state");
    let mut long = b.clone();
    long.push(0);
    let cases = [
        ("fixture", b.clone()),
        ("header size byte", with(b.clone(), 0, &[95])),
        ("name prefix", with(b.clone(), 1, b"X")),
        ("checksum", with(b.clone(), 93, &[b[93].wrapping_add(1)])),
        ("file version", with(b.clone(), 37, &[9])),
        ("marker", with(b.clone(), marker, b"UNKNOWN--")),
        ("short", b[..size - 1].to_vec()),
        ("long", long),
        ("header only", b[..94].to_vec()),
        ("three bytes", b[..3].to_vec()),
        ("empty", Vec::new()),
    ];
    for (what, bytes) in cases {
        let kit = jayt_pack_ft3185::detect(&bytes).ok().map(|d| d.format);
        let core = jayt_core::detect(&bytes).ok().map(|d| d.format);
        assert_eq!(kit, core, "{what}");
        assert_eq!(findings_difference(what, &bytes), None, "{what}");
    }
}

#[test]
fn a_changed_document_imports_to_the_bytes_of_the_core() {
    let b = base();
    let doc = lossless(&b);
    let mut changed = doc.clone();
    changed["channels"][0]["freq_hz"] = json!(145_500_000);
    changed["channels"][0]["name"] = json!("TEST");
    import_both(&changed, None, "channel");
    let mut changed = doc.clone();
    changed["settings"]["dt_mem"][0] = json!("123");
    let out = import_both(&changed, None, "DTMF").unwrap();
    assert!(out != b);

    // a setting changes the set-mode copy, and the embedded image stays as the core leaves it
    let mut changed = doc.clone();
    changed["settings"]["pag_cdr"] = json!("07.08");
    let out = import_both(&changed, None, "setting").unwrap();
    let image = offset("ft3185_rt.image");
    let set = offset("ft3185_rt.rs_set_mode");
    assert!(out[set..set + 112] != b[set..set + 112]);
    assert!(out[image..] == b[image..]);

    // templates: the document supplies what it has, the template the rest
    let mut partial = doc.clone();
    partial.as_object_mut().unwrap().remove("vendor");
    import_both(&partial, Some(&b), "RT template");
    let template = serde_json::to_vec(&doc).unwrap();
    import_both(&partial, Some(&template), "JSON template");
    let image_file = fixture("synthetic_ft3185_image_basic.bin");
    import_both(&partial, Some(&image_file), "image template");
    import_both(&doc, Some(&b[..100]), "short template");
}

#[test]
fn a_malformed_document_is_refused_by_both_paths() {
    let doc = lossless(&base());
    type Change = fn(&mut Value);
    let cases: [(&str, Change); 8] = [
        ("radio", |d| d["radio"] = json!("FTX-1")),
        ("slot twice", |d| {
            let e = d["channels"][0].clone();
            d["channels"].as_array_mut().unwrap().push(e);
        }),
        ("slot outside its list", |d| {
            d["channels"][0]["slot"] = json!(210)
        }),
        ("PMG channels", |d| {
            d["pmg"]["channels"].as_array_mut().unwrap().pop();
        }),
        ("DTMF memories", |d| {
            d["settings"]["dt_mem"].as_array_mut().unwrap().pop();
        }),
        ("weather names", |d| {
            d["vendor"]["rtsystems"]["rs"]["wx_names"] = json!([])
        }),
        ("unused slot run", |d| {
            d["vendor"]["rtsystems"]["unused_slot_records"] = json!([{"first_slot": 1}])
        }),
        ("unknown_hex outside the file", |d| {
            d["vendor"]["rtsystems"]["unknown_hex"] =
                json!([{"name": "x", "offset": 80_000, "unknown_hex": "01"}])
        }),
    ];
    for (what, change) in cases {
        let mut d = doc.clone();
        change(&mut d);
        assert_eq!(import_both(&d, None, what), None, "{what}");
    }
}

#[test]
fn a_non_text_dtmf_memory_is_kept_as_hex_by_both_paths() {
    let dtmf = offset("ft3185_rt.dtmf");
    let bytes = with(base(), dtmf, &[0xC3, 0xA4]);
    let doc = lossless(&bytes);
    assert_eq!(
        doc["settings"]["dt_mem"][0]["hex"].as_str().unwrap().len(),
        66
    );
    assert!(import_both(&doc, None, "non-text dtmf").unwrap() == bytes);
    assert!(jayt_core::parse(&bytes).unwrap().build().unwrap() == bytes);
}

#[test]
fn each_violation_gives_the_findings_of_the_core() {
    let b = base();
    let image = offset("ft3185_rt.image");
    let common = offset("ft3185_rt.common");
    let pmg = offset("ft3185_rt.rs_pmg_image");
    let set = offset("ft3185_rt.rs_set_mode");
    let version = ft3185_spec().field("ft3185_rt.common.struct_version");
    let mut header = with(b.clone(), 37, &[4]);
    rechecksum(&mut header);
    let cases = [
        ("header constants", header),
        ("checksum", with(b.clone(), 93, &[b[93].wrapping_add(1)])),
        (
            "struct version",
            with(b.clone(), common + version.unwrap().offset, &[0x7F]),
        ),
        ("common bytes", with(b.clone(), common, &[0xEE; 40])),
        ("model code", with(b.clone(), image, b"XX")),
        ("image enum", with(b.clone(), image + 709 + 3, &[0xFF])),
        ("set-mode copy", with(b.clone(), set, &[0xFF; 29])),
        ("set-mode rest", with(b.clone(), set + 29, &[0xFF; 83])),
        ("PMG copy", with(b.clone(), pmg, &[0xFF; 83])),
        ("PMG copy bit", with(b.clone(), pmg, &[0x11])),
        (
            "unused record",
            with(b.clone(), 94 + 100 * 295 + 1, &[0xFF; 100]),
        ),
    ];
    for (what, bytes) in cases {
        assert_eq!(findings_difference(what, &bytes), None, "{what}");
    }
}

/// One byte at a time, at a sample of places of every region: the findings of both paths agree.
#[test]
fn a_sample_of_single_byte_changes_gives_the_findings_of_the_core() {
    let b = base();
    let spec = ft3185_spec();
    let mut places = Vec::new();
    // the first record of each counted region and every byte of the rest, the image sampled
    places.extend(0..94 + 295);
    places.extend(
        spec.region("ft3185_rt.limit")
            .map(|r| r.offset..r.offset + 295)
            .unwrap(),
    );
    places.extend(offset("ft3185_rt.vfo")..offset("ft3185_rt.dtmf"));
    places.extend((offset("ft3185_rt.rs_flags")..offset("ft3185_rt.image")).step_by(1));
    places.extend((offset("ft3185_rt.image")..b.len()).step_by(37));
    let mut failures = Vec::new();
    for at in places {
        for value in [0x00u8, 0x01, 0xFF] {
            if b[at] == value {
                continue;
            }
            let bytes = with(b.clone(), at, &[value]);
            if let Some(d) = findings_difference("sweep", &bytes) {
                failures.push(format!("{at}={value:#04x}: {d}"));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} differences:\n{}",
        failures.len(),
        failures
            .iter()
            .take(40)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn the_kit_findings_show_in_an_rt_document_and_only_they_are_set_aside() {
    let b = base();
    let image = offset("ft3185_rt.image");
    let at = image + pag_cdr_offset();
    // K1 is closed: a stored 0 below the range is "not set" for both paths
    let k1 = with(b.clone(), at, &[0x00, 0x33]);
    let (kit, core) = offsets_of(&k1, "value");
    assert!(
        !kit.contains(&at) && !core.contains(&at),
        "{kit:?} {core:?}"
    );
    assert_eq!(findings_difference("k1", &k1), None);
    // K2: rigpack #414 fixed it at the pin, so neither path has a finding at the byte
    let k2 = with(b.clone(), image + k2_offset(), &[0x04]);
    let (kit, core) = offsets_of(&k2, "known-undecoded");
    assert!(!kit.contains(&(image + k2_offset())), "{kit:?}");
    assert!(!core.contains(&(image + k2_offset())), "{core:?}");
    assert_eq!(findings_difference("k2", &k2), None);
    // K3
    let k3 = with(b.clone(), at, &[0x33, 0x33]);
    let (kit, core) = offsets_of(&k3, "value");
    assert!(
        kit.contains(&(at + 1)) && !core.contains(&(at + 1)),
        "{kit:?} {core:?}"
    );
    assert_eq!(findings_difference("k3", &k3), None);

    // just outside each condition, a finding that only the kit has is a difference
    let found = |code: &str, offset: usize, message: &str| KitFinding {
        row: (code.into(), "error".into(), Some(offset), "region".into()),
        message: message.into(),
    };
    let differs =
        |f: KitFinding, core: &[Row]| difference_of(ft3185_spec(), &k3, &[f], core).is_some();
    assert!(differs(
        found("known-undecoded", k2_offset(), "content"),
        &[]
    ));
    let zero = "ft3185.set_mode.pag_cdr: 0 is outside its range";
    assert!(differs(found("value", at, zero), &[]));
    let later = "ft3185.set_mode.pag_cdr: 51 is outside its range";
    assert!(differs(found("value", at + 1, later), &[]));
    let row: Row = ("value".into(), "error".into(), Some(at), "region".into());
    assert!(difference_of(ft3185_spec(), &k3, &[], &[row]).is_some());
}

// ---- the HOME flag bits and the DTMF memory bytes: pack and core give the same documents and bytes

fn home_flag() -> usize {
    offset("ft3185_rt.image") + offset("ft3185_image.home_info")
}

fn with_dtmf(mut b: Vec<u8>, i: usize, field: &[u8]) -> Vec<u8> {
    let at = offset("ft3185_rt.dtmf") + 33 * i;
    b[at..at + 33].fill(0);
    b[at..at + field.len()].copy_from_slice(field);
    b
}

/// Both codecs: the same documents (plain and lossless), the same rebuilt bytes, and the file back from the lossless
/// document and from the plain document with the file as template.
fn assert_parity(b: &[u8], what: &str) {
    let parsed = KIT.parse(b).unwrap();
    assert!(KIT.build(&parsed).unwrap() == b, "{what}: build");
    assert!(
        jayt_core::parse(b).unwrap().build().unwrap() == b,
        "{what}: core build"
    );
    for (kit_mode, core_mode) in [
        (ExportMode::Lossless, jayt_core::ExportMode::Lossless),
        (ExportMode::Plain, jayt_core::ExportMode::Plain),
    ] {
        let kit = parsed.export(ExportOptions { mode: kit_mode }).unwrap();
        let core = jayt_core::parse(b)
            .unwrap()
            .export(jayt_core::ExportOptions {
                mode: core_mode,
                country: None,
            })
            .unwrap();
        assert_eq!(kit, core, "{what}: documents");
    }
    let doc = lossless(b);
    assert!(
        import_both(&doc, None, what).unwrap() == b,
        "{what}: import"
    );
    let plain = KIT
        .parse(b)
        .unwrap()
        .export(ExportOptions {
            mode: ExportMode::Plain,
        })
        .unwrap();
    assert!(
        import_both(&plain, Some(b), what).unwrap() == b,
        "{what}: plain import"
    );
}

#[test]
fn home_flag_high_bits_and_dtmf_bytes_are_the_same_in_both_codecs() {
    let b = base();
    let mut high = b.clone();
    high[home_flag()] = (high[home_flag()] & 0x0F) | 0x10;
    assert_parity(&high, "home 0x1_");
    let doc = lossless(&high);
    assert_eq!(
        doc["vendor"]["rtsystems"]["image"]["home_info"]["info_unknown"],
        1
    );
    // a changed doc: both codecs write the same bytes
    let mut set = doc.clone();
    set["vendor"]["rtsystems"]["image"]["home_info"]["info_unknown"] = json!(5);
    let out = import_both(&set, None, "info_unknown 5").unwrap();
    assert_eq!(out[home_flag()] >> 4, 5);

    let mut tail = vec![0u8; 33];
    tail[..3].copy_from_slice(b"123");
    tail[12] = 9;
    for (i, field) in [(0, &b"12-"[..]), (1, &tail[..]), (2, &b"A*#9"[..])] {
        assert_parity(&with_dtmf(b.clone(), i, field), &format!("dtmf {i}"));
    }
    let mut text = lossless(&with_dtmf(b.clone(), 1, &tail));
    text["settings"]["dt_mem"][1] = json!("45");
    let out = import_both(&text, None, "hex to text").unwrap();
    let at = offset("ft3185_rt.dtmf") + 33;
    assert_eq!(out[at..at + 3], [b'4', b'5', 0]);
    let mut bad = text;
    bad["settings"]["dt_mem"][1] = json!({"hex": "3132"});
    assert!(import_both(&bad, None, "short hex").is_none());
}

/// REQ-11 (owner decision of 2026-12-30), over every image and RT file of the conformance set: the plain document of a
/// file without its HOME entry is refused without a template and without a region, and the message names the HOME frequency;
/// with a region it builds a file whose HOME entry is the default of the region, with a note, as jayt builds it.
#[test]
fn a_document_without_home_needs_a_region_and_takes_its_home_default() {
    let mut covered = 0;
    for (name, bytes) in byte_files("files") {
        let Some(format) = format_of(&bytes).filter(|f| f == "ft3185_image" || f == "ft3185_rt")
        else {
            continue;
        };
        let mut doc = KIT
            .parse(&bytes)
            .unwrap()
            .export(ExportOptions {
                mode: ExportMode::Plain,
            })
            .unwrap();
        // a document from elsewhere: no HOME and none of the container parts that make a document complete
        for key in ["home", "unknown_hex", "vendor"] {
            doc.as_object_mut().unwrap().remove(key);
        }
        let options = |region: Option<&str>| ImportOptions {
            to: Some(format.clone()),
            options: region
                .map(|r| rigpack_codec::PackOptions::from([("region".to_owned(), r.to_owned())]))
                .unwrap_or_default(),
            ..ImportOptions::default()
        };
        let e = KIT.import(&doc, &options(None)).unwrap_err().to_string();
        assert!(e.contains("the HOME frequency"), "{name}: {e}");
        let (built, notes) = KIT
            .import_with_notes(&doc, &options(Some("europe")))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let home = lossless(&built)["home"].clone();
        assert_eq!(home.as_array().map(Vec::len), Some(1), "{name}");
        assert!(
            notes
                .iter()
                .any(|n| n.text.to_lowercase().contains("europe")),
            "{name}: {notes:?}"
        );
        // jayt gives the same file and the same notes
        let core = jayt_core::import_with_notes(
            &doc,
            jayt_core::ImportOptions {
                to: Some(format.clone()),
                template: None,
                country: None,
                region: Some("europe".to_owned()),
            },
        );
        if let Ok((b, n)) = core {
            assert_eq!(b, built, "{name}");
            assert_eq!(n, notes.iter().map(|x| x.text.clone()).collect::<Vec<_>>());
        }
        covered += 1;
    }
    assert!(covered > 0);
}
