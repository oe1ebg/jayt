//! Unit tests: data-free. Every file here is synthetic and built in the test from the spec of the pack.

use rigpack_codec::{ExportMode, ExportOptions, ImportOptions, Kit, Pack, PackOptions};
use serde_json::{json, Value};

use crate::{ft3185_spec, FT3185, PACK_ID};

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

fn rules_of(bytes: &[u8]) -> Vec<String> {
    KIT.check(bytes)
        .unwrap()
        .findings
        .into_iter()
        .map(|f| f.rule)
        .collect()
}

#[test]
fn the_pack_validates_in_a_kit_and_names_its_formats() {
    KIT.validate().unwrap();
    assert_eq!(FT3185.id(), PACK_ID);
    assert_eq!(FT3185.display_name(), "FT-3185");
    let keys: Vec<&str> = FT3185.formats().iter().map(|f| f.key()).collect();
    assert_eq!(keys, FORMATS);
    assert!(FT3185.field_types().is_empty());
    assert_eq!(FT3185.check_rules().len(), 3);
    assert_eq!(FT3185.descriptor()["id"], "ft3185");
}

const SELECTED: [(&str, &str); 6] = [
    ("fields.json", "fields.schema.json"),
    ("enums.json", "enums.schema.json"),
    ("undecoded.json", "undecoded.schema.json"),
    ("check.json", "check.schema.json"),
    ("normalisation.json", "normalisation.schema.json"),
    ("version.json", "version.schema.json"),
];

#[test]
fn the_generated_dictionaries_follow_the_kit_schemas() {
    for (name, schema) in SELECTED {
        let v = ft3185_spec().dictionary(name).unwrap();
        rigpack_spec::schema::validate(schema, v, name).unwrap_or_else(|e| panic!("{name}: {e}"));
        rigpack_spec::schema::check_schema_version(
            v["schema_version"].as_str().unwrap(),
            schema,
            name,
        )
        .unwrap();
    }
    assert!(crate::menu::dictionary().unwrap()["items"].is_array());
}

fn source(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("spec")
        .join("dictionary")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The object with the shape changes of the selection taken back out of the source.
fn reshaped(mut v: Value) -> Value {
    if let Some(m) = v.as_object_mut() {
        m.remove("ksy");
        m.remove("radios");
        m.remove("$schema");
        m.remove("schema_version");
    }
    v
}

/// The regions whose shape the selection changes, with the keys that differ from the source.
const RESHAPED: [(&str, &[&str]); 3] = [
    ("ft3185_rt.rs_set_mode", &["size", "copy_of"]),
    ("ft3185_rt.rs_pmg_image", &["copy_of"]),
    ("ft3185_rt.image", &["kind"]),
];
/// The regions the selection adds: the rest of the set-mode block.
const ADDED: [&str; 4] = [
    "ft3185_rt.rs_set_mode_reserved_a",
    "ft3185_rt.rs_set_mode_tail",
    "ft3185_rt.rs_set_mode_reserved_b",
    "ft3185_rt.rs_set_mode_reserved_c",
];

/// Every object of `table` in the selection equals its source object, apart from the shape changes.
fn same_as_source(file: &str, table: &str, id: &str) {
    let src = source(file);
    let sel = ft3185_spec().dictionary(file).unwrap();
    let find = |t: &Value, key: &Value| {
        t[table]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| id.split('+').all(|k| o.get(k) == key.get(k)))
            .cloned()
    };
    assert!(!sel[table].as_array().unwrap().is_empty(), "{file} {table}");
    for o in sel[table].as_array().unwrap() {
        let key = o["key"].as_str().unwrap_or_default();
        if table == "regions" && ADDED.contains(&key) {
            assert!(find(&src, o).is_none(), "{key} is in the source");
            continue;
        }
        let from = find(&src, o).unwrap_or_else(|| panic!("{file} {table}: {o} has no source"));
        let mut want = reshaped(from);
        if table == "formats" {
            // the one move of the selection: `wire` is `params.wire`
            if let Some(wire) = want.as_object_mut().and_then(|m| m.remove("wire")) {
                assert_eq!(key, "ft3185_wire");
                want["params"] = json!({ "wire": wire });
            }
        }
        let mut got = o.clone();
        // the one addition of the selection to a field: `default`, on the channel record only
        if table == "fields" && got["record"] == crate::select::CHANNEL_RECORD {
            got.as_object_mut().unwrap().remove("default");
        }
        if table == "regions" {
            if let Some((_, keys)) = RESHAPED.iter().find(|(k, _)| *k == key) {
                for k in *keys {
                    assert_ne!(got.get(*k), want.get(*k), "{key}: `{k}` does not differ");
                    for side in [&mut want, &mut got] {
                        side.as_object_mut().unwrap().remove(*k);
                    }
                }
            }
        }
        // `formats` lists are cut to the formats of the pack: compare them separately
        for side in [&mut want, &mut got] {
            if let Some(m) = side.as_object_mut() {
                m.remove("formats");
            }
        }
        assert_eq!(got, want, "{file} {table}");
        let wanted = reshaped(find(&src, o).unwrap());
        if let Some(f) = o.get("formats").and_then(Value::as_array) {
            let all = wanted["formats"].as_array().unwrap();
            assert!(
                f.iter().all(|x| all.contains(x))
                    && f.iter().all(|x| FORMATS.contains(&x.as_str().unwrap()))
            );
        }
    }
}

#[test]
fn every_selected_object_equals_its_source_apart_from_the_shape_changes() {
    same_as_source("fields.json", "formats", "key");
    same_as_source("fields.json", "regions", "key");
    same_as_source("fields.json", "records", "key");
    same_as_source("fields.json", "fields", "key+record");
    same_as_source("enums.json", "enums", "key");
    same_as_source("undecoded.json", "ranges", "key");
    same_as_source("check.json", "rules", "key");
    same_as_source("check.json", "codes", "key");
    same_as_source("normalisation.json", "rules", "key");
    // the menu dictionary is embedded as it is
    assert_eq!(
        crate::menu::dictionary().unwrap(),
        &source("menu_ft3185.json")
    );
    for (file, _) in SELECTED {
        let (sel, src) = (ft3185_spec().dictionary(file).unwrap(), source(file));
        assert_eq!(sel["spec_version"], src["spec_version"], "{file}");
    }
}

#[test]
fn the_selection_holds_only_the_formats_and_what_they_reach() {
    let s = ft3185_spec();
    let formats: Vec<&str> = s.formats.iter().map(|f| f.key.as_str()).collect();
    assert_eq!(formats, FORMATS);
    assert!(s
        .regions
        .iter()
        .all(|r| FORMATS.contains(&r.format.as_str())));
    assert!(s.fields.iter().all(|f| s.record(&f.record).is_some()));
    assert!(s.records.iter().all(|r| r.key.starts_with("ft3185")));
    assert!(s
        .undecoded
        .iter()
        .all(|u| FORMATS.contains(&u.format.as_str())));
    assert!(s
        .check_rules
        .iter()
        .all(|r| !r.formats.is_empty() && r.formats.iter().all(|f| FORMATS.contains(&f.as_str()))));
    for rule in [
        "ft3185_rt_layout",
        "ft3185_rt_header_checksum",
        "ft3185_rt_header_constants",
        "ft3185_rt_program_versions",
        "ft3185_rt_struct_version",
        "ft3185_rt_image_marker",
    ] {
        assert!(s.check_rule(rule).is_some(), "{rule}");
    }
    for rule in ["ft3185_rt_layout_detection", "ft3185_rt_header"] {
        assert!(s.normalisation_rule(rule).is_some(), "{rule}");
    }
    assert!(s.records.iter().any(|r| r.key.starts_with("ft3185_rt.")));
    assert!(s.undecoded.iter().any(|u| u.format == "ft3185_rt"));
    assert_eq!(
        s.format("ft3185_rt").unwrap().embeds.as_deref(),
        Some("ft3185_image")
    );
    let wire_rules = s
        .check_rules
        .iter()
        .filter(|r| r.key.starts_with("ft3185_wire_"));
    assert_eq!(wire_rules.count(), 9);
    assert!(s.records.iter().any(|r| r.key == "ft3185_wire.data_frame"));
    let wire = &s.format("ft3185_wire").unwrap().params["wire"];
    for frame in wire["frames"].as_array().unwrap() {
        assert!(s.record(frame["record"].as_str().unwrap()).is_some());
    }
    assert!(s.check_codes.iter().all(|c| c.key != "missing-country"));
    let n = s.normalisation["rules"].as_array().unwrap();
    assert!(n.iter().all(|r| {
        let k = r["key"].as_str().unwrap();
        k.starts_with("ft3185_")
            || [
                "import_merge",
                "tx_derivation",
                "template_free",
                "cross_ftx1_to_ft3185",
            ]
            .contains(&k)
    }));
    // the rules the code of the pack reads are all there
    let keys: Vec<&str> = n.iter().map(|r| r["key"].as_str().unwrap()).collect();
    assert!(["import_merge", "template_free", "cross_ftx1_to_ft3185"]
        .iter()
        .all(|k| keys.contains(k)));
    assert!(s.normalisation.get("countries").is_none());
    assert_eq!(s.info.radios, ["FT-3185"]);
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
    // a build without a template needs a region: a default is never chosen silently
    let no_region = json!({"radio": "FT-3185"});
    let e = KIT
        .import(
            &no_region,
            &ImportOptions {
                to: Some("ft3185_image".into()),
                ..ImportOptions::default()
            },
        )
        .unwrap_err();
    assert!(matches!(e, rigpack_codec::Error::Document(_)), "{e}");
    assert!(e.to_string().contains("region"), "{e}");
    let (bytes, notes) = KIT
        .import_with_notes(
            &no_region,
            &ImportOptions {
                to: Some("ft3185_image".into()),
                options: PackOptions::from([("region".to_owned(), "europe".to_owned())]),
                ..ImportOptions::default()
            },
        )
        .unwrap();
    assert!(!bytes.is_empty() && !notes.is_empty());
    // a format of the radio that the pack does not have is refused, and not identified loosely
    assert!(KIT
        .import(
            &doc,
            &ImportOptions {
                to: Some("ft3185_demo".into()),
                ..ImportOptions::default()
            }
        )
        .is_err());
    assert!(!crate::detect::loose("ft3185_demo", &image()));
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
fn the_loose_identification_follows_the_spec() {
    assert!(crate::detect::loose("ft3185_image", &image()[..9]));
    assert!(!crate::detect::loose("ft3185_image", b"AH0"));
    assert!(!crate::detect::loose("ft3185_rt", &image()));
    assert!(!crate::detect::loose("ftx1_image", &image()));
    assert_eq!(crate::detect::model_code(ft3185_spec()).unwrap(), "AH087N");
    assert!(crate::detect::image(&[0u8; 5]).unwrap().is_none());
}

#[test]
fn a_document_is_checked_for_nothing_and_a_pack_without_a_file_has_no_findings() {
    let doc = serde_json::to_vec(&json!({"radio": "FT-3185", "channels": []})).unwrap();
    let r = KIT.check(&doc).unwrap();
    assert!(r.findings.is_empty() && !r.notes.is_empty());
}

#[test]
fn the_rule_names_its_format_and_reports_what_it_cannot_read() {
    use rigpack_codec::check::accounting::{spec_regions, Mount};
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
    let regions = spec_regions(ctx.spec, &mount);
    out.account(&view, &mount, &regions);
    assert_eq!(out.findings.len(), 1);
    out.account(&View::file(&img), &mount, &regions);
    assert!(out.findings.len() > 1);
}

/// A mutation of the lossless document of a blank image that an import must refuse.
fn refused(what: &str, edit: impl Fn(&mut Value)) {
    let bytes = image();
    let mut doc = KIT
        .parse(&bytes)
        .unwrap()
        .export(ExportOptions::default())
        .unwrap();
    edit(&mut doc);
    let r = KIT.import(
        &doc,
        &ImportOptions {
            template: Some(bytes),
            ..ImportOptions::default()
        },
    );
    assert!(r.is_err(), "{what}: the import must refuse, it built");
}

#[test]
fn an_import_refuses_each_malformed_part_of_a_document() {
    refused("entry not an object", |d| d["channels"] = json!([5]));
    refused("unknown key", |d| {
        d["channels"] = json!([{"slot": 0, "no_such_key": 1}])
    });
    refused("split without tx", |d| {
        d["channels"] = json!([{"slot": 0, "split": true}])
    });
    refused("name too long", |d| {
        d["channels"] = json!([{"slot": 0, "name": "TOOLONGNAME"}])
    });
    refused("name not printable", |d| {
        d["channels"] = json!([{"slot": 0, "name": "\u{e9}"}])
    });
    refused("name hex", |d| {
        d["channels"] = json!([{"slot": 0, "name": {"hex": "zz"}}])
    });
    refused("name type", |d| {
        d["channels"] = json!([{"slot": 0, "name": 5}])
    });
    refused("no slot", |d| d["channels"] = json!([{}]));
    refused("unknown label", |d| {
        d["channels"] = json!([{"number": "no such label"}])
    });
    refused("slot outside", |d| d["channels"] = json!([{"slot": 99999}]));
    refused("channels not a list", |d| d["channels"] = json!(5));
    refused("home not a list", |d| d["home"] = json!(5));
    refused("pms not a list", |d| d["pms"] = json!(5));
    refused("function list key", |d| {
        d["settings"]["function_list"] = json!({"F10": "-"})
    });
    refused("function list item", |d| {
        d["settings"]["function_list"] = json!({"F1": "no_such_item"})
    });
    refused("function list value", |d| {
        d["settings"]["function_list"] = json!({"F1": 5})
    });
    refused("byte 59", |d| d["other"]["operating_mode"] = json!(0x1ff));
    refused("extra info size", |d| d["other"]["extra_info"] = json!([]));
    refused("extra info not a list", |d| {
        d["other"]["extra_info"] = json!(5)
    });
    refused("wx size", |d| d["special"]["wx"] = json!([]));
    refused("wx name", |d| {
        d["special"]["wx"] = Value::Array(vec![json!({"number": "WX-1"}); 10])
    });
    refused("home entry", |d| {
        d["home"] = json!([{"index": 0, "bogus": 1}])
    });
    refused("vfo entry", |d| {
        d["vfo"] = json!([{"index": 0, "freq_hz": "x"}])
    });
    refused("pmg channels", |d| d["pmg"]["channels"] = json!([5]));
    refused("pmg list", |d| d["pmg"]["channels"] = json!(5));
    refused("pms entry", |d| d["pms"] = json!([{"slot": 0, "bogus": 1}]));
    refused("settings text", |d| {
        d["settings"]["dt_mem"] = json!([5; 3].to_vec())
    });
    refused("unused slot runs", |d| {
        d["vendor"]["image"]["unused_slot_records"] = json!([{"first_slot": 0}])
    });
    refused("unused slot outside", |d| {
        d["vendor"]["image"]["unused_slot_records"] =
            json!([{"first_slot": 99999, "count": 1, "record_hex": "00".repeat(25)}])
    });
    refused("unused slot run overflows", |d| {
        d["vendor"]["image"]["unused_slot_records"] =
            json!([{"first_slot": 1, "count": u64::MAX, "record_hex": "00".repeat(25)}])
    });
    refused("unused slot run starts at the end of u64", |d| {
        d["vendor"]["image"]["unused_slot_records"] =
            json!([{"first_slot": u64::MAX, "count": 2, "record_hex": "00".repeat(25)}])
    });
}

/// The offsets of the findings with `code`.
fn offsets_of(bytes: &[u8], code: &str) -> Vec<usize> {
    KIT.check(bytes)
        .unwrap()
        .findings
        .into_iter()
        .filter(|f| f.code == code)
        .filter_map(|f| f.offset)
        .collect()
}

/// K1 (openspec/notes.md), closed by `unset_value`: a stored 0 in a field whose range starts above 0 is "not set" and
/// gives no `value` finding; a value above the range still does.
#[test]
fn the_check_takes_a_stored_zero_below_a_range_as_not_set() {
    let spec = ft3185_spec();
    let region = spec
        .regions
        .iter()
        .find(|r| r.key == "ft3185_image.set_mode")
        .unwrap();
    let at = region.offset + spec.field("ft3185.set_mode.pag_cdr").unwrap().offset;
    let mut bytes = image();
    bytes[at..at + 2].copy_from_slice(&[0x00, 0x33]);
    let found = offsets_of(&bytes, "value");
    assert!(
        !found.contains(&at) && found.contains(&(at + 1)),
        "{found:?}"
    );
}

/// Kit finding K2 (openspec/notes.md): rigpack #414 fixed it at the pin, so the bits that a derived field covers give no
/// `known-undecoded` finding.
#[test]
fn the_check_does_not_report_the_bits_of_a_derived_field_as_undecoded() {
    let mut bytes = image();
    bytes[59] = 0x04;
    let found = offsets_of(&bytes, "known-undecoded");
    assert!(!found.contains(&59), "{found:?}");
}

// ---- byte 59 of the image is one whole operating mode (R9)

/// The image offset of byte 59.
fn mode_at() -> usize {
    ft3185_spec()
        .region("ft3185_image.operating_mode")
        .unwrap()
        .offset
}

fn lossless_doc(bytes: &[u8]) -> Value {
    KIT.parse(bytes)
        .unwrap()
        .export(ExportOptions::default())
        .unwrap()
}

fn import_to(doc: &Value, to: &str, template: Option<&[u8]>) -> Result<Vec<u8>, String> {
    KIT.import(
        doc,
        &ImportOptions {
            to: Some(to.into()),
            template: template.map(<[u8]>::to_vec),
            ..ImportOptions::default()
        },
    )
    .map_err(|e| e.to_string())
}

#[test]
fn byte_59_exports_as_the_operating_mode_and_stays_lossless() {
    for (b, want) in [
        (0u8, json!("VFO")),
        (1, json!("MEMORY")),
        (2, json!("PMG")),
        (3, json!("ARTS")),
        (7, json!(7)),
        (255, json!(255)),
    ] {
        let mut bytes = image();
        bytes[mode_at()] = b;
        let doc = lossless_doc(&bytes);
        assert_eq!(doc["other"]["operating_mode"], want, "{b}");
        // value 2 is PMG: no ARTS key, no bit view
        assert!(doc["other"].get("backup_data").is_none());
        assert!(doc["settings"]["other"].get("arts_enable").is_none());
        assert_eq!(KIT.build(&KIT.parse(&bytes).unwrap()).unwrap(), bytes);
        assert_eq!(import_to(&doc, "ft3185_image", None).unwrap(), bytes);
        assert_eq!(
            import_to(&doc, "ft3185_image", Some(&bytes)).unwrap(),
            bytes
        );
    }
}

#[test]
fn the_operating_mode_is_a_name_or_a_byte_and_nothing_else() {
    let doc = lossless_doc(&image());
    for (v, want) in [
        (json!("VFO"), Some(0u8)),
        (json!("MEMORY"), Some(1)),
        (json!("PMG"), Some(2)),
        (json!("ARTS"), Some(3)),
        (json!(0), Some(0)),
        (json!(3), Some(3)),
        (json!(7), Some(7)),
        (json!(255), Some(255)),
        (json!("vfo"), None),
        (json!("Pmg"), None),
        (json!(true), None),
        (json!(-1), None),
        (json!(256), None),
        (json!(1.5), None),
    ] {
        let mut d = doc.clone();
        d["other"]["operating_mode"] = v.clone();
        match (import_to(&d, "ft3185_image", None), want) {
            (Ok(out), Some(b)) => assert_eq!(out[mode_at()], b, "{v}"),
            (Err(e), None) => assert!(e.contains("operating_mode"), "{v}: {e}"),
            (r, _) => panic!("{v}: {r:?}"),
        }
    }
}

#[test]
fn a_missing_mode_builds_vfo_without_a_template_and_keeps_the_templates_byte() {
    let mut tpl = image();
    tpl[mode_at()] = 3;
    let mut doc = lossless_doc(&tpl);
    doc["other"]
        .as_object_mut()
        .unwrap()
        .remove("operating_mode");
    assert_eq!(import_to(&doc, "ft3185_image", None).unwrap()[mode_at()], 0);
    assert_eq!(
        import_to(&doc, "ft3185_image", Some(&tpl)).unwrap()[mode_at()],
        3
    );
}

#[test]
fn the_old_byte_59_keys_are_refused_on_an_image_and_a_stream() {
    let tpl = image();
    for to in ["ft3185_image", "ft3185_wire"] {
        for (parent, key, v) in [
            ("other", "backup_data", json!({"byte_59_other": 0})),
            ("other", "backup_data", json!({})),
            ("settings.other", "arts_enable", json!("ON")),
            ("settings.other", "arts_enable", json!("OFF")),
        ] {
            let mut d = lossless_doc(&tpl);
            let mut node = &mut d;
            for p in parent.split('.') {
                node = node
                    .as_object_mut()
                    .unwrap()
                    .entry(p)
                    .or_insert_with(|| json!({}));
            }
            node.as_object_mut().unwrap().insert(key.into(), v);
            // the stream takes no template in the pack
            let templates: Vec<Option<&[u8]>> = if to == "ft3185_image" {
                vec![None, Some(&tpl)]
            } else {
                vec![None]
            };
            for t in templates {
                let e = import_to(&d, to, t).unwrap_err();
                assert!(
                    e.contains("operating_mode") && e.contains(key),
                    "{to} {key}: {e}"
                );
            }
        }
    }
}

mod rt;

/// REQ-11 (owner decision of 2026-12-30): an import without a template of a document with no HOME entry is refused and
/// names the HOME frequency when no region is given; with a region it takes the HOME default of the region and says so.
/// The pack already behaves so, which this test pins.
#[test]
fn a_document_without_home_needs_a_region_and_takes_its_home_default() {
    let no_home = json!({"radio": "FT-3185"});
    let to = |region: Option<&str>| ImportOptions {
        to: Some("ft3185_image".into()),
        options: region
            .map(|r| PackOptions::from([("region".to_owned(), r.to_owned())]))
            .unwrap_or_default(),
        ..ImportOptions::default()
    };
    let e = KIT.import(&no_home, &to(None)).unwrap_err();
    assert!(e.to_string().contains("the HOME frequency"), "{e}");
    let (bytes, notes) = KIT
        .import_with_notes(&no_home, &to(Some("europe")))
        .unwrap();
    let doc = KIT
        .parse(&bytes)
        .unwrap()
        .export(ExportOptions::default())
        .unwrap();
    assert_eq!(doc["home"].as_array().map(Vec::len), Some(1), "{doc}");
    assert!(
        notes
            .iter()
            .any(|n| n.text.to_lowercase().contains("europe")),
        "{notes:?}"
    );
}

/// The selection keeps the tables of its radio, value for value, and none of the other radio's; the files still have
/// the spec version of the shared dictionaries.
#[test]
fn the_selection_keeps_the_tables_of_the_radio_unchanged() {
    let src = source("fields.json");
    let want: Vec<&Value> = src["tables"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["key"].as_str().unwrap().starts_with("ft3185."))
        .collect();
    assert_eq!(want.len(), 6);
    let sel = ft3185_spec().dictionary("fields.json").unwrap();
    let got: Vec<&Value> = sel["tables"].as_array().unwrap().iter().collect();
    assert_eq!(got, want);
    assert!(got
        .iter()
        .all(|t| !t["key"].as_str().unwrap().starts_with("ftx1.")));
    // the channels and the scan pairs are id tables with an `id_key` and a sort by slot, the others position tables
    let ids = [("ft3185.channels", 0, 199), ("ft3185.pms", 200, 219)];
    for t in &got {
        let key = t["key"].as_str().unwrap();
        match ids.iter().find(|i| i.0 == key) {
            Some((_, min, max)) => {
                assert_eq!(t["identity"], "id", "{key}");
                assert_eq!(
                    t["id_key"],
                    serde_json::json!({"key": "slot", "min": min, "max": max}),
                    "{key}"
                );
                assert_eq!(
                    t["sort"],
                    serde_json::json!({"key": "slot", "direction": "asc"}),
                    "{key}"
                );
            }
            None => assert_eq!(t["identity"], "position", "{key}"),
        }
        assert!(
            ft3185_spec()
                .record(t["record"].as_str().unwrap())
                .is_some(),
            "{t}"
        );
    }
    // each fixed-size list has its table, with its size as `min_live`
    for (key, size) in [
        ("ft3185.special.wx", 10),
        ("ft3185.home", 1),
        ("ft3185.vfo", 1),
        ("ft3185.pmg.channels", 5),
    ] {
        let t = got
            .iter()
            .find(|t| t["key"] == key)
            .unwrap_or_else(|| panic!("no table {key}"));
        assert_eq!(t["min_live"], size, "{key}");
    }
    assert_eq!(src["spec_version"], "0.12.0");
    for file in ["enums.json", "check.json", "version.json"] {
        assert_eq!(source(file)["spec_version"], "0.12.0", "{file}");
    }
}

/// The entry defaults the selection reads: the table of the cross rule, found by the keys the selection names.
fn entry_defaults() -> Value {
    let norm = source("normalisation.json");
    let rule = norm["rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["key"] == "cross_ftx1_to_ft3185")
        .unwrap();
    rule["params"]["ft3185_defaults"].clone()
}

#[test]
fn each_channel_field_has_the_default_of_the_entry_table_and_no_other_field_has_one() {
    let table = entry_defaults();
    assert!(table.is_object());
    let selected = ft3185_spec().dictionary("fields.json").unwrap()["fields"].clone();
    let source_fields = source("fields.json")["fields"].clone();
    assert!(source_fields
        .as_array()
        .unwrap()
        .iter()
        .all(|f| f.get("default").is_none()));
    let mut with_default = 0;
    for f in selected.as_array().unwrap() {
        let key = f["key"].as_str().unwrap();
        let wants = f["record"] == crate::select::CHANNEL_RECORD
            && f["doc_key"].is_string()
            && f.get("derived") != Some(&json!(true));
        assert_eq!(f.get("default").is_some(), wants, "{key}");
        if !wants {
            continue;
        }
        with_default += 1;
        let at = f["doc_key"]
            .as_str()
            .unwrap()
            .split('.')
            .try_fold(&table, |v, k| v.get(k));
        let want = match at {
            Some(v) => v.clone(),
            None => {
                // only a field that the radio stores no value in may lack a table value: it gets the zero of its type
                assert!(
                    matches!(f["kind"].as_str(), Some("zero" | "unknown")),
                    "{key}"
                );
                if f["type"] == "flag" {
                    json!(false)
                } else {
                    json!(0)
                }
            }
        };
        assert_eq!(f["default"], want, "{key}");
    }
    assert_eq!(with_default, 21);
}
