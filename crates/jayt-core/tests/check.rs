//! Conformance of `check` (SPEC R10, R22 integration tier): every mutant of `conformance/check/` must produce the
//! findings of its `.findings.json` (code, severity, rule, offset, region, path; the message is not compared), and
//! the valid fixtures of `conformance/files/` must produce none of the error findings.
#![cfg(feature = "integration")]

use std::fs;
use std::path::{Path, PathBuf};

use jayt_core::{check_report, Finding, Severity};
use serde_json::Value;

fn conformance_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance")
}

type Key = (String, String, String, Option<u64>, String, Option<String>);

fn key_of_expected(f: &Value) -> Key {
    (
        f["code"].as_str().unwrap().to_owned(),
        f["severity"].as_str().unwrap().to_owned(),
        f["rule"].as_str().unwrap().to_owned(),
        f["offset"].as_u64(),
        f["region"].as_str().unwrap().to_owned(),
        f.get("path").and_then(Value::as_str).map(str::to_owned),
    )
}

fn key_of_found(f: &Finding) -> Key {
    (
        f.code.clone(),
        match f.severity {
            Severity::Error => "error".into(),
            Severity::Warning => "warning".into(),
        },
        f.rule.clone(),
        f.offset.map(|o| o as u64),
        f.region.clone(),
        f.path.clone(),
    )
}

/// The mutant next to a findings file (any extension but `.json` for the stem).
fn mutant_of(findings: &Path) -> PathBuf {
    let stem = findings
        .file_name()
        .unwrap()
        .to_string_lossy()
        .trim_end_matches(".findings.json")
        .to_owned();
    fs::read_dir(findings.parent().unwrap())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .find(|p| {
            let n = p.file_name().unwrap().to_string_lossy().into_owned();
            n.starts_with(&format!("{stem}.")) && !n.ends_with(".findings.json")
        })
        .unwrap_or_else(|| panic!("no mutant for {}", findings.display()))
}

#[test]
fn every_check_case_reports_exactly_its_expected_findings() {
    let dir = conformance_dir().join("check");
    let mut cases: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().ends_with(".findings.json"))
        .collect();
    cases.sort();
    assert!(cases.len() >= 81, "{} cases", cases.len());
    let mut failures = Vec::new();
    for case in &cases {
        let expected: Value = serde_json::from_slice(&fs::read(case).unwrap()).unwrap();
        let mutant = fs::read(mutant_of(case)).unwrap();
        let name = expected["case"].as_str().unwrap();
        let rep = match check_report(&mutant) {
            Ok(r) => r,
            Err(e) => {
                failures.push(format!("{name}: check failed: {e}"));
                continue;
            }
        };
        let want: Vec<Key> = expected["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(key_of_expected)
            .collect();
        let got: Vec<Key> = rep.findings.iter().map(key_of_found).collect();
        if want != got {
            failures.push(format!("{name}:\n  want {want:?}\n  got  {got:?}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases differ:\n{}",
        failures.len(),
        cases.len(),
        failures
            .iter()
            .take(25)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn valid_fixtures_have_no_error_findings() {
    let dir = conformance_dir().join("files");
    let mut bad = Vec::new();
    let mut n = 0;
    for e in fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()) {
        let p = e.path();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        if name.ends_with(".json") || name.starts_with('.') {
            continue;
        }
        // cases that carry values or bits the spec reports on purpose
        if name.contains("unknown_bits")
            || name.contains("_values")
            || name.contains("settings_raw")
        {
            continue;
        }
        // SPEC GAP, reported to the owner: a File > New document has the program versions `read_from` and `save`
        // 0.0.0, but `ft3185_rt_program_versions.params.zero_allowed` lists only `send_to`
        if name.contains("ft3185_rt_new") {
            continue;
        }
        let bytes = fs::read(&p).unwrap();
        n += 1;
        match check_report(&bytes) {
            Ok(r) => {
                for f in r.findings.iter().filter(|f| f.severity == Severity::Error) {
                    bad.push(format!(
                        "{name}: {} {} at {:?} in {}",
                        f.rule, f.message, f.offset, f.region
                    ));
                }
            }
            Err(e) => bad.push(format!("{name}: {e}")),
        }
    }
    assert!(n > 20, "only {n} fixtures");
    assert!(
        bad.is_empty(),
        "{} problems:\n{}",
        bad.len(),
        bad.iter().take(25).cloned().collect::<Vec<_>>().join("\n")
    );
}
