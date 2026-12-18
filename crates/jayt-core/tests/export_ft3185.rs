//! Integration tier (SPEC R22): `parse` + `export` of the three FT-3185 formats against the expected documents of
//! `conformance/files` (plain, lossless, info), key for key. Run with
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

/// Byte fixtures `synthetic_ft3185_<kind>_*` (not the JSON companions).
fn fixtures(kind: &str) -> Vec<PathBuf> {
    let prefix = format!("synthetic_ft3185_{kind}_");
    let mut v: Vec<PathBuf> = fs::read_dir(conformance().join("files"))
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&prefix) && !n.ends_with(".json"))
        })
        .collect();
    v.sort();
    v
}

fn companion(p: &Path, suffix: &str) -> PathBuf {
    let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
    p.with_file_name(format!("{stem}{suffix}"))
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

/// Every fixture of `kind` exports the expected plain and lossless documents and the expected info.
fn check_kind(kind: &str, count: usize) {
    let files = fixtures(kind);
    assert_eq!(files.len(), count, "{files:?}");
    for p in files {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let parsed =
            jayt_core::parse(&fs::read(&p).unwrap()).unwrap_or_else(|e| panic!("{name}: {e}"));
        for (mode, suffix) in [
            (ExportMode::Plain, ".json"),
            (ExportMode::Lossless, ".lossless.json"),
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
fn every_ft3185_image_fixture_exports_the_expected_documents() {
    check_kind("image", 7);
}

#[test]
fn every_ft3185_wire_fixture_exports_the_expected_documents() {
    check_kind("wire", 1);
}

#[test]
fn every_ft3185_rt_fixture_exports_the_expected_documents() {
    check_kind("rt", 4);
}

#[test]
fn the_all_mode_equals_lossless_and_a_country_changes_nothing() {
    for kind in ["image", "wire", "rt"] {
        let p = &fixtures(kind)[0];
        let parsed = jayt_core::parse(&fs::read(p).unwrap()).unwrap();
        let lossless = parsed.export(ExportOptions::default()).unwrap();
        let all = parsed
            .export(ExportOptions {
                mode: ExportMode::All,
                country: Some(3),
            })
            .unwrap();
        assert_eq!(all, lossless, "{kind}");
    }
}

#[test]
fn truncated_or_damaged_ft3185_files_are_errors_or_parses_never_panics() {
    for kind in ["image", "wire", "rt"] {
        let bytes = fs::read(&fixtures(kind)[0]).unwrap();
        let step = (bytes.len() / 97).max(1);
        for cut in (0..bytes.len()).step_by(step).chain([bytes.len() - 1]) {
            let part = &bytes[..cut];
            std::panic::catch_unwind(|| {
                let _ = jayt_core::parse(part);
            })
            .unwrap_or_else(|_| panic!("{kind}: panicked at {cut} bytes"));
        }
        // single-byte damage across the file: parse may fail but never panics
        for at in (0..bytes.len()).step_by(step) {
            let mut b = bytes.clone();
            b[at] ^= 0xFF;
            std::panic::catch_unwind(|| {
                if let Ok(p) = jayt_core::parse(&b) {
                    let _ = p.export(ExportOptions::default());
                }
            })
            .unwrap_or_else(|_| panic!("{kind}: panicked on damage at {at}"));
        }
    }
}

// ---- RT document: the HOME flag bits and DTMF memories in the exported documents (R9, R10)

#[test]
fn rt_export_shows_info_unknown_and_the_dtmf_forms() {
    let s = jayt_core::spec::spec().unwrap();
    let region = |k: &str| s.region(k).unwrap_or_else(|| panic!("{k}")).offset;
    let home = region("ft3185_rt.image") + region("ft3185_image.home_info");
    let dtmf = region("ft3185_rt.dtmf");
    let mut b = fs::read(conformance().join("files/synthetic_ft3185_rt_basic.FT3185")).unwrap();
    b[home] = (b[home] & 0x0F) | 0x20;
    b[dtmf..dtmf + 33].fill(0);
    b[dtmf..dtmf + 3].copy_from_slice(b"9--");
    b[dtmf + 33 + 20] = 1; // a byte behind the NUL of memory 1
    let doc = |mode| {
        jayt_core::parse(&b)
            .unwrap()
            .export(ExportOptions {
                mode,
                country: None,
            })
            .unwrap()
    };
    for mode in [ExportMode::Plain, ExportMode::Lossless] {
        let d = doc(mode);
        assert_eq!(d["settings"]["dt_mem"][0], "9--");
        assert_eq!(
            d["settings"]["dt_mem"][1]["hex"].as_str().unwrap().len(),
            66
        );
    }
    let d = doc(ExportMode::Lossless);
    assert_eq!(
        d["vendor"]["rtsystems"]["image"]["home_info"]["info_unknown"],
        2
    );
}
