//! Integration tier (SPEC R22): `parse` + `export` against the expected documents of `conformance/files` for every
//! format whose module exists. Key order is ignored (`serde_json::Value` equality). Run with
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

/// Byte fixtures of the ADMS-19 format.
fn adms_fixtures() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(conformance().join("files"))
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("synthetic_ftx1_adms_") && n.ends_with(".FTX-1"))
        })
        .collect();
    v.sort();
    v
}

fn companion(p: &Path, suffix: &str) -> PathBuf {
    let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
    p.with_file_name(format!("{stem}{suffix}"))
}

/// First differing path of two documents, for a readable failure.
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
fn every_adms19_fixture_exports_the_expected_documents() {
    let fixtures = adms_fixtures();
    assert_eq!(fixtures.len(), 9, "{fixtures:?}");
    for p in fixtures {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let parsed =
            jayt_core::parse(&fs::read(&p).unwrap()).unwrap_or_else(|e| panic!("{name}: {e}"));
        for (mode, suffix) in [
            (ExportMode::Plain, ".json"),
            (ExportMode::Lossless, ".lossless.json"),
        ] {
            let want = read_json(&companion(&p, suffix));
            // country_uk is exported with RadioCountry 3, every other case with the default
            let country = name.contains("country_uk").then_some(3);
            let got = parsed.export(ExportOptions { mode, country }).unwrap();
            if let Some(d) = first_diff(&got, &want, "") {
                panic!("{name} {mode:?}: {d}");
            }
            assert_eq!(got, want, "{name} {mode:?}");
        }
        let info = parsed.info().unwrap();
        assert_eq!(info, read_json(&companion(&p, ".info.json")), "{name} info");
    }
}

#[test]
fn the_all_mode_of_an_adms_file_equals_lossless() {
    let p = &adms_fixtures()[0];
    let parsed = jayt_core::parse(&fs::read(p).unwrap()).unwrap();
    let all = parsed
        .export(ExportOptions {
            mode: ExportMode::All,
            country: None,
        })
        .unwrap();
    let lossless = parsed.export(ExportOptions::default()).unwrap();
    assert_eq!(all, lossless);
}

#[test]
fn adms_mutants_never_panic_and_only_structural_damage_is_refused() {
    let dir = conformance().join("check");
    let mut parsed = 0;
    for e in fs::read_dir(dir).unwrap().filter_map(|e| e.ok()) {
        let p = e.path();
        let n = p.file_name().unwrap().to_string_lossy().into_owned();
        if !n.starts_with("ftx1_adms_") || !n.ends_with(".FTX-1") {
            continue;
        }
        let bytes = fs::read(&p).unwrap();
        let outcome = std::panic::catch_unwind(|| {
            jayt_core::detect(&bytes).and_then(|_| jayt_core::parse(&bytes))
        })
        .unwrap_or_else(|_| panic!("{n}: parse panicked"));
        let findings = read_json(&companion(&p, ".findings.json"));
        let fatal = findings["findings"].as_array().unwrap().iter().any(|f| {
            matches!(
                f["rule"].as_str(),
                Some("adms_parse" | "adms_declared_length")
            )
        });
        match (fatal, outcome) {
            (false, Ok(_)) => parsed += 1,
            (true, Err(e)) => assert!(
                e.location().is_some() || matches!(e, jayt_core::Error::UnknownFormat(_)),
                "{n}: {e}"
            ),
            (false, Err(e)) => panic!("{n}: no fatal finding but refused: {e}"),
            (true, Ok(_)) => panic!("{n}: a fatal finding but parse succeeded"),
        }
    }
    assert!(parsed >= 5, "{parsed}");
}

#[test]
fn truncating_an_adms_file_anywhere_is_an_error_or_a_parse_never_a_panic() {
    let bytes = fs::read(&adms_fixtures()[1]).unwrap();
    for cut in (0..bytes.len())
        .step_by(997)
        .chain([bytes.len() - 1, 540, 541, 542])
    {
        let part = &bytes[..cut];
        std::panic::catch_unwind(|| {
            let _ = jayt_core::parse(part);
        })
        .unwrap_or_else(|_| panic!("panicked at {cut} bytes"));
    }
}
