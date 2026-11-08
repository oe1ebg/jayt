//! Conformance harness skeleton (SPEC R22 integration tier): walks `conformance/MANIFEST.json`.
//!
//! Today it proves content detection over the whole corpus; later builders add the parse/build, export/import,
//! check and protocol-replay comparisons to the same walk. Run with `cargo test -p jayt-core --features integration`.
#![cfg(feature = "integration")]

use std::collections::BTreeMap;
use std::fs;
use std::panic::catch_unwind;
use std::path::{Path, PathBuf};

use serde_json::Value;
use sha2::{Digest, Sha256};

fn conformance_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance")
}

fn read_json(p: &Path) -> Value {
    serde_json::from_slice(&fs::read(p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
        .unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// Manifest entries: relative path -> sha256.
fn manifest() -> BTreeMap<String, String> {
    read_json(&conformance_dir().join("MANIFEST.json"))["files"]
        .as_object()
        .expect("MANIFEST.files")
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().expect("sha256").to_owned()))
        .collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Files of `dir` that are byte fixtures (not the JSON companions).
fn byte_fixtures(dir: &str) -> Vec<(String, PathBuf)> {
    manifest()
        .keys()
        .filter(|k| k.starts_with(&format!("{dir}/")) && !k.ends_with(".json"))
        .map(|k| (k.clone(), conformance_dir().join(k)))
        .collect()
}

fn stem(path: &Path) -> String {
    path.file_stem().unwrap().to_string_lossy().into_owned()
}

#[test]
fn manifest_hashes_match_the_files() {
    let dir = conformance_dir();
    let m = manifest();
    assert!(m.len() > 100, "manifest unexpectedly small: {}", m.len());
    for (rel, want) in &m {
        let bytes = fs::read(dir.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
        assert_eq!(&hex(&Sha256::digest(&bytes)), want, "{rel}");
    }
}

#[test]
fn detect_identifies_every_fixture() {
    let fixtures = byte_fixtures("files");
    assert!(fixtures.len() >= 40, "only {} fixtures", fixtures.len());
    for (rel, path) in fixtures {
        let expected = read_json(&path.with_file_name(format!("{}.json", stem(&path))));
        let want = expected["source"]["format"]
            .as_str()
            .unwrap_or_else(|| panic!("{rel}: no source.format"));
        let bytes = fs::read(&path).unwrap();
        let got = jayt_core::detect(&bytes).unwrap_or_else(|e| panic!("{rel}: {e}"));
        assert_eq!(got.format, want, "{rel}");
        assert_eq!(got.size, bytes.len(), "{rel}");
        assert!(got.notes.is_empty(), "{rel}: {:?}", got.notes);
        // the expected `info` facts name the layout where the format has more than one
        let info = read_json(&path.with_file_name(format!("{}.info.json", stem(&path))));
        match want {
            "ftx1_rt" => assert_eq!(Some(got.layout.as_str()), info["layout"].as_str(), "{rel}"),
            "ftx1_sd" => assert_eq!(Some(got.layout.as_str()), info["kind"].as_str(), "{rel}"),
            _ => {}
        }
        if want == "ftx1_rt" || want == "ft3185_rt" {
            assert_eq!(
                got.image_state.as_deref(),
                info["image_state"].as_str(),
                "{rel}"
            );
        }
    }
}

/// Fatal rules that end `check` *inside* a file that detection has already identified (the frame run of a clone
/// stream, the NRBF stream): they need a structural parse, which belongs to the format modules, not to detect.
const PARSE_PHASE_RULES: &[&str] = &["adms_parse", "adms_declared_length", "ft3185_wire_parse"];

#[test]
fn mutants_are_identified_unless_a_fatal_rule_fires() {
    // Identity is what a fatal check rule tests (check.json): a non-fatal finding never makes a file unknown.
    let spec = jayt_core::spec::spec().unwrap();
    let mutants = byte_fixtures("check");
    assert!(mutants.len() >= 50, "only {} mutants", mutants.len());
    let (mut accepted, mut refused) = (0, 0);
    for (rel, path) in mutants {
        let bytes = fs::read(&path).unwrap();
        let outcome = catch_unwind(|| jayt_core::detect(&bytes))
            .unwrap_or_else(|_| panic!("{rel}: detect panicked"));
        let findings = read_json(&path.with_file_name(format!("{}.findings.json", stem(&path))));
        let fatal = findings["findings"].as_array().unwrap().iter().any(|f| {
            let rule = f["rule"].as_str().unwrap();
            let fatal = spec
                .check_rule(rule)
                .unwrap_or_else(|| panic!("{rel}: unknown rule {rule}"))
                .fatal;
            fatal && !PARSE_PHASE_RULES.contains(&rule)
        });
        match (fatal, outcome) {
            (false, Ok(d)) => {
                accepted += 1;
                assert_eq!(
                    Some(d.format.as_str()),
                    findings["format"].as_str(),
                    "{rel}"
                );
            }
            (false, Err(e)) => panic!("{rel}: no fatal finding, but detect refused it: {e}"),
            (true, Err(e)) => {
                refused += 1;
                assert!(
                    matches!(e, jayt_core::Error::UnknownFormat(_)),
                    "{rel}: {e}"
                );
            }
            (true, Ok(d)) => panic!(
                "{rel}: a fatal rule fires, but detect identified {}",
                d.format
            ),
        }
    }
    assert!(
        accepted > 0 && refused > 0,
        "accepted {accepted}, refused {refused}"
    );
}

#[test]
fn truncating_any_fixture_never_panics() {
    for (rel, path) in byte_fixtures("files") {
        let bytes = fs::read(&path).unwrap();
        for cut in [0, 1, 7, bytes.len() / 2, bytes.len().saturating_sub(1)] {
            let part = &bytes[..cut.min(bytes.len())];
            catch_unwind(|| {
                let _ = jayt_core::detect(part);
            })
            .unwrap_or_else(|_| panic!("{rel}: detect panicked at {cut} bytes"));
        }
    }
}
