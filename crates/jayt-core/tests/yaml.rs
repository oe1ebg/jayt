//! Integration tier (SPEC R22): the YAML form of the radio document (R11 `export --format yaml`) over the conformance
//! corpus. Every JSON value of `conformance/` survives `JSON -> YAML -> value`; every fixture exports as YAML, the YAML
//! describes the same document as the JSON, and importing it rebuilds the file byte-identically (also as a template).
//! Run with `cargo test -p jayt-core --features integration`.
#![cfg(feature = "integration")]

use std::fs;
use std::path::{Path, PathBuf};

use jayt_core::yaml::{document_from_yaml, document_to_yaml, read_document, sniff_document};
use jayt_core::{ExportMode, ExportOptions, ImportOptions};
use serde_json::Value;

fn conformance() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance")
}

fn json_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for e in fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            json_files(&p, out);
        } else if p.extension().is_some_and(|x| x == "json") {
            out.push(p);
        }
    }
}

/// The data files of `conformance/files` (not the JSON companions).
fn fixtures() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(conformance().join("files"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x != "json"))
        .collect();
    v.sort();
    v
}

fn name(p: &Path) -> String {
    p.file_name().unwrap().to_string_lossy().into_owned()
}

/// The country an RT fixture was converted with (the file does not store it).
fn export_opts(p: &Path, mode: ExportMode) -> ExportOptions {
    let country = name(p)
        .contains("_rt_")
        .then(|| if name(p).contains("country_us") { 1 } else { 4 });
    ExportOptions { mode, country }
}

#[test]
fn every_json_value_of_the_corpus_survives_yaml() {
    let mut files = Vec::new();
    json_files(&conformance(), &mut files);
    assert!(files.len() > 200, "{} files", files.len());
    for p in files {
        let value: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
        let yaml = document_to_yaml(&value);
        let back = document_from_yaml(&yaml).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
        assert_eq!(back, value, "{}", p.display());
        // deterministic and stable: the YAML of the value read back is the same text
        assert_eq!(document_to_yaml(&back), yaml, "{}", p.display());
    }
}

#[test]
fn expected_documents_survive_yaml_and_are_recognised_by_content() {
    let mut seen = 0;
    for stem in fs::read_dir(conformance().join("files"))
        .unwrap()
        .map(|e| name(&e.unwrap().path()))
        .filter(|n| {
            n.ends_with(".lossless.json") || (n.ends_with(".json") && !n.ends_with(".info.json"))
        })
    {
        let value: Value =
            serde_json::from_slice(&fs::read(conformance().join("files").join(&stem)).unwrap())
                .unwrap();
        let yaml = document_to_yaml(&value);
        // no anchors, aliases, tags or flow collections beyond the empty ones
        assert!(
            !yaml.contains(": &") && !yaml.contains(": *") && !yaml.contains(": !"),
            "{stem}"
        );
        assert_eq!(
            sniff_document(yaml.as_bytes()).unwrap().unwrap(),
            value,
            "{stem}"
        );
        assert_eq!(read_document(yaml.as_bytes()).unwrap(), value, "{stem}");
        seen += 1;
    }
    assert!(seen > 90, "{seen} documents");
}

#[test]
fn yaml_and_json_exports_describe_the_same_document_and_rebuild_the_file() {
    let all = fixtures();
    assert_eq!(all.len(), 49);
    for p in all {
        let bytes = fs::read(&p).unwrap();
        let parsed = jayt_core::parse(&bytes).unwrap();
        for mode in [ExportMode::Plain, ExportMode::Lossless] {
            let doc = parsed.export(export_opts(&p, mode)).unwrap();
            let yaml = document_to_yaml(&doc);
            assert_eq!(yaml, document_to_yaml(&doc.clone()), "{}", name(&p));
            let back = document_from_yaml(&yaml).unwrap_or_else(|e| panic!("{}: {e}", name(&p)));
            assert_eq!(back, doc, "{} {mode:?}", name(&p));
            // the JSON text of the document reads back as the same value, too
            let json: Value =
                serde_json::from_str(&serde_json::to_string_pretty(&doc).unwrap()).unwrap();
            assert_eq!(json, back, "{}", name(&p));
        }
        // lossless YAML -> import: the same bytes, without a template
        let doc = parsed
            .export(export_opts(&p, ExportMode::Lossless))
            .unwrap();
        let from_yaml = read_document(document_to_yaml(&doc).as_bytes()).unwrap();
        let rebuilt = jayt_core::import(&from_yaml, ImportOptions::default())
            .unwrap_or_else(|e| panic!("{}: {e}", name(&p)));
        assert!(rebuilt == bytes, "{}: import(yaml) differs", name(&p));
        // a YAML document as the template supplies what a plain document lacks
        let plain = parsed.export(export_opts(&p, ExportMode::Plain)).unwrap();
        let yaml_template = document_to_yaml(&doc).into_bytes();
        let with_template = jayt_core::import(
            &plain,
            ImportOptions {
                template: Some(yaml_template),
                ..ImportOptions::default()
            },
        )
        .unwrap_or_else(|e| panic!("{}: {e}", name(&p)));
        assert!(
            with_template == bytes,
            "{}: import(plain, yaml template) differs",
            name(&p)
        );
    }
}

#[test]
fn check_treats_a_yaml_document_like_the_json_one() {
    for p in fixtures() {
        let bytes = fs::read(&p).unwrap();
        let doc = jayt_core::parse(&bytes)
            .unwrap()
            .export(export_opts(&p, ExportMode::Lossless))
            .unwrap();
        let as_json =
            jayt_core::check_report(serde_json::to_string(&doc).unwrap().as_bytes()).unwrap();
        let as_yaml = jayt_core::check_report(document_to_yaml(&doc).as_bytes()).unwrap();
        assert_eq!(as_yaml.format, None, "{}", name(&p));
        assert_eq!(as_yaml.findings, as_json.findings, "{}", name(&p));
    }
}

#[test]
fn binary_fixtures_are_not_documents() {
    for p in fixtures() {
        assert!(
            sniff_document(&fs::read(&p).unwrap()).is_none(),
            "{}",
            name(&p)
        );
    }
}
