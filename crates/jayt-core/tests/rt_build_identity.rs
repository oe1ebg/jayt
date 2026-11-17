//! Unit tier: byte identity of the FT-3185 RT build. The synthetic RT fixture is the template, its lossless export the
//! document. The unedited build equals the fixture; the values `bell` and `auto_step` of `pmg.channels[0]` have no
//! place in the RT file, so editing them changes exactly one byte (0x101cc, 0x00 -> 0x01), the same in every case.
use std::fs;
use std::path::Path;

use jayt_core::{edit, ExportMode, ExportOptions, ImportOptions};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

const LEN: usize = 74_113;
const UNEDITED_SHA256: &str = "a4f33187fb82953b3c819035f29a266213153f46e7c519421211c357f0fca060";
const EDITED_SHA256: &str = "0c873c15ee4172057bd44cf52e6958d635ea305af159e90a06a0de211e48fddc";
const EDITED_OFFSET: usize = 0x101cc;

fn fixture() -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance/files/synthetic_ft3185_rt_basic.FT3185");
    fs::read(path).unwrap()
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Build the fixture's lossless document back into an RT file after the given edits of `pmg.channels[0]`.
fn build(edits: &[(&str, Value)]) -> Vec<u8> {
    let bytes = fixture();
    let mut doc = jayt_core::parse(&bytes)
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
    let (out, _notes) = jayt_core::import_with_notes(
        &doc,
        ImportOptions {
            to: Some("ft3185_rt".into()),
            template: Some(bytes),
            country: Some(1),
            region: None,
        },
    )
    .unwrap();
    out
}

fn assert_edited(out: &[u8]) {
    assert_eq!(out.len(), LEN);
    assert_eq!(sha256_hex(out), EDITED_SHA256);
    let base = fixture();
    let diff: Vec<usize> = (0..LEN).filter(|&i| out[i] != base[i]).collect();
    assert_eq!(diff, vec![EDITED_OFFSET]);
    assert_eq!((base[EDITED_OFFSET], out[EDITED_OFFSET]), (0x00, 0x01));
}

#[test]
fn unedited_build_is_the_fixture() {
    let out = build(&[]);
    assert_eq!(out.len(), LEN);
    assert_eq!(sha256_hex(&out), UNEDITED_SHA256);
    assert!(out == fixture());
}

#[test]
fn bell_edit_changes_one_byte() {
    assert_edited(&build(&[("bell", json!(2))]));
}

#[test]
fn auto_step_edit_changes_one_byte() {
    assert_edited(&build(&[("auto_step", json!(false))]));
}

#[test]
fn both_edits_change_the_same_one_byte() {
    assert_edited(&build(&[("bell", json!(2)), ("auto_step", json!(false))]));
}
