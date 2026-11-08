//! Integration tier (SPEC R22): every `synthetic_ftx1_rt_*.FTX1` fixture exports the expected plain and lossless
//! documents and the expected `info`. Run with `cargo test -p jayt-core --features integration`.
#![cfg(feature = "integration")]

use std::fs;
use std::path::{Path, PathBuf};

use jayt_core::{ExportMode, ExportOptions};
use serde_json::Value;

fn files() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/files")
}

fn read_json(p: &Path) -> Value {
    serde_json::from_slice(&fs::read(p).unwrap()).unwrap()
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

fn fixtures() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(files())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("synthetic_ftx1_rt_") && n.ends_with(".FTX1"))
        })
        .collect();
    v.sort();
    v
}

fn companion(p: &Path, suffix: &str) -> PathBuf {
    let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
    p.with_file_name(format!("{stem}{suffix}"))
}

#[test]
fn every_rt_fixture_exports_the_expected_documents() {
    let all = fixtures();
    assert_eq!(all.len(), 10, "{all:?}");
    for p in all {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let parsed =
            jayt_core::parse(&fs::read(&p).unwrap()).unwrap_or_else(|e| panic!("{name}: {e}"));
        // the country is not stored in the file: country_us was converted with RadioCountry 1, the rest with 4
        let country = name.contains("country_us").then_some(1);
        for (mode, suffix) in [
            (ExportMode::Plain, ".json"),
            (ExportMode::Lossless, ".lossless.json"),
        ] {
            let want = read_json(&companion(&p, suffix));
            let got = parsed.export(ExportOptions { mode, country }).unwrap();
            if let Some(d) = first_diff(&got, &want, "") {
                panic!("{name} {mode:?}: {d}");
            }
        }
        assert_eq!(
            parsed.info().unwrap(),
            read_json(&companion(&p, ".info.json")),
            "{name} info"
        );
    }
}

#[test]
fn the_all_mode_equals_lossless_and_truncation_never_panics() {
    let p = &fixtures()[0];
    let bytes = fs::read(p).unwrap();
    let parsed = jayt_core::parse(&bytes).unwrap();
    let all = parsed
        .export(ExportOptions {
            mode: ExportMode::All,
            country: None,
        })
        .unwrap();
    assert_eq!(all, parsed.export(ExportOptions::default()).unwrap());
    for cut in [0, 10, 94, 300_000, bytes.len() - 1] {
        std::panic::catch_unwind(|| {
            let _ = jayt_core::parse(&bytes[..cut]);
        })
        .unwrap_or_else(|_| panic!("panicked at {cut} bytes"));
    }
}
