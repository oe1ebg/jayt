//! Integration tier (SPEC R22): byte identity of the FT-3185 RT build through `import_with_notes`, the entry point of the
//! CLI and the MCP server. Same four cases as the unit tier, self-contained. Run with
//! `cargo test -p jayt-core --features integration`.
#![cfg(feature = "integration")]

use std::fs;
use std::path::Path;

use jayt_core::{edit, ExportMode, ExportOptions, ImportOptions};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

const LEN: usize = 74_113;
const UNEDITED_SHA256: &str = "a4f33187fb82953b3c819035f29a266213153f46e7c519421211c357f0fca060";
const EDITED_SHA256: &str = "0c873c15ee4172057bd44cf52e6958d635ea305af159e90a06a0de211e48fddc";
const EDITED_OFFSET: usize = 0x101cc;

fn template() -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance/files/synthetic_ft3185_rt_basic.FT3185");
    fs::read(path).unwrap()
}

fn hex_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn built(edits: &[(&str, Value)]) -> Vec<u8> {
    let tpl = template();
    let mut doc = jayt_core::parse(&tpl)
        .unwrap()
        .export(ExportOptions {
            mode: ExportMode::Lossless,
            country: None,
        })
        .unwrap();
    if !edits.is_empty() {
        let fields: Map<String, Value> = edits
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect();
        edit::channels_set(&mut doc, "pmg.channels", 0, &fields).unwrap();
    }
    jayt_core::import_with_notes(
        &doc,
        ImportOptions {
            to: Some("ft3185_rt".into()),
            template: Some(tpl),
            country: Some(1),
            region: None,
        },
    )
    .unwrap()
    .0
}

fn check_edited(out: &[u8]) {
    let base = template();
    assert_eq!(out.len(), LEN);
    assert_eq!(hex_digest(out), EDITED_SHA256);
    let diff: Vec<usize> = (0..LEN).filter(|&i| out[i] != base[i]).collect();
    assert_eq!(diff, vec![EDITED_OFFSET]);
    assert_eq!((base[EDITED_OFFSET], out[EDITED_OFFSET]), (0x00, 0x01));
}

#[test]
fn unedited_build_is_the_template() {
    let out = built(&[]);
    assert_eq!(out.len(), LEN);
    assert_eq!(hex_digest(&out), UNEDITED_SHA256);
    assert!(out == template());
}

#[test]
fn bell_edit_changes_one_byte() {
    check_edited(&built(&[("bell", json!(2))]));
}

#[test]
fn auto_step_edit_changes_one_byte() {
    check_edited(&built(&[("auto_step", json!(false))]));
}

#[test]
fn both_edits_change_the_same_one_byte() {
    check_edited(&built(&[("bell", json!(2)), ("auto_step", json!(false))]));
}
