//! Unit tests: data-free. Every file here is synthetic and built in the test from the spec of the pack.

use rigpack_codec::{ExportMode, ExportOptions, ImportOptions, Kit, Pack};
use serde_json::{json, Value};

use crate::{ft3185_spec, spec, FT3185, PACK_ID};

static KIT: Kit = Kit::new(&[&FT3185]);

const FORMATS: [&str; 3] = ["ft3185_image", "ft3185_rt", "ft3185_wire"];

fn image_size() -> usize {
    ft3185_spec().format("ft3185_image").unwrap().layouts[0].size
}

/// A zero image that carries the model code.
fn image() -> Vec<u8> {
    let mut b = vec![0u8; image_size()];
    b[..6].copy_from_slice(b"AH087N");
    b
}

fn frame(addr: usize, data: &[u8]) -> Vec<u8> {
    let mut f = vec![0x54, (data.len() + 3) as u8, (addr >> 8) as u8, addr as u8];
    f.extend(data);
    f.push(f.iter().fold(0u8, |a, &b| a.wrapping_add(b)));
    f
}

/// A clone stream that carries `image`: the 16 bytes at 0, then 32-byte frames from 0x30.
fn stream(image: &[u8]) -> Vec<u8> {
    let mut s = vec![0x53, 0x03, 0x00, 0x56];
    s.extend(frame(0, &image[..16]));
    let mut at = 48;
    while at < image.len() {
        let n = 32.min(image.len() - at);
        s.extend(frame(at, &image[at..at + n]));
        at += n;
    }
    s.extend([0x45, 0x01, 0x46]);
    s
}

fn rules_of(bytes: &[u8]) -> Vec<String> {
    KIT.check(bytes)
        .unwrap()
        .findings
        .into_iter()
        .map(|f| f.rule)
        .collect()
}

#[test]
fn the_pack_validates_in_a_kit_and_names_its_three_formats() {
    KIT.validate().unwrap();
    assert_eq!(FT3185.id(), PACK_ID);
    assert_eq!(FT3185.display_name(), "FT-3185");
    let keys: Vec<&str> = FT3185.formats().iter().map(|f| f.key()).collect();
    assert_eq!(keys, FORMATS);
    assert!(FT3185.field_types().is_empty());
    assert!(FT3185.check_rules().len() >= 3);
    assert_eq!(FT3185.descriptor()["id"], "ft3185");
    assert!(crate::spec_files().iter().any(|(n, _)| *n == "fields.json"));
}

#[test]
fn the_generated_dictionaries_follow_the_kit_schemas() {
    let schemas = [
        ("fields.json", "fields.schema.json"),
        ("enums.json", "enums.schema.json"),
        ("undecoded.json", "undecoded.schema.json"),
        ("check.json", "check.schema.json"),
        ("normalisation.json", "normalisation.schema.json"),
        ("version.json", "version.schema.json"),
    ];
    for (name, schema) in schemas {
        let text = spec::files().iter().find(|(n, _)| *n == name).unwrap().1;
        let v: Value = serde_json::from_str(text).unwrap();
        rigpack_spec::schema::validate(schema, &v, name).unwrap_or_else(|e| panic!("{name}: {e}"));
        rigpack_spec::schema::check_schema_version(
            v["schema_version"].as_str().unwrap(),
            schema,
            name,
        )
        .unwrap();
    }
    assert!(crate::menu::dictionary().unwrap()["items"].is_array());
}

#[test]
fn the_subset_holds_only_the_three_formats_and_what_they_reach() {
    let s = ft3185_spec();
    let formats: Vec<&str> = s.formats.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(formats, FORMATS);
    assert!(s
        .regions
        .iter()
        .all(|r| FORMATS.contains(&r.format.as_str())));
    let records: Vec<&str> = s
        .regions
        .iter()
        .filter_map(|r| r.record.as_deref())
        .collect();
    assert!(s.fields.iter().all(|f| s.record(&f.record).is_some()));
    assert!(records.iter().all(|r| r.starts_with("ft3185")));
    assert!(s.records.iter().all(|r| r.key.starts_with("ft3185")));
    assert!(s
        .undecoded
        .iter()
        .all(|u| FORMATS.contains(&u.format.as_str())));
    assert!(s
        .check_rules
        .iter()
        .all(|r| !r.formats.is_empty() && r.formats.iter().all(|f| FORMATS.contains(&f.as_str()))));
    assert!(s.check_codes.iter().all(|c| c.key != "missing-country"));
    assert!(s
        .enums
        .iter()
        .all(|e| e.models.iter().all(|m| m == "FT-3185")));
    assert!(s.enums.iter().all(|e| !e.models.is_empty()
        || s.fields
            .iter()
            .any(|f| f.enum_key.as_deref() == Some(&e.key))));
    let n = s.normalisation["rules"].as_array().unwrap();
    assert!(n.iter().all(|r| {
        let k = r["key"].as_str().unwrap();
        k.starts_with("ft3185_") || k == "import_merge" || k == "tx_derivation"
    }));
    assert!(s.normalisation.get("countries").is_none());
    assert_eq!(s.info.radios, ["FT-3185"]);
    assert_eq!(s.info.models.len(), 1);
    assert_eq!(s.info.models[0].code, "AH087N");
    let tx = s.normalisation_rule("tx_derivation").unwrap();
    assert!(tx["params"].get("ft3185").is_some() && tx["params"].get("applies_to").is_none());
    let w = s.format("ft3185_wire").unwrap();
    assert!(w.params["frames"].is_array());
}

#[test]
fn the_digest_of_an_entry_is_python_json_without_the_derived_keys() {
    // the escapes of Python's json.dumps: lower-case \u for non-ASCII, surrogate pairs above the plane
    let bs = "\\";
    let v = json!({"b": [1, null, true], "a": "\u{e9}\n\"", "z": {"k": 1.5}});
    assert_eq!(
        crate::format::pydigest::py_dumps(&v),
        format!(
            "{{\"a\": \"{bs}u00e9{bs}n{bs}\"\", \"b\": [1, null, true], \"z\": {{\"k\": 1.5}}}}"
        )
    );
    assert_eq!(
        crate::format::pydigest::py_dumps(&json!("\u{1F600}\t")),
        format!("\"{bs}ud83d{bs}ude00{bs}t\"")
    );
    assert_eq!(
        crate::format::pydigest::py_dumps(&json!("a\\b\r\u{8}\u{c}")),
        "\"a\\\\b\\r\\b\\f\""
    );
    let mut m = serde_json::Map::new();
    m.insert("freq_hz".into(), 1.into());
    let plain = crate::format::walker::radio_digest(&m);
    m.insert("tx_hz".into(), 2.into());
    m.insert("tx_derived_by".into(), "simplex".into());
    assert_eq!(crate::format::walker::radio_digest(&m), plain);
    assert_eq!(plain.len(), 16);
}

#[test]
fn an_image_parses_exports_and_builds_back_byte_for_byte() {
    let bytes = image();
    let parsed = KIT.parse(&bytes).unwrap();
    assert_eq!(parsed.detected().format, "ft3185_image");
    assert_eq!(parsed.detected().pack, "ft3185");
    let lossless = parsed.export(ExportOptions::default()).unwrap();
    assert_eq!(lossless["model_code"], "AH087N");
    let plain = parsed
        .export(ExportOptions {
            mode: ExportMode::Plain,
        })
        .unwrap();
    assert_eq!(plain["radio"], "FT-3185");
    assert_eq!(parsed.info().unwrap()["file_size"], bytes.len());
    assert_eq!(KIT.build(&parsed).unwrap(), bytes);
    assert_eq!(
        KIT.import(&lossless, &ImportOptions::default()).unwrap(),
        bytes
    );
    // a template that is a document supplies the vendor-only parts; a file supplies the bytes
    let with_doc = ImportOptions {
        template: Some(serde_json::to_vec(&lossless).unwrap()),
        ..ImportOptions::default()
    };
    assert_eq!(KIT.import(&lossless, &with_doc).unwrap(), bytes);
    let with_file = ImportOptions {
        template: Some(bytes.clone()),
        ..ImportOptions::default()
    };
    assert_eq!(KIT.import(&plain, &with_file).unwrap(), bytes);
    assert!(KIT.check(&bytes).is_ok());
}

#[test]
fn an_image_import_refuses_what_it_cannot_build() {
    let parsed = KIT.parse(&image()).unwrap();
    let mut doc = parsed.export(ExportOptions::default()).unwrap();
    doc["radio"] = "FTX-1".into();
    assert!(KIT.import(&doc, &ImportOptions::default()).is_err());
    let not_ours = ImportOptions {
        template: Some(vec![1, 2, 3]),
        ..ImportOptions::default()
    };
    let doc = parsed.export(ExportOptions::default()).unwrap();
    assert!(KIT.import(&doc, &not_ours).is_err());
    let broken = ImportOptions {
        template: Some(b"{ not json".to_vec()),
        ..ImportOptions::default()
    };
    assert!(KIT.import(&doc, &broken).is_err());
    let mut bad = doc.clone();
    bad["channels"] = json!([{"slot": 0, "freq_hz": "x"}]);
    assert!(KIT.import(&bad, &ImportOptions::default()).is_err());
    bad = doc.clone();
    bad["unknown_hex"] = json!([{"name": "x", "offset": 999999, "length": 1, "unknown_hex": "00"}]);
    assert!(KIT.import(&bad, &ImportOptions::default()).is_err());
    assert!(KIT
        .import(
            &json!({"radio": "FT-3185"}),
            &ImportOptions {
                to: Some("ft3185_image".into()),
                ..ImportOptions::default()
            }
        )
        .is_ok());
    assert!(KIT
        .import(
            &doc,
            &ImportOptions {
                to: Some("no_such_format".into()),
                ..ImportOptions::default()
            }
        )
        .is_err());
}

#[test]
fn detection_is_by_content_and_a_wrong_model_code_is_a_finding_not_a_refusal() {
    assert!(KIT.detect(&[0u8; 10]).is_err());
    assert!(crate::detect(&[]).is_err());
    assert!(crate::parse(&[1, 2, 3]).is_err());
    let mut other = image();
    other[..6].copy_from_slice(b"AH097N");
    let d = KIT.detect(&other).unwrap().2;
    assert!(d.notes[0].contains("is not AH087N"));
    assert!(rules_of(&other)
        .iter()
        .any(|r| r == "ft3185_image_model_code"));
    // a bare image of the wrong size is identified loosely by its model code and refused as a structure error
    let short = image()[..100].to_vec();
    assert!(KIT.detect(&short).is_err());
    assert_eq!(rules_of(&short), ["ft3185_image_size"]);
    let long = [image(), vec![0]].concat();
    assert_eq!(rules_of(&long), ["ft3185_image_size"]);
    assert!(KIT.check(&[7u8; 20]).is_err());
}

#[test]
fn a_clone_stream_parses_builds_and_converts_to_the_image() {
    let img = image();
    let s = stream(&img);
    let parsed = KIT.parse(&s).unwrap();
    assert_eq!(parsed.detected().format, "ft3185_wire");
    assert_eq!(KIT.build(&parsed).unwrap(), s);
    let lossless = parsed.export(ExportOptions::default()).unwrap();
    assert_eq!(KIT.import(&lossless, &ImportOptions::default()).unwrap(), s);
    assert!(KIT.check(&s).is_ok());
    // the stream as the template of an image import gives the image
    let to_image = ImportOptions {
        to: Some("ft3185_image".into()),
        template: Some(s.clone()),
        ..ImportOptions::default()
    };
    assert_eq!(KIT.import(&lossless, &to_image).unwrap(), img);
    // and the image as the template of a stream import gives the stream
    let to_wire = ImportOptions {
        to: Some("ft3185_wire".into()),
        template: Some(img.clone()),
        ..ImportOptions::default()
    };
    let doc = KIT
        .parse(&img)
        .unwrap()
        .export(ExportOptions::default())
        .unwrap();
    assert!(KIT.import(&doc, &to_wire).is_ok());
}

#[test]
fn a_damaged_clone_stream_is_refused_with_an_offset_and_a_region() {
    let s = stream(&image());
    let mut cases: Vec<(&str, Vec<u8>, &str)> = Vec::new();
    let mut bad_start = s.clone();
    bad_start[0] = 0x00;
    cases.push(("start", bad_start, "ft3185_wire_start"));
    let mut bad_sum = s.clone();
    bad_sum[4 + 19 - 1] ^= 1;
    cases.push(("checksum", bad_sum, "ft3185_wire_frame_checksum"));
    cases.push(("truncated", s[..s.len() - 20].to_vec(), "ft3185_wire_parse"));
    let mut kind = s.clone();
    kind[4] = 0x99;
    cases.push(("kind", kind, "ft3185_wire_parse"));
    let mut short = s.clone();
    short[5] = 2;
    cases.push(("length", short, "ft3185_wire_parse"));
    let mut no_end = s.clone();
    no_end.truncate(s.len() - 3);
    cases.push(("no end", no_end, "ft3185_wire_end"));
    let mut bad_end = s.clone();
    let n = bad_end.len();
    bad_end[n - 1] = 0;
    cases.push(("end", bad_end, "ft3185_wire_end"));
    let mut trailing = s.clone();
    trailing.push(0);
    cases.push(("trailing", trailing, "ft3185_wire_trailing"));
    let mut dup = s[..4].to_vec();
    dup.extend(frame(0, &[0; 16]));
    dup.extend(frame(8, &[0; 16]));
    dup.extend([0x45, 0x01, 0x46]);
    cases.push(("overlap", dup, "ft3185_wire_overlap"));
    let mut beyond = s[..4].to_vec();
    beyond.extend(frame(0, &[0; 16]));
    beyond.extend(frame(image_size() - 4, &[0; 16]));
    beyond.extend([0x45, 0x01, 0x46]);
    cases.push(("beyond", beyond, "ft3185_wire_frame_range"));
    let mut never = s[..4].to_vec();
    never.extend(frame(8, &[0; 16]));
    never.extend([0x45, 0x01, 0x46]);
    cases.push(("never sent", never, "ft3185_wire_never_sent"));
    for (what, bytes, rule) in cases {
        match KIT.check(&bytes) {
            Ok(r) => assert!(
                r.findings.iter().any(|f| f.rule == rule),
                "{what}: {:?}",
                r.findings
            ),
            Err(_) => assert_eq!(what, "start"),
        }
        if let Err(e) = KIT.parse(&bytes) {
            if let Some(loc) = e.location() {
                assert!(loc.region.starts_with("ft3185_wire"), "{what}: {e}");
            }
        }
    }
}

/// A file of the size of an RT document with the leading header constants of the spec.
fn rt_shell() -> Vec<u8> {
    let s = ft3185_spec();
    let p = &s.normalisation_rule("ft3185_rt_layout_detection").unwrap()["params"];
    let mut b = vec![0u8; p["size"].as_u64().unwrap() as usize];
    let hs = &p["header_size_byte"];
    b[hs["offset"].as_u64().unwrap() as usize] = hs["value"].as_u64().unwrap() as u8;
    let np = &p["name_prefix"];
    let at = np["offset"].as_u64().unwrap() as usize;
    let text = np["text"].as_str().unwrap().as_bytes();
    b[at..at + text.len()].copy_from_slice(text);
    b
}

#[test]
fn an_rt_document_is_detected_by_content_and_its_findings_name_the_rules() {
    let b = rt_shell();
    let (_, f, d) = KIT.detect(&b).unwrap();
    assert_eq!(f.key(), "ft3185_rt");
    assert!(d.notes.iter().any(|n| n.contains("checksum")));
    assert!(d.notes.iter().any(|n| n.contains("marker")));
    let rules = rules_of(&b);
    for want in [
        "ft3185_rt_header_checksum",
        "ft3185_rt_header_constants",
        "ft3185_rt_image_marker",
        "ft3185_rt_program_versions",
        "ft3185_rt_struct_version",
        "ft3185_image_model_code",
    ] {
        assert!(rules.iter().any(|r| r == want), "{want}: {rules:?}");
    }
    // a file of another size with the same header is still an RT document for check, which says so
    let short = b[..b.len() - 5].to_vec();
    assert!(KIT.detect(&short).is_err());
    assert_eq!(rules_of(&short), ["ft3185_rt_layout"]);
    if let Err(e) = KIT.parse(&b) {
        assert!(
            e.location().is_some() || matches!(e, rigpack_codec::Error::Document(_)),
            "{e}"
        );
    }
    let mut newer = b.clone();
    newer[1] = b'X';
    assert!(KIT.detect(&newer).is_err());
    let mut state = rt_shell();
    state[0] = 1;
    assert!(KIT.detect(&state).is_err());
}

#[test]
fn the_loose_identification_and_the_detector_tests_follow_the_spec() {
    let s = ft3185_spec();
    assert!(crate::detect::loose("ft3185_rt", &rt_shell()));
    assert!(!crate::detect::loose("ft3185_rt", &[0u8; 3]));
    assert!(crate::detect::loose("ft3185_image", &image()[..9]));
    assert!(!crate::detect::loose("ft3185_image", b"AH0"));
    assert!(crate::detect::loose("ft3185_wire", &stream(&image())));
    assert!(!crate::detect::loose("ft3185_wire", &[0u8; 30]));
    assert!(!crate::detect::loose("ftx1_image", &[0u8; 30]));
    assert_eq!(crate::detect::model_code(s).unwrap(), "AH087N");
    assert!(crate::detect::wire(&[0x53]).unwrap().is_none());
    assert!(crate::detect::image(&[0u8; 5]).unwrap().is_none());
    assert!(crate::detect::rt(&[0u8; 5]).unwrap().is_none());
}

#[test]
fn a_document_is_checked_for_nothing_and_a_pack_without_a_file_has_no_findings() {
    let doc = serde_json::to_vec(&json!({"radio": "FT-3185", "channels": []})).unwrap();
    let r = KIT.check(&doc).unwrap();
    assert!(r.findings.is_empty() && !r.notes.is_empty());
}

#[test]
fn menu_items_store_what_they_can_and_refuse_the_rest() {
    let items = crate::menu::ft3185_items().unwrap();
    assert!(items.len() > 20, "{}", items.len());
    let long = "x".repeat(80);
    let values = [
        json!(null),
        json!(""),
        json!("ab"),
        json!(long),
        json!("\u{7f}"),
        json!({"hex": "00"}),
        json!({"hex": "zz"}),
        json!(0),
        json!(1),
        json!(-1),
        json!(255),
        json!(65536),
        json!(1_000_000_000),
        json!(3.5),
        json!(true),
        json!([1]),
        json!({"a": 1}),
    ];
    let (mut stored, mut refused) = (0, 0);
    for it in items {
        for v in &values {
            match it.encode(v) {
                Ok(raw) => {
                    stored += 1;
                    let mut img = vec![0u8; image_size()];
                    it.scatter(&mut img, &raw).unwrap();
                }
                Err(_) => refused += 1,
            }
        }
        for fill in [0x00u8, 0xff, 0x41, 0x7f] {
            let raw = vec![fill; it.stored_len()];
            let d = it.decode(&raw);
            let _ = d.value_or_number();
        }
        let mut tiny = vec![0u8; 4];
        assert!(it.scatter(&mut tiny, &[]).is_err());
        let mut img = vec![0u8; image_size()];
        assert!(it.scatter(&mut img, &[]).is_err() || it.cells.is_empty());
        let _ = it.encode_width(&json!(1), 0);
        assert!(it.first_cell().is_ok());
    }
    assert!(
        stored > 20 && refused > 20,
        "{stored} stored, {refused} refused"
    );
}

#[test]
fn a_stream_with_a_frame_off_the_image_or_cut_after_its_kind_byte_is_reported() {
    let s = stream(&image());
    let mut far = s[..4].to_vec();
    far.extend(frame(0xfff0, &[0; 4]));
    far.extend([0x45, 0x01, 0x46]);
    let r = KIT.check(&far).unwrap();
    assert!(r
        .findings
        .iter()
        .any(|f| f.rule == "ft3185_wire_frame_range"));
    // a frame whose length byte is outside its range
    let mut long = s[..4].to_vec();
    long.extend(frame(0, &[0; 37]));
    long.extend([0x45, 0x01, 0x46]);
    let r = KIT.check(&long).unwrap();
    assert!(
        r.findings.iter().any(|f| f.rule == "field_range"),
        "{:?}",
        r.findings
    );
    let mut cut = s[..4].to_vec();
    cut.extend(frame(0, &[0; 16]));
    cut.push(0x54);
    let r = KIT.check(&cut).unwrap();
    assert!(r.findings.iter().any(|f| f.rule == "ft3185_wire_parse"));
    assert!(KIT.parse(&cut).is_err());
    assert!(KIT.parse(&far).is_err());
}

#[test]
fn the_rules_name_their_formats_and_report_what_they_cannot_read() {
    use rigpack_codec::check::accounting::Mount;
    use rigpack_codec::check::view::{OffMap, View};
    use rigpack_codec::{CheckInput, Ctx};
    for (rule, format) in FT3185.check_rules().iter().zip(FORMATS) {
        assert_eq!(rule.formats(), [format]);
        assert_eq!(rule.code(), "structure");
        assert_eq!(rule.input(), CheckInput::File);
        assert!(rule.key().starts_with(format));
    }
    let ctx = Ctx {
        spec: ft3185_spec(),
        codec: FT3185.codec(),
        bytes: &[],
        detected: None,
        document: None,
        format: None,
    };
    let mut out = crate::check::Out::new(&ctx);
    out.note_error(&rigpack_codec::Error::Spec("unreadable".into()));
    assert_eq!(out.findings.len(), 1);
    assert!(out.findings[0].message.contains("unreadable"));
    // a rule that the table lacks is dropped
    out.emit("no_such_rule", None, "r", "m", None);
    assert_eq!(out.findings.len(), 1);
    // findings of bytes that no frame carried have no place in the file and are dropped
    let img = vec![0xffu8; image_size()];
    let view = View {
        data: &img,
        map: OffMap::Segs(Vec::new()),
    };
    let mount = Mount {
        format: "ft3185_image",
        layout: "image",
        base: 0,
    };
    out.account(&view, &mount);
    assert_eq!(out.findings.len(), 1);
    out.account(&View::file(&img), &mount);
    assert!(out.findings.len() > 1);
}

#[test]
fn an_image_import_checks_every_setting_it_stores() {
    let bytes = image();
    let doc = KIT
        .parse(&bytes)
        .unwrap()
        .export(ExportOptions::default())
        .unwrap();
    let options = ImportOptions {
        template: Some(bytes),
        ..ImportOptions::default()
    };
    let values = [
        json!(null),
        json!("zz"),
        json!(99999),
        json!(-3),
        json!([1, 2]),
        json!(true),
    ];
    let (mut ok, mut refused) = (0, 0);
    for it in crate::menu::ft3185_items().unwrap() {
        if it.doc_key.is_empty() {
            continue;
        }
        for v in &values {
            let mut d = doc.clone();
            let m = d.as_object_mut().unwrap();
            crate::format::walker::set_path(m, it.doc_key, v.clone());
            match KIT.import(&d, &options) {
                Ok(_) => ok += 1,
                Err(_) => refused += 1,
            }
        }
    }
    assert!(ok > 0 && refused > 0, "{ok} stored, {refused} refused");
}

#[test]
fn a_stream_import_refuses_a_frame_plan_that_does_not_fit() {
    let s = stream(&image());
    let doc = KIT
        .parse(&s)
        .unwrap()
        .export(ExportOptions::default())
        .unwrap();
    assert!(doc["vendor"]["wire"]["frames"].is_array());
    let opts = ImportOptions {
        template: Some(s),
        ..ImportOptions::default()
    };
    let edit = |f: &dyn Fn(&mut Value)| {
        let mut d = doc.clone();
        f(&mut d["vendor"]["wire"]);
        KIT.import(&d, &opts)
    };
    assert!(edit(&|w| w["start"] = "X".into()).is_err());
    assert!(edit(&|w| w["end"] = "X".into()).is_err());
    assert!(edit(&|w| w["frames"] = json!("none")).is_err());
    assert!(edit(&|w| w["frames"] = json!([{"addr": 0}])).is_err());
    assert!(edit(&|w| w["frames"] = json!([{"addr": 0, "length": 0, "count": 1}])).is_err());
    assert!(edit(&|w| w["frames"] = json!([{"addr": 0, "length": 300, "count": 1}])).is_err());
    assert!(edit(&|w| w["frames"] =
        json!([{"addr": 0, "length": 16, "count": 1}, {"addr": 8, "length": 16, "count": 1}]))
    .is_err());
    assert!(edit(&|w| w["frames"] = json!([{"addr": 6350, "length": 32, "count": 2}])).is_err());
}
