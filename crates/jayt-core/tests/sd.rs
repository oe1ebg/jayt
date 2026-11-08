//! Integration tier (SPEC R22): the FTX-1 microSD MEM LIST / MENU files against the expected documents of
//! `conformance/files`, plus the damaged files of `conformance/check`. Run with
//! `cargo test -p jayt-core --features integration`.
#![cfg(feature = "integration")]

use std::fs;
use std::path::{Path, PathBuf};

use jayt_core::{ExportMode, ExportOptions};
use serde_json::Value;

fn conformance() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance")
}

fn read_json(p: &Path) -> Value {
    serde_json::from_slice(&fs::read(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))).unwrap()
}

fn companion(p: &Path, suffix: &str) -> PathBuf {
    let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
    p.with_file_name(format!("{stem}{suffix}"))
}

fn files_in(dir: &str, prefix: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(conformance().join(dir))
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(prefix) && n.ends_with(".dat"))
        })
        .collect();
    v.sort();
    v
}

fn first_diff(a: &Value, b: &Value, path: &str) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys()) {
                match (x.get(k), y.get(k)) {
                    (Some(l), Some(r)) => {
                        if let Some(d) = first_diff(l, r, &format!("{path}.{k}")) {
                            return Some(d);
                        }
                    }
                    _ => return Some(format!("{path}.{k}: present on one side only")),
                }
            }
            None
        }
        (Value::Array(x), Value::Array(y)) => {
            if x.len() != y.len() {
                return Some(format!("{path}: {} items, expected {}", x.len(), y.len()));
            }
            x.iter()
                .zip(y)
                .enumerate()
                .find_map(|(i, (l, r))| first_diff(l, r, &format!("{path}[{i}]")))
        }
        _ => (a != b).then(|| format!("{path}: {a} != {b}")),
    }
}

#[test]
fn every_sd_fixture_exports_the_expected_documents() {
    let fixtures = files_in("files", "synthetic_ftx1_sd_");
    assert_eq!(fixtures.len(), 11, "{fixtures:?}");
    for p in fixtures {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let parsed =
            jayt_core::parse(&fs::read(&p).unwrap()).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(parsed.detected().notes.is_empty(), "{name}");
        for (mode, suffix) in [
            (ExportMode::Plain, ".json"),
            (ExportMode::Lossless, ".lossless.json"),
            (ExportMode::All, ".lossless.json"),
        ] {
            let want = read_json(&companion(&p, suffix));
            let got = parsed
                .export(ExportOptions {
                    mode,
                    country: None,
                })
                .unwrap();
            if let Some(d) = first_diff(&got, &want, "") {
                panic!("{name} {mode:?}: {d}");
            }
            assert_eq!(got, want, "{name} {mode:?}");
        }
        assert_eq!(
            parsed.info().unwrap(),
            read_json(&companion(&p, ".info.json")),
            "{name} info"
        );
    }
}

#[test]
fn sd_mutants_never_panic_and_the_checksum_gate_matches_the_findings() {
    let mut parsed = 0;
    let mut refused = 0;
    for p in files_in("check", "ftx1_sd_") {
        let n = p.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = fs::read(&p).unwrap();
        let outcome = std::panic::catch_unwind(|| {
            jayt_core::detect(&bytes).and_then(|_| jayt_core::parse(&bytes))
        })
        .unwrap_or_else(|_| panic!("{n}: parse panicked"));
        let findings = read_json(&companion(&p, ".findings.json"));
        let rules: Vec<&str> = findings["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|f| f["rule"].as_str())
            .collect();
        match outcome {
            Ok(_) => {
                parsed += 1;
                // the radio refuses these before it looks at the body
                for fatal in ["sd_size", "sd_banner_shape", "sd_crc", "sd_kind"] {
                    assert!(!rules.contains(&fatal), "{n}: parsed but {fatal}");
                }
            }
            Err(e) => {
                refused += 1;
                assert!(
                    e.location().is_some() || matches!(e, jayt_core::Error::UnknownFormat(_)),
                    "{n}: {e}"
                );
            }
        }
    }
    assert!(
        parsed >= 8 && refused >= 3,
        "{parsed} parsed, {refused} refused"
    );
}

#[test]
fn truncating_an_sd_file_anywhere_is_an_error_never_a_panic() {
    let bytes = fs::read(&files_in("files", "synthetic_ftx1_sd_menu_settings")[0]).unwrap();
    for cut in [0, 1, 575, 576, 577, 5000, bytes.len() - 1] {
        let part = &bytes[..cut];
        let r = std::panic::catch_unwind(|| jayt_core::parse(part))
            .unwrap_or_else(|_| panic!("panicked at {cut} bytes"));
        assert!(r.is_err(), "{cut}");
    }
}

#[test]
fn a_file_with_other_banner_spacing_exports_the_same_document_with_a_note() {
    let p = &files_in("files", "synthetic_ftx1_sd_memlist_basic")[0];
    let mut bytes = fs::read(p).unwrap();
    let want = read_json(&companion(p, ".json"));
    // line 9 with single spaces instead of two; the checksum is of the body, which is unchanged
    let line = String::from_utf8(bytes[512..574].to_vec()).unwrap();
    let words: Vec<&str> = line.split_whitespace().collect();
    let odd = format!("{:<62}", words.join(" "));
    bytes[512..574].copy_from_slice(odd.as_bytes());
    let parsed = jayt_core::parse(&bytes).unwrap();
    assert_eq!(parsed.detected().notes.len(), 1);
    let got = parsed
        .export(ExportOptions {
            mode: ExportMode::Plain,
            country: None,
        })
        .unwrap();
    // only the file hash differs
    let mut got = got;
    got["source"]["file"] = want["source"]["file"].clone();
    assert_eq!(got, want);
}
