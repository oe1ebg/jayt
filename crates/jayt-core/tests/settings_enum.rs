//! Integration tier (SPEC R22): an enum setting the file holds as a number can be set by name or by code. Over the
//! synthetic FT-3185 image `settings_raw` (apo, beep, tot and prg_p1 stored with codes the menu has no name for; its
//! pager codes are out of range, so every build here is forced). Run with
//! `cargo test -p jayt-core --features integration`.
#![cfg(feature = "integration")]

use std::fs;
use std::path::Path;

use jayt_core::api::{build, document_of, settings_set, BuildOptions};
use jayt_core::menu::ft3185_items;
use serde_json::{json, Value};

/// (setting, canonical name, its code)
const CASES: [(&str, &str, u8); 4] = [
    ("apo", "3.0H", 3),
    ("beep", "HIGH", 2),
    ("prg_p1", "HOME", 2),
    ("tot", "2MIN", 2),
];

fn fixture() -> Vec<u8> {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance/files/synthetic_ft3185_image_settings_raw.bin");
    fs::read(p).unwrap()
}

fn forced(doc: &Value) -> Vec<u8> {
    build(
        doc,
        &BuildOptions {
            force: true,
            ..BuildOptions::default()
        },
    )
    .unwrap()
    .bytes
}

fn stored(bytes: &[u8], setting: &str) -> Vec<u8> {
    let key = format!("settings.{setting}");
    let it = ft3185_items()
        .unwrap()
        .iter()
        .find(|i| i.doc_key == key)
        .unwrap();
    it.gather(bytes)
}

#[test]
fn the_fixture_holds_raw_numbers() {
    let doc = document_of(&fixture()).unwrap();
    for (k, _, _) in CASES {
        assert!(
            doc["settings"][k].is_number(),
            "{k}: {}",
            doc["settings"][k]
        );
    }
}

#[test]
fn a_number_that_names_a_code_builds_the_bytes_of_its_name() {
    let doc = document_of(&fixture()).unwrap();
    for (k, name, code) in CASES {
        let mut by_name = doc.clone();
        by_name["settings"][k] = json!(name);
        let mut by_number = doc.clone();
        by_number["settings"][k] = json!(code);
        let (a, b) = (forced(&by_name), forced(&by_number));
        assert_eq!(a, b, "{k}");
        assert_eq!(stored(&a, k), vec![code], "{k}");
    }
}

#[test]
fn set_by_name_over_a_raw_number_builds_and_reads_back_the_name() {
    let doc = document_of(&fixture()).unwrap();
    for (k, name, code) in CASES {
        let set = settings_set(&doc, k, &json!(name)).unwrap();
        assert_eq!(set["document"]["settings"][k], name, "{k}");
        let bytes = forced(&set["document"]);
        assert_eq!(stored(&bytes, k), vec![code], "{k}");
        let back = document_of(&bytes).unwrap();
        assert_eq!(back["settings"][k], name, "{k}");
        // by number: the document holds the canonical name too
        let by_num = settings_set(&doc, k, &json!(code)).unwrap();
        assert_eq!(by_num["document"]["settings"][k], name, "{k}");
    }
}

#[test]
fn a_number_that_names_no_code_and_an_unknown_name_keep_their_behaviour() {
    let doc = document_of(&fixture()).unwrap();
    // the fixture's own raw numbers survive a build unchanged
    assert_eq!(forced(&doc), fixture());
    assert_eq!(doc["settings"]["apo"], 9);
    let e = settings_set(&doc, "apo", &json!("NOPE")).unwrap_err();
    assert_eq!(e.kind, "request");
    assert!(e.message.contains("must be a number"), "{}", e.message);
}
