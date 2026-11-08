//! Unit tier for the build side of `ftx1_sd`: data-free, on files made of a header and zeros.

use super::*;
use crate::detect::Detected;
use serde_json::json;

#[test]
fn the_template_keys_are_the_ones_the_spec_lists() {
    assert_eq!(
        MERGED.to_vec(),
        crate::format::spec_template_keys("ftx1_sd")
    );
}

fn codec() -> Codec {
    Codec::load(spec().unwrap()).unwrap()
}

fn detected(layout: &str) -> Detected {
    Detected {
        format: FORMAT.into(),
        layout: layout.into(),
        radio: "FTX-1".into(),
        size: 101_592,
        image_state: None,
        sd_kind: None,
        notes: vec![],
    }
}

/// A checksummed file of kind `name` whose plain body is the header and zeros.
fn zero_file(name: &str) -> Vec<u8> {
    let c = codec();
    let kind = c.kinds.iter().find(|k| k.banner_name == name).unwrap();
    let mut b = vec![0u8; c.body_size];
    b[..4].copy_from_slice(&kind.body_type.to_le_bytes());
    b[4..8].copy_from_slice(&c.version.to_le_bytes());
    let enc = c.encrypt(&b);
    let mut f = c.banner(name, c.version, c.body_checksum(&enc));
    f.extend(enc);
    f
}

fn doc_of(f: &[u8], layout: &str) -> (Parsed, Value) {
    let p = super::super::parse(&detected(layout), f).unwrap();
    let d = p
        .export(crate::ExportOptions {
            mode: crate::ExportMode::Lossless,
            country: None,
        })
        .unwrap();
    (p, d)
}

#[test]
fn a_parse_builds_back_to_the_same_file_and_an_import_agrees() {
    for (name, layout) in [("MemList", "memlist"), ("Menu", "menu")] {
        let f = zero_file(name);
        let (p, doc) = doc_of(&f, layout);
        assert_eq!(build(&p).unwrap(), f, "{name}");
        // the zero length field of the Menu file is kept by a build and repaired by an import, with a note
        let built = import_noted(&doc, None).unwrap();
        if name == "Menu" {
            assert_ne!(built.bytes, f);
            assert!(built.notes[0].contains("length field"), "{:?}", built.notes);
            let (_, again) = doc_of(&built.bytes, layout);
            assert_eq!(again["vendor"]["sd_menu"]["length_field_hex"], "00001063");
        } else {
            assert_eq!(built.bytes, f);
            assert!(built.notes.is_empty());
        }
    }
}

#[test]
fn sd_bytes_come_back_and_are_checked() {
    let raw: Vec<u8> = (0..300u32).map(|i| (i / 7) as u8).collect();
    let v = sd_bytes(&raw);
    assert_eq!(bytes_of_sd(&v, 300, "x").unwrap(), raw);
    assert!(bytes_of_sd(&v, 299, "x").is_err());
    let mut bad = v.clone();
    bad["sha256"] = json!("00");
    assert!(bytes_of_sd(&bad, 300, "x").is_err());
    let zero = json!({"length": 4, "zero": true});
    assert_eq!(bytes_of_sd(&zero, 4, "x").unwrap(), [0; 4]);
    assert!(bytes_of_sd(&json!({"length": 4}), 4, "x").is_err());
    assert!(bytes_of_sd(&json!({"length": 4, "b64z": "!!"}), 4, "x").is_err());
    // a stream whose content is shorter than the length it states
    let short = json!({"length": 400, "b64z": sd_bytes(&raw)["b64z"]});
    assert!(bytes_of_sd(&short, 400, "x").is_err());
}

#[test]
fn the_kind_comes_from_the_document_the_template_or_its_sections() {
    let c = codec();
    let k = |d: Value| kind_of(&c, &d, None).map(|k| k.layout.clone());
    assert_eq!(k(json!({"vendor": {"sd_menu": {}}})).unwrap(), "menu");
    assert_eq!(k(json!({"vendor": {"sd_memlist": {}}})).unwrap(), "memlist");
    assert_eq!(k(json!({"settings": {}})).unwrap(), "menu");
    assert_eq!(k(json!({"channels": []})).unwrap(), "memlist");
    assert!(k(json!({})).is_err());
    let t = Tpl {
        doc: None,
        image: None,
        plain: None,
        layout: Some("menu".into()),
    };
    assert_eq!(kind_of(&c, &json!({}), Some(&t)).unwrap().layout, "menu");
}

#[test]
fn a_template_supplies_what_the_document_lacks() {
    let f = zero_file("MemList");
    let (_, full) = doc_of(&f, "memlist");
    let mut doc = full.clone();
    doc["vendor"]["sd_memlist"]
        .as_object_mut()
        .unwrap()
        .remove("pad");
    doc["vendor"]["sd_memlist"]["container"]["banner_version"] = json!(81);
    let tpl = serde_json::to_vec(&full).unwrap();
    // the container comes from the document, the pad from the template document
    let out = import(&doc, Some(&tpl)).unwrap();
    let (_, back) = doc_of(&out, "memlist");
    assert_eq!(
        back["vendor"]["sd_memlist"]["container"]["banner_version"],
        81
    );
    // without a pad key and without a template the pad is the fill byte
    assert_eq!(import(&doc, None).unwrap().len(), f.len());
    // a template that is no JSON object and no known file is refused
    assert!(import(&doc, Some(b"{nope")).is_err());
    assert!(import(&doc, Some(&[0u8; 20])).is_err());
    // the template file of the other kind only supplies image bytes
    let menu = zero_file("Menu");
    assert_eq!(
        import(&doc, Some(&menu)).unwrap(),
        import(&doc, None).unwrap()
    );
}

#[test]
fn menu_items_survive_the_settings_cycle() {
    let f = zero_file("Menu");
    let (_, mut doc) = doc_of(&f, "menu");
    let item = menu::ftx1_items()
        .unwrap()
        .iter()
        .find(|i| i.value["type"] == "int" && i.stored_len() == 1 && !i.function)
        .unwrap();
    let min = item.value["min"].as_i64().unwrap();
    walker::set_path(doc.as_object_mut().unwrap(), item.doc_key, json!(min));
    let out = import(&doc, None).unwrap();
    let (_, back) = doc_of(&out, "menu");
    assert_eq!(walker::get_path(&back, item.doc_key), Some(&json!(min)));
    // a missing setting without a template is an error, with the template file it is kept
    let mut gap = doc.clone();
    gap["settings"] = json!({});
    gap["vendor"]["sd_menu"]
        .as_object_mut()
        .unwrap()
        .remove("settings_raw");
    assert!(matches!(import(&gap, None), Err(Error::Document(_))));
    assert!(import(&gap, Some(&out)).is_ok());
    // a value no cell can hold is refused
    walker::set_path(
        doc.as_object_mut().unwrap(),
        item.doc_key,
        json!(item.value["max"].as_i64().unwrap() + 1000),
    );
    assert!(matches!(import(&doc, None), Err(Error::Document(_))));
}

#[test]
fn lists_and_the_undecoded_listing_are_checked() {
    let f = zero_file("Menu");
    let (_, doc) = doc_of(&f, "menu");
    let mut d = doc.clone();
    d["qmb"].as_array_mut().unwrap().pop();
    assert!(import(&d, None).is_err());
    assert!(import(&d, Some(&f)).is_ok());
    let mut d = doc.clone();
    d["qmb"] = json!("x");
    assert!(import(&d, None).is_err());
    let mut d = doc.clone();
    let dup = d["qmb"][0].clone();
    d["qmb"].as_array_mut().unwrap().push(dup);
    assert!(import(&d, None).is_err());
    let mut d = doc.clone();
    d["qmb"][0]["index"] = json!(99);
    assert!(import(&d, None).is_err());
    let mut d = doc.clone();
    d.as_object_mut().unwrap().remove("qmb");
    assert!(import(&d, None).is_err());
    assert!(import(&d, Some(&f)).is_ok());
    let mut d = doc.clone();
    d["unknown_hex"] = json!([{"offset": 1_000_000, "length": 4, "zero": true}]);
    assert!(import(&d, None).is_err());
    d["unknown_hex"] = json!("x");
    assert!(import(&d, None).is_err());
    d["unknown_hex"] = json!([{"offset": 0, "length": 4, "unknown_hex": "00"}]);
    assert!(import(&d, None).is_err());
}

#[test]
fn container_facts_are_validated() {
    let f = zero_file("Menu");
    let (_, doc) = doc_of(&f, "menu");
    let mut d = doc.clone();
    d["vendor"]["sd_menu"]["prefix_hex"] = json!("zz");
    assert!(import(&d, None).is_err());
    let mut d = doc.clone();
    d["vendor"]["sd_menu"]["container"]["version"] = json!(u64::MAX);
    assert!(import(&d, None).is_err());
    let mut d = doc.clone();
    d["radio"] = json!("FT-3185");
    assert!(import(&d, None).is_err());
    // a template image of the wrong size
    let mut image = vec![0u8; 129_011];
    image.truncate(100_000);
    assert!(menu_image(spec().unwrap(), &doc, Some(&image)).is_err());
}

#[test]
fn derived_bits_follow_the_slots_of_a_memlist_file() {
    // rule derived_bitmaps_follow_slots: no slot has a channel, so only the extra bits survive in the derived bitmaps
    let f = zero_file("MemList");
    let (_, mut doc) = doc_of(&f, "memlist");
    doc["vendor"]["sd_memlist"]["mem_ch_info"] = json!({
        "derived_bits": {"mag_all": [3, 5], "mag_vhf": [3]},
        "extra_bits": {"mag_all": [7]},
    });
    let built = import(&doc, None).unwrap();
    let (p, back) = doc_of(&built, "memlist");
    let info = &back["vendor"]["sd_memlist"]["mem_ch_info"];
    assert_eq!(info["derived_bits"]["mag_all"], json!([]));
    assert_eq!(info["derived_bits"]["mag_vhf"], json!([]));
    assert_eq!(info["extra_bits"]["mag_all"], json!([7]));
    // the file with the stale bit builds back to itself, with and without the document
    assert_eq!(build(&p).unwrap(), built);
    assert_eq!(import(&back, Some(&built)).unwrap(), built);
}
