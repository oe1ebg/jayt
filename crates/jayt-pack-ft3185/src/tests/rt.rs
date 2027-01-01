//! Unit tests of the RT document format: data-free. The file is assembled here from the spec of the pack and made-up
//! values.

use rigpack_codec::{ExportMode, ExportOptions, ImportOptions};
use serde_json::{json, Value};

use super::{image, KIT};
use crate::ft3185_spec;

fn offset(region: &str) -> usize {
    ft3185_spec()
        .region(region)
        .unwrap_or_else(|| panic!("{region}"))
        .offset
}

/// Put the little-endian number `v` into the field `key` of the record at `at`.
fn put(bytes: &mut [u8], at: usize, key: &str, v: u64) {
    let f = ft3185_spec().field(key).unwrap_or_else(|| panic!("{key}"));
    let le = v.to_le_bytes();
    bytes[at + f.offset..at + f.offset + f.size].copy_from_slice(&le[..f.size]);
}

fn rechecksum(bytes: &mut [u8]) {
    bytes[93] = bytes[..93].iter().fold(0u8, |a, &x| a.wrapping_add(x));
}

/// The set-mode pairs whose range starts above 0, at the image offset `base`.
fn valid_pairs(bytes: &mut [u8], base: usize) {
    for key in ["pag_cdr", "pag_cdt"] {
        let f = ft3185_spec()
            .field(&format!("ft3185.set_mode.{key}"))
            .unwrap();
        bytes[base + f.offset..base + f.offset + 2].copy_from_slice(&[1, 1]);
    }
}

/// A synthetic RT document without any used record; the check has no finding for it.
fn rt() -> Vec<u8> {
    let spec = ft3185_spec();
    let size = spec.format("ft3185_rt").unwrap().layouts[0].size;
    let mut b = vec![0u8; size];
    let p = &spec.normalisation_rule("ft3185_rt_header").unwrap()["params"];
    for f in spec.record_fields("ft3185_rt.header") {
        let name = f.key.rsplit('.').next().unwrap();
        let number = match name {
            "header_size" => Some(94),
            "file_version" => p[name].as_u64(),
            _ => ["_groups", "_offset", "_count"]
                .iter()
                .zip(["groups", "offsets", "counts"])
                .find_map(|(suffix, table)| p[table][name.strip_suffix(suffix)?].as_u64()),
        };
        if let Some(text) = p[name].as_str() {
            b[f.offset..f.offset + text.len()].copy_from_slice(text.as_bytes());
        }
        if let Some(n) = number {
            put(&mut b, 0, &f.key, n);
        }
    }
    rechecksum(&mut b);

    let common = offset("ft3185_rt.common");
    let param = |rule: &str| spec.check_rule(rule).unwrap().params["known"][0].clone();
    put(
        &mut b,
        common,
        "ft3185_rt.common.struct_version",
        param("ft3185_rt_struct_version").as_u64().unwrap(),
    );
    let version: Vec<u64> = param("ft3185_rt_program_versions")
        .as_str()
        .unwrap()
        .split('.')
        .map(|n| n.parse().unwrap())
        .collect();
    for f in spec.record_fields("ft3185_rt.common") {
        let step = f
            .doc_key
            .as_deref()
            .and_then(|k| k.strip_suffix(".version"));
        if let (Some(step), Some(part)) = (step, f.doc_part) {
            if !step.ends_with("send_to") {
                put(&mut b, common, &f.key, version[part]);
            }
        }
    }

    let state = offset("ft3185_rt.image_state");
    b[state..state + 9].copy_from_slice(b"READIMAGE");
    let img = offset("ft3185_rt.image");
    b[img..].copy_from_slice(&image());
    valid_pairs(&mut b, img + offset("ft3185_image.set_mode"));
    valid_pairs(&mut b, offset("ft3185_rt.rs_set_mode"));
    b
}

fn findings(bytes: &[u8]) -> Vec<(String, usize, String)> {
    KIT.check(bytes)
        .unwrap()
        .findings
        .into_iter()
        .map(|f| (f.rule, f.offset.unwrap(), f.region))
        .collect()
}

fn lossless(bytes: &[u8]) -> Value {
    KIT.parse(bytes)
        .unwrap()
        .export(ExportOptions {
            mode: ExportMode::Lossless,
        })
        .unwrap()
}

fn import(doc: &Value, template: Option<&[u8]>) -> rigpack_codec::Result<Vec<u8>> {
    KIT.import(
        doc,
        &ImportOptions {
            template: template.map(<[u8]>::to_vec),
            ..ImportOptions::default()
        },
    )
}

#[test]
fn the_synthetic_document_is_detected_by_content() {
    let b = rt();
    let d = crate::detect(&b).unwrap();
    assert_eq!(
        (&*d.format, &*d.layout, &*d.radio, &*d.pack),
        ("ft3185_rt", "default", "FT-3185", "ft3185")
    );
    assert_eq!(d.notes, Vec::<String>::new());
    assert_eq!(findings(&b), []);
}

#[test]
fn a_deviation_from_the_detection_rule_refuses_or_notes() {
    let b = rt();
    let patched = |at: usize, v: u8| {
        let mut x = b.clone();
        x[at] = v;
        x
    };
    for bad in [patched(0, 95), patched(1, b'X')] {
        assert!(crate::detect(&bad).is_err());
    }
    for noted in [
        patched(93, b[93].wrapping_add(1)),
        patched(37, 9),
        patched(offset("ft3185_rt.image_state"), b'?'),
    ] {
        let d = crate::detect(&noted).unwrap();
        assert!(!d.notes.is_empty());
    }
    let mut long = b.clone();
    long.push(0);
    for bytes in [&b[..b.len() - 1], &long, &b[..94]] {
        assert!(crate::detect(bytes).is_err());
        assert!(crate::detect::loose("ft3185_rt", bytes));
        assert!(!crate::detect::loose("ft3185_image", bytes));
        assert_eq!(
            findings(bytes),
            [("ft3185_rt_layout".into(), 0, "ft3185_rt".into())]
        );
    }
    for bytes in [&b[..3], &[]] {
        assert!(crate::detect(bytes).is_err() && crate::parse(bytes).is_err());
        assert!(!crate::detect::loose("ft3185_rt", bytes));
    }
}

#[test]
fn a_document_parses_and_builds_back_byte_for_byte() {
    let b = rt();
    let parsed = crate::parse(&b).unwrap();
    assert_eq!(parsed.info().unwrap()["image_state"], "READIMAGE");
    assert_eq!(KIT.build(&parsed).unwrap(), b);
    let doc = lossless(&b);
    assert!(doc.get("pack").is_none() && doc.get("layout").is_none());
    assert!(doc.get("stored_derived").is_none());
    assert_eq!(import(&doc, None).unwrap(), b);
}

#[test]
fn the_stored_copies_keep_their_own_bytes() {
    let mut b = rt();
    let set = offset("ft3185_rt.rs_set_mode");
    let tail = offset("ft3185_rt.rs_set_mode_tail");
    let pmg = offset("ft3185_rt.rs_pmg_image");
    // the set-mode copy differs in its first 29 bytes and in the function list; the PMG copy in a channel record and
    // in the count
    let pag = ft3185_spec().field("ft3185.set_mode.pag_cdr").unwrap();
    b[set + pag.offset] = 7;
    let list = ft3185_spec()
        .field("ft3185.set_mode_tail.function_list")
        .unwrap();
    b[tail + list.offset] = 1;
    b[pmg + 7] = 0x12;
    let count = ft3185_spec().field("ft3185.pmg.count").unwrap();
    b[pmg + count.offset] = 2;
    assert_eq!(KIT.build(&crate::parse(&b).unwrap()).unwrap(), b);
    let doc = lossless(&b);
    assert_eq!(doc["settings"]["pag_cdr"], "07.01");
    assert_eq!(doc["pmg"]["count"], 2);
    assert_eq!(import(&doc, None).unwrap(), b);

    // a changed setting goes to the copy, not to the image
    let mut changed = doc.clone();
    changed["settings"]["pag_cdr"] = json!("09.01");
    let out = import(&changed, None).unwrap();
    assert_eq!(out[set + pag.offset], 9);
    let img = offset("ft3185_rt.image");
    assert_eq!(out[img..], b[img..]);
}

#[test]
fn channels_dtmf_memories_and_templates_import() {
    let b = rt();
    let mut doc = lossless(&b);
    // an entry with every key that a zero record decodes to
    let mut entry = crate::format::ft3185_image::record_values(
        &[0u8; 16],
        crate::format::walker::At::new(0, "test"),
    )
    .unwrap();
    entry.insert("slot".into(), 3.into());
    entry.insert("name".into(), "TEST".into());
    entry.insert("freq_hz".into(), 145_500_000.into());
    doc["channels"] = json!([entry]);
    doc["settings"]["dt_mem"][0] = json!("123");
    let out = import(&doc, None).unwrap();
    assert!(out != b);
    let back = lossless(&out);
    assert_eq!(back["channels"][0]["freq_hz"], 145_500_000);
    assert_eq!(back["channels"][0]["name"], "TEST");
    assert_eq!(back["settings"]["dt_mem"][0], "123");
    assert_eq!(import(&back, None).unwrap(), out);
    // an entry that goes away leaves its slot unused in the template
    let mut none = back.clone();
    none["channels"] = json!([]);
    let cleared = import(&none, Some(&out)).unwrap();
    assert_eq!(lossless(&cleared)["channels"], json!([]));

    let mut partial = back.clone();
    partial.as_object_mut().unwrap().remove("vendor");
    assert_eq!(import(&partial, Some(&out)).unwrap(), out);
    let json_template = serde_json::to_vec(&back).unwrap();
    assert_eq!(import(&partial, Some(&json_template)).unwrap(), out);
    assert!(import(&back, Some(&out[..100])).is_err());
    assert!(import(&back, Some(&image())).is_ok());
    // an RT document is also a template of an image
    let mut as_image = lossless(&image());
    as_image.as_object_mut().unwrap().remove("unknown_hex");
    let from_rt = KIT
        .import(
            &as_image,
            &ImportOptions {
                template: Some(out),
                ..ImportOptions::default()
            },
        )
        .unwrap();
    assert_eq!(from_rt.len(), image().len());
}

#[test]
fn an_import_refuses_each_malformed_part() {
    let doc = lossless(&rt());
    type Change = fn(&mut Value);
    let cases: [(&str, Change); 12] = [
        ("radio", |d| d["radio"] = json!("FTX-1")),
        ("channels no list", |d| d["channels"] = json!(1)),
        ("slot outside its list", |d| {
            d["channels"] = json!([{"slot": 210}])
        }),
        ("slot twice", |d| {
            d["channels"] = json!([{"slot": 1}, {"slot": 1}])
        }),
        ("VFO no list", |d| d["vfo"] = json!(1)),
        ("PMG channels", |d| d["pmg"]["channels"] = json!([])),
        ("DTMF memories", |d| d["settings"]["dt_mem"] = json!([""])),
        ("weather names", |d| {
            d["vendor"]["rtsystems"]["rs"]["wx_names"] = json!([])
        }),
        ("unused run", |d| {
            d["vendor"]["rtsystems"]["unused_slot_records"] = json!([{"first_slot": 1}])
        }),
        ("unused run too far", |d| {
            d["vendor"]["rtsystems"]["unused_slot_records"] =
                json!([{"first_slot": 219, "count": 2, "record_hex": "00".repeat(295)}])
        }),
        ("embedded unused run overflows", |d| {
            d["vendor"]["rtsystems"]["image"]["unused_slot_records"] =
                json!([{"first_slot": 1, "count": u64::MAX, "record_hex": "00".repeat(25)}])
        }),
        ("unknown_hex outside", |d| {
            d["vendor"]["rtsystems"]["unknown_hex"] =
                json!([{"name": "x", "offset": 80_000, "unknown_hex": "01"}])
        }),
    ];
    for (what, change) in cases {
        let mut d = doc.clone();
        change(&mut d);
        assert!(import(&d, None).is_err(), "{what}");
    }
}

#[test]
fn a_dtmf_memory_that_is_not_text_is_kept_as_hex() {
    let at = offset("ft3185_rt.dtmf");
    let mut b = rt();
    b[at] = 0xC3;
    assert_eq!(KIT.build(&crate::parse(&b).unwrap()).unwrap(), b);
    let hex = lossless(&b)["settings"]["dt_mem"][0]["hex"].clone();
    assert_eq!(hex.as_str().unwrap().len(), 66);
}

#[test]
fn each_rule_reports_at_its_offset_and_region() {
    let b = rt();
    let common = offset("ft3185_rt.common");
    let image = offset("ft3185_rt.image");
    let state = offset("ft3185_rt.image_state");
    let field = |k: &str| ft3185_spec().field(k).unwrap().offset;
    let patched = |at: usize, v: &[u8]| {
        let mut x = b.clone();
        x[at..at + v.len()].copy_from_slice(v);
        x
    };
    let has = |bytes: &[u8], rule: &str, at: usize, region: &str| {
        let f = findings(bytes);
        assert!(
            f.contains(&(rule.to_owned(), at, region.to_owned())),
            "{rule} at {at}: {f:?}"
        );
    };
    has(
        &patched(93, &[b[93].wrapping_add(1)]),
        "ft3185_rt_header_checksum",
        93,
        "ft3185_rt.header",
    );
    for key in ["radio_name", "file_version", "header_size", "memory_count"] {
        let at = field(&format!("ft3185_rt.header.{key}"));
        let mut x = patched(at, &[b[at].wrapping_add(1)]);
        rechecksum(&mut x);
        // a wrong header size byte is no RT document by detection, only loosely
        has(&x, "ft3185_rt_header_constants", at, "ft3185_rt.header");
    }
    let at = common + field("ft3185_rt.common.struct_version");
    has(
        &patched(at, &[0x7F]),
        "ft3185_rt_struct_version",
        at,
        "ft3185_rt.common",
    );
    assert!(findings(&patched(common, &[0xEE; 40]))
        .iter()
        .any(|f| f.0 == "ft3185_rt_program_versions"));
    has(
        &patched(state, b"UNKNOWN--"),
        "ft3185_rt_image_marker",
        state,
        "ft3185_rt.image_state",
    );
    has(
        &patched(state, &[0xFF; 9]),
        "ft3185_rt_image_marker",
        state,
        "ft3185_rt.image_state",
    );
    has(
        &patched(image, b"XX"),
        "ft3185_image_model_code",
        image,
        "ft3185_image.header",
    );
}

#[test]
fn unused_records_and_the_copies_have_no_value_findings() {
    let b = rt();
    let set = offset("ft3185_rt.rs_set_mode");
    let pmg = offset("ft3185_rt.rs_pmg_image");
    let mut x = b.clone();
    // an unused record (flag clear), the values of both copies and the rest of the set-mode block
    x[offset("ft3185_rt.memory") + 1..offset("ft3185_rt.memory") + 100].fill(0xFF);
    x[set..set + 29].fill(0xFF);
    x[set + 29..set + 112].fill(0x5A);
    assert_eq!(findings(&x), []);
    // the ranges that the image places by field apply to the channel records of the PMG copy
    let mut y = b.clone();
    y[pmg + 16] = 0x11;
    let found = findings(&y);
    assert!(
        found
            .iter()
            .all(|f| f.1 == pmg + 16 && f.2 == "ft3185_rt.rs_pmg_image")
            && found.len() == 2,
        "{found:?}"
    );
    // a used record is checked
    let mut z = b;
    let mem = offset("ft3185_rt.memory");
    z[mem] |= 1;
    let direction = ft3185_spec()
        .field("ft3185_rt.document_record.direction")
        .unwrap();
    z[mem + direction.offset] = 0xFF;
    assert!(findings(&z).iter().any(|f| f.2 == "ft3185_rt.memory"));
}

#[test]
fn the_accounting_regions_keep_the_values_of_the_copies_out() {
    use rigpack_codec::check::accounting::Mount;
    let spec = ft3185_spec();
    let mount = Mount {
        format: "ft3185_rt",
        layout: "default",
        base: 0,
    };
    let regions = crate::check::regions::document(spec, &mount, &rt()).unwrap();
    for r in regions
        .iter()
        .filter(|r| r.key.starts_with("ft3185_rt.rs_set_mode"))
    {
        assert!(r.record.is_none() && r.kind == "unknown", "{}", r.key);
    }
    let set: usize = regions
        .iter()
        .filter(|r| r.key.starts_with("ft3185_rt.rs_set_mode"))
        .map(|r| r.size)
        .sum();
    assert_eq!(set, 112);
    assert_eq!(
        offset("ft3185_rt.rs_set_mode") + set,
        offset("ft3185_rt.rs_pmg_image")
    );
}

#[test]
fn the_kit_findings_in_the_embedded_image_are_reported() {
    let mut b = rt();
    let img = offset("ft3185_rt.image");
    let pag = ft3185_spec().field("ft3185.set_mode.pag_cdr").unwrap();
    let at = img + offset("ft3185_image.set_mode") + pag.offset;
    // a stored 0 below the range is "not set" (`unset_value`); the second element is above the range
    b[at..at + 2].copy_from_slice(&[0, 0x33]);
    let spec = ft3185_spec();
    b[img + offset("ft3185_image.operating_mode")] = 0x04;
    let found = findings(&b);
    assert!(found.iter().any(|f| f.1 == at + 1), "{found:?}");
    assert!(!found.iter().any(|f| f.1 == at), "{found:?}");
    // byte 59 is one whole byte, the operating mode: no path reports a finding there
    let k2 = img + spec.region("ft3185_image.operating_mode").unwrap().offset;
    assert!(!found.iter().any(|f| f.1 == k2), "{k2}: {found:?}");
}

// ---- the HOME flag bits and the DTMF memory bytes of a document survive parse, build and import

fn home_flag() -> usize {
    offset("ft3185_rt.image") + offset("ft3185_image.home_info")
}

fn with_dtmf(base: &[u8], i: usize, field: &[u8]) -> Vec<u8> {
    let at = offset("ft3185_rt.dtmf") + 33 * i;
    let mut b = base.to_vec();
    b[at..at + 33].fill(0);
    b[at..at + field.len()].copy_from_slice(field);
    b
}

/// parse -> build and export(lossless) -> import give the same bytes.
fn assert_identical(b: &[u8], what: &str) {
    assert!(
        KIT.build(&crate::parse(b).unwrap()).unwrap() == b,
        "{what}: build"
    );
    assert!(import(&lossless(b), None).unwrap() == b, "{what}: import");
}

#[test]
fn the_home_flag_high_bits_are_kept_and_follow_info_unknown() {
    let b = rt();
    let info = |d: &Value| d["vendor"]["rtsystems"]["image"]["home_info"].clone();
    assert!(info(&lossless(&b)).get("info_unknown").is_none());
    let mut high = b.clone();
    high[home_flag()] = (high[home_flag()] & 0x0F) | 0x10;
    assert_identical(&high, "0x1_");
    let doc = lossless(&high);
    assert_eq!(info(&doc)["info_unknown"], 1);

    let mut edited = doc.clone();
    let shown = info(&doc)["show_name"].as_bool().unwrap();
    edited["vendor"]["rtsystems"]["image"]["home_info"]["show_name"] = json!(!shown);
    let out = import(&edited, Some(&high)).unwrap();
    assert_eq!((out[home_flag()] ^ high[home_flag()]).count_ones(), 1);
    assert_eq!(out[home_flag()] & 0xF0, 0x10);

    let mut set = doc.clone();
    set["vendor"]["rtsystems"]["image"]["home_info"]["info_unknown"] = json!(3);
    assert_eq!(import(&set, None).unwrap()[home_flag()] >> 4, 3);
    let mut gone = doc;
    gone["vendor"]["rtsystems"]["image"]["home_info"]
        .as_object_mut()
        .unwrap()
        .remove("info_unknown");
    for template in [None, Some(&high[..])] {
        assert_eq!(import(&gone, template).unwrap()[home_flag()] >> 4, 0);
    }
}

#[test]
fn dtmf_memories_keep_their_stored_bytes() {
    let base = rt();
    let at = offset("ft3185_rt.dtmf");
    let dash = with_dtmf(&base, 0, b"12-");
    assert_identical(&dash, "12-");
    assert_eq!(lossless(&dash)["settings"]["dt_mem"][0], "12-");

    let mut tail = vec![0u8; 33];
    tail[..3].copy_from_slice(b"123");
    tail[10..13].copy_from_slice(&[7, 8, 9]);
    let odd = with_dtmf(&base, 1, &tail);
    assert_identical(&odd, "bytes after the NUL");
    let doc = lossless(&odd);
    assert_eq!(
        doc["settings"]["dt_mem"][1]["hex"].as_str().unwrap().len(),
        66
    );
    let mut text = doc.clone();
    text["settings"]["dt_mem"][1] = json!("45");
    let out = import(&text, None).unwrap();
    let mut want = [0u8; 33];
    want[..2].copy_from_slice(b"45");
    assert_eq!(out[at + 33..at + 66], want[..]);

    let plain = with_dtmf(&base, 2, b"A*#9");
    assert_identical(&plain, "plain text");
    assert_eq!(lossless(&plain)["settings"]["dt_mem"][2], "A*#9");

    let mut bad = doc;
    bad["settings"]["dt_mem"][1] = json!({"hex": "3132"});
    assert!(import(&bad, None)
        .unwrap_err()
        .to_string()
        .contains("dt_mem[1]"));
}

// ---- byte 59 of the embedded image is one whole operating mode (R9)

#[test]
fn the_embedded_operating_mode_exports_imports_and_ignores_the_rt_arts_flag() {
    let img = offset("ft3185_rt.image");
    let at = img + offset("ft3185_image.operating_mode");
    for (b, want) in [
        (0u8, json!("VFO")),
        (1, json!("MEMORY")),
        (2, json!("PMG")),
        (3, json!("ARTS")),
        (7, json!(7)),
    ] {
        let mut bytes = rt();
        bytes[at] = b;
        let doc = lossless(&bytes);
        let vi = &doc["vendor"]["rtsystems"]["image"];
        assert_eq!(vi["operating_mode"], want, "{b}");
        assert!(vi.get("arts_mode").is_none() && vi.get("backup_59_other").is_none());
        assert_eq!(import(&doc, None).unwrap(), bytes);
        // the ARTS flag of the document is the RT byte only
        for flag in ["ON", "OFF"] {
            let mut d = doc.clone();
            d["settings"]["other"]["arts_enable"] = json!(flag);
            let out = import(&d, None).unwrap();
            assert_eq!(out[at], b, "{b} {flag}");
            assert_eq!(lossless(&out)["settings"]["other"]["arts_enable"], flag);
        }
        // a missing mode builds VFO without a template and keeps the template's byte
        let mut gone = doc.clone();
        gone["vendor"]["rtsystems"]["image"]
            .as_object_mut()
            .unwrap()
            .remove("operating_mode");
        assert_eq!(import(&gone, None).unwrap()[at], 0);
        assert_eq!(import(&gone, Some(&bytes)).unwrap()[at], b);
    }
}

#[test]
fn the_old_embedded_byte_59_keys_are_refused() {
    let bytes = rt();
    for key in ["arts_mode", "backup_59_other"] {
        let mut d = lossless(&bytes);
        d["vendor"]["rtsystems"]["image"][key] = json!(0);
        for template in [None, Some(&bytes[..])] {
            let e = import(&d, template).unwrap_err().to_string();
            assert!(
                e.contains("operating_mode") && e.contains(key),
                "{key}: {e}"
            );
        }
    }
}
