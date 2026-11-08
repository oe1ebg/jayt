//! Integration tier (SPEC R22): the bare FTX-1 image (rule `ftx1_image_document`): export against the expected
//! documents of `conformance/files`, `parse -> build`, `export -> import` round trips and the relation to the ADMS-19
//! document of the same image. Run with `cargo test -p jayt-core --features integration`.
#![cfg(feature = "integration")]

use std::fs;
use std::path::{Path, PathBuf};

use jayt_core::{ExportMode, ExportOptions, ImportOptions};
use serde_json::Value;

fn conformance() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/files")
}

fn read_json(p: &Path) -> Value {
    serde_json::from_slice(&fs::read(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))).unwrap()
}

fn fixtures() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(conformance())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            let n = p.file_name().unwrap().to_string_lossy().into_owned();
            n.starts_with("synthetic_ftx1_image_") && n.ends_with(".bin")
        })
        .collect();
    v.sort();
    v
}

fn companion(p: &Path, suffix: &str) -> PathBuf {
    let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
    p.with_file_name(format!("{stem}{suffix}"))
}

fn export(bytes: &[u8], mode: ExportMode) -> Value {
    jayt_core::parse(bytes)
        .unwrap()
        .export(ExportOptions {
            mode,
            country: None,
        })
        .unwrap()
}

fn import(doc: &Value, template: Option<&[u8]>) -> jayt_core::Result<Vec<u8>> {
    jayt_core::import(
        doc,
        ImportOptions {
            to: Some("ftx1_image".into()),
            template: template.map(<[u8]>::to_vec),
            country: None,
            region: None,
        },
    )
}

#[test]
fn every_bare_image_fixture_exports_the_expected_documents_and_info() {
    let all = fixtures();
    assert_eq!(all.len(), 7, "{all:?}");
    for p in all {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = fs::read(&p).unwrap();
        let parsed = jayt_core::parse(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(parsed.detected().format, "ftx1_image", "{name}");
        for (mode, suffix) in [
            (ExportMode::Plain, ".json"),
            (ExportMode::Lossless, ".lossless.json"),
        ] {
            let want = read_json(&companion(&p, suffix));
            assert_eq!(export(&bytes, mode), want, "{name} {suffix}");
        }
        assert_eq!(
            parsed.info().unwrap(),
            read_json(&companion(&p, ".info.json")),
            "{name}"
        );
    }
}

#[test]
fn parse_build_and_export_import_are_byte_identical() {
    for p in fixtures() {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = fs::read(&p).unwrap();
        assert_eq!(
            jayt_core::parse(&bytes).unwrap().build().unwrap(),
            bytes,
            "{name} build"
        );
        for mode in [ExportMode::Lossless, ExportMode::Plain] {
            let doc = export(&bytes, mode);
            assert_eq!(import(&doc, None).unwrap(), bytes, "{name} {mode:?}");
            assert_eq!(
                import(&doc, Some(&bytes)).unwrap(),
                bytes,
                "{name} {mode:?} with the file as template"
            );
        }
    }
}

#[test]
fn the_document_is_the_adms_document_of_the_same_image_without_the_container() {
    // the image inside every ADMS-19 fixture that has a bare twin
    for p in fixtures() {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let case = name
            .strip_prefix("synthetic_ftx1_image_")
            .and_then(|n| n.strip_suffix(".bin"))
            .unwrap();
        let adms =
            fs::read(conformance().join(format!("synthetic_ftx1_adms_{case}.FTX-1"))).unwrap();
        let bare = fs::read(&p).unwrap();
        assert!(
            adms.windows(bare.len()).any(|w| w == bare.as_slice()),
            "{name}"
        );
        let a = export(&adms, ExportMode::Plain);
        let b = export(&bare, ExportMode::Plain);
        for key in [
            "channels",
            "pms",
            "special",
            "home",
            "memory_info",
            "layout",
            "radio",
            "unknown_hex",
        ] {
            assert_eq!(a[key], b[key], "{name} {key}");
        }
        assert!(b.get("model_code").is_none());
        for key in ["container", "comments", "rebuild"] {
            assert!(b["vendor"]["adms19"].get(key).is_none(), "{name} {key}");
        }
        assert_eq!(
            a["vendor"]["adms19"]["mem_ch_info"],
            b["vendor"]["adms19"]["mem_ch_info"]
        );
    }
}

#[test]
fn an_edited_document_builds_an_image_with_exactly_that_edit() {
    let p = conformance().join("synthetic_ftx1_image_basic.bin");
    let bytes = fs::read(&p).unwrap();
    let mut doc = export(&bytes, ExportMode::Plain);
    doc["channels"][0]["freq_hz"] = Value::from(146_520_000u64);
    doc["channels"].as_array_mut().unwrap().remove(1);
    let out = import(&doc, Some(&bytes)).unwrap();
    assert_eq!(out.len(), bytes.len());
    assert_ne!(out, bytes);
    let again = export(&out, ExportMode::Plain);
    assert_eq!(again["channels"][0]["freq_hz"], 146_520_000);
    assert_eq!(
        again["channels"].as_array().unwrap().len(),
        doc["channels"].as_array().unwrap().len()
    );
    // the template-free import of the same document: the removed slot becomes a blank slot
    let alone = import(&doc, None);
    assert!(alone.is_ok(), "{alone:?}");
}

#[test]
fn refusals_are_document_errors() {
    let bytes = fs::read(conformance().join("synthetic_ftx1_image_basic.bin")).unwrap();
    let mut doc = export(&bytes, ExportMode::Plain);
    doc["radio"] = Value::from("FT-3185");
    assert!(import(&doc, None).is_err());
    let mut doc = export(&bytes, ExportMode::Plain);
    doc["layout"] = Value::from("middle");
    assert!(import(&doc, None).is_err());
    // an image of a size that is no layout is not an image
    assert!(jayt_core::parse(&bytes[..bytes.len() - 1]).is_err());
}
