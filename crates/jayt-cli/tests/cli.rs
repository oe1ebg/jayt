//! CLI end to end (SPEC R22 integration tier): the built `jayt` binary against the conformance fixtures.
#![cfg(feature = "integration")]

use std::path::{Path, PathBuf};
use std::process::Command;

fn conformance() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance")
}

fn jayt(args: &[&str]) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_jayt"))
        .args(args)
        .output()
        .expect("run jayt");
    (
        o.status.code().expect("exit code"),
        String::from_utf8(o.stdout).unwrap(),
        String::from_utf8(o.stderr).unwrap(),
    )
}

#[test]
fn check_every_case_exits_as_its_findings_say() {
    // every mutant of conformance/check: exit 1 when an expected finding is an error, 0 when only warnings or none;
    // `--strict` fails on any finding; the JSON findings carry the expected rules in order
    let dir = conformance().join("check");
    let mut n = 0;
    for e in std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()) {
        let name = e.file_name().unwrap().to_string_lossy().into_owned();
        let Some(stem) = name.strip_suffix(".findings.json") else {
            continue;
        };
        let expected: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&e).unwrap()).unwrap();
        let mutant = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .find(|p| {
                let n = p.file_name().unwrap().to_string_lossy().into_owned();
                n.starts_with(&format!("{stem}.")) && !n.ends_with(".findings.json")
            })
            .unwrap();
        let findings = expected["findings"].as_array().unwrap();
        let errors = findings.iter().any(|f| f["severity"] == "error");
        let m = mutant.to_str().unwrap();
        let (code, out, err) = jayt(&["--json", "check", m]);
        assert_eq!(code, i32::from(errors), "{stem}: {err}");
        let got: serde_json::Value = serde_json::from_str(out.trim()).unwrap();
        let rules = |v: &serde_json::Value| -> Vec<String> {
            v.as_array()
                .unwrap()
                .iter()
                .map(|f| f["rule"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(
            rules(&got["findings"]),
            rules(&expected["findings"]),
            "{stem}"
        );
        let (strict, _, _) = jayt(&["check", "--strict", m]);
        assert_eq!(strict, i32::from(!findings.is_empty()), "{stem} --strict");
        n += 1;
    }
    assert!(n >= 80, "{n} cases");
}

#[test]
fn check_the_valid_fixtures_in_one_call() {
    let f = conformance().join("files/synthetic_ftx1_adms_basic.FTX-1");
    let (code, out, err) = jayt(&["check", f.to_str().unwrap()]);
    assert_eq!(code, 0, "{out}{err}");
    assert!(out.contains(": ok"), "{out}");
}

#[test]
fn detect_every_fixture_in_one_call() {
    let dir = conformance().join("files");
    let mut files: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e != "json"))
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    files.sort();
    assert!(files.len() >= 40);
    let mut args = vec!["detect", "--json"];
    args.extend(files.iter().map(String::as_str));
    let (code, out, err) = jayt(&args);
    assert_eq!(code, 0, "{err}");
    let lines: Vec<serde_json::Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), files.len());
    for (line, file) in lines.iter().zip(&files) {
        let stem = Path::new(file)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let want = std::fs::read_to_string(dir.join(format!("{stem}.json"))).unwrap();
        let want: serde_json::Value = serde_json::from_str(&want).unwrap();
        assert_eq!(line["format"], want["source"]["format"], "{file}");
    }
}

#[test]
fn detect_text_output_and_exit_codes() {
    let f = conformance().join("files/synthetic_ft3185_wire_basic.bin");
    let (code, out, _) = jayt(&["detect", f.to_str().unwrap()]);
    assert_eq!(code, 0);
    assert!(
        out.contains("ft3185_wire (FT-3185), layout read_stream"),
        "{out}"
    );
    // a truncated mutant is refused with exit code 1
    let m = conformance().join("check/ft3185_image_truncated.bin");
    let (code, _, err) = jayt(&["detect", m.to_str().unwrap()]);
    assert_eq!(code, 1);
    assert!(err.contains("not a recognised file"), "{err}");
}

#[test]
fn the_mcp_write_tier_needs_an_existing_backup_directory() {
    let (code, _, err) = jayt(&["mcp", "--allow-write", "--backup-dir", "/no/such/jayt-dir"]);
    assert_eq!(code, 2);
    assert!(err.contains("--backup-dir"), "{err}");
}

#[test]
fn export_every_sd_fixture_equals_its_expected_document() {
    let dir = conformance().join("files");
    let mut n = 0;
    for e in std::fs::read_dir(&dir).unwrap() {
        let p = e.unwrap().path();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        if !(name.starts_with("synthetic_ftx1_sd_") && name.ends_with(".dat")) {
            continue;
        }
        let stem = name.trim_end_matches(".dat");
        let file = p.to_str().unwrap();
        for (args, suffix) in [
            (vec!["export", file], ".json"),
            (vec!["export", "--lossless", file], ".lossless.json"),
        ] {
            let (code, out, err) = jayt(&args);
            assert_eq!(code, 0, "{name}: {err}");
            let want = std::fs::read(dir.join(format!("{stem}{suffix}"))).unwrap();
            let want: serde_json::Value = serde_json::from_slice(&want).unwrap();
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&out).unwrap(),
                want,
                "{name} {args:?}"
            );
        }
        n += 1;
    }
    assert_eq!(n, 11);
}

/// `jayt export` of every FT-3185 fixture prints the expected plain document, and `--lossless` the lossless one.
#[test]
fn export_every_ft3185_fixture_matches_the_expected_documents() {
    let dir = conformance().join("files");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            let n = p.file_name().unwrap().to_string_lossy().into_owned();
            n.starts_with("synthetic_ft3185_") && !n.ends_with(".json")
        })
        .collect();
    files.sort();
    assert_eq!(files.len(), 12);
    for f in files {
        let stem = f.file_stem().unwrap().to_string_lossy().into_owned();
        for (flag, suffix) in [(None, ".json"), (Some("--lossless"), ".lossless.json")] {
            let mut args = vec!["export"];
            args.extend(flag);
            args.push(f.to_str().unwrap());
            let (code, out, err) = jayt(&args);
            assert_eq!(code, 0, "{stem}: {err}");
            let got: serde_json::Value = serde_json::from_str(&out).unwrap();
            let want = std::fs::read_to_string(dir.join(format!("{stem}{suffix}"))).unwrap();
            let want: serde_json::Value = serde_json::from_str(&want).unwrap();
            assert_eq!(got, want, "{stem} {flag:?}");
        }
    }
}

/// The fixtures converted with a named RadioCountry agree when `jayt export --country` names it (by name or number).
#[test]
fn export_with_a_named_country_matches_the_expected_documents() {
    let dir = conformance().join("files");
    for (file, country, stem) in [
        (
            "synthetic_ftx1_adms_country_uk.FTX-1",
            "UK",
            "synthetic_ftx1_adms_country_uk",
        ),
        (
            "synthetic_ftx1_rt_country_us.FTX1",
            "us",
            "synthetic_ftx1_rt_country_us",
        ),
        (
            "synthetic_ftx1_rt_country_us.FTX1",
            "1",
            "synthetic_ftx1_rt_country_us",
        ),
    ] {
        let f = dir.join(file);
        for (flag, suffix) in [(None, ".json"), (Some("--lossless"), ".lossless.json")] {
            let mut args = vec!["export", "--country", country];
            args.extend(flag);
            args.push(f.to_str().unwrap());
            let (code, out, err) = jayt(&args);
            assert_eq!(code, 0, "{file}: {err}");
            let got: serde_json::Value = serde_json::from_str(&out).unwrap();
            let want = std::fs::read_to_string(dir.join(format!("{stem}{suffix}"))).unwrap();
            let want: serde_json::Value = serde_json::from_str(&want).unwrap();
            assert_eq!(got, want, "{file} --country {country} {flag:?}");
        }
    }
    let (code, _, err) = jayt(&[
        "export",
        "--country",
        "Atlantis",
        dir.join("synthetic_ftx1_rt_basic_new.FTX1")
            .to_str()
            .unwrap(),
    ]);
    assert_eq!(code, 2);
    assert!(err.contains("unknown RadioCountry"), "{err}");
}

#[test]
fn import_rebuilds_every_adms19_fixture_from_both_documents() {
    let dir = conformance().join("files");
    let tmp = std::env::temp_dir().join(format!("jayt-cli-import-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let mut n = 0;
    for p in std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()) {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        if !(name.starts_with("synthetic_ftx1_adms_") && name.ends_with(".FTX-1")) {
            continue;
        }
        let f = p.to_str().unwrap();
        let original = std::fs::read(&p).unwrap();
        // (lossless document, plain document with the file as template, plain document alone)
        for (lossless, template) in [(true, false), (false, true), (false, false)] {
            let doc = tmp.join("doc.json");
            let mut args = vec!["export", f, "-o", doc.to_str().unwrap()];
            if lossless {
                args.push("--lossless");
            }
            let (code, _, err) = jayt(&args);
            assert_eq!(code, 0, "{name}: {err}");
            let out = tmp.join("out.FTX-1");
            let mut args = vec!["import", doc.to_str().unwrap(), "-o", out.to_str().unwrap()];
            if template {
                args.extend(["--template", f]);
            }
            // a fixture whose own check has errors (unknown bits) is written only with --force: the gate of R10
            let has_errors = jayt(&["check", f]).0 == 1;
            if has_errors {
                let (code, _, err) = jayt(&args);
                assert_eq!(code, 1, "{name}: {err}");
                args.push("--force");
            }
            let (code, _, err) = jayt(&args);
            assert_eq!(code, 0, "{name} {lossless} {template}: {err}");
            assert_eq!(
                std::fs::read(&out).unwrap(),
                original,
                "{name} {lossless} {template}"
            );
        }
        n += 1;
    }
    assert_eq!(n, 9);
}

/// The messages of the findings `jayt check --json` reports for a file.
fn finding_texts(file: &str) -> std::collections::BTreeSet<String> {
    let (_, out, err) = jayt(&["check", "--json", file]);
    let v: serde_json::Value =
        serde_json::from_str(out.trim()).unwrap_or_else(|e| panic!("{file}: {e}: {out} {err}"));
    v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| format!("{} {}", f["rule"], f["message"]))
        .collect()
}

#[test]
fn a_channel_deleted_from_an_exported_document_leaves_no_trace_in_the_imported_file() {
    // rule derived_bitmaps_follow_slots: export, drop the first and the last channel, import with the file as template
    let dir = conformance().join("files");
    let tmp = std::env::temp_dir().join(format!("jayt-cli-delete-{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    let mut done = 0;
    for p in std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()) {
        if p.extension().is_none_or(|e| e == "json") {
            continue;
        }
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let f = p.to_str().unwrap();
        let doc_path = tmp.join("doc.json");
        let (code, _, err) = jayt(&["export", "--lossless", f, "-o", doc_path.to_str().unwrap()]);
        assert_eq!(code, 0, "{name}: {err}");
        let doc: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&doc_path).unwrap()).unwrap();
        let Some(list) = doc["channels"].as_array().filter(|a| !a.is_empty()) else {
            continue;
        };
        let baseline = finding_texts(f);
        let slots: Vec<i64> = list.iter().map(|e| e["slot"].as_i64().unwrap()).collect();
        for gone in [slots[0], *slots.last().unwrap()] {
            let mut d = doc.clone();
            d["channels"]
                .as_array_mut()
                .unwrap()
                .retain(|e| e["slot"] != gone);
            std::fs::write(&doc_path, serde_json::to_vec(&d).unwrap()).unwrap();
            let out = tmp.join(format!("out-{name}"));
            let _ = std::fs::remove_file(&out);
            let mut args = vec![
                "import",
                doc_path.to_str().unwrap(),
                "-o",
                out.to_str().unwrap(),
                "--template",
                f,
            ];
            // a fixture whose own check has errors (unknown bits) is written only with --force: the gate of R10
            if jayt(&["check", f]).0 == 1 {
                args.push("--force");
            }
            let (code, _, err) = jayt(&args);
            assert_eq!(code, 0, "{name} slot {gone}: {err}");
            let now = finding_texts(out.to_str().unwrap());
            assert!(
                now.is_subset(&baseline),
                "{name} slot {gone}: {:?}",
                now.difference(&baseline).collect::<Vec<_>>()
            );
            // the channel is gone from the file, the others are not
            let again = tmp.join("again.json");
            let (code, _, err) = jayt(&[
                "export",
                "--lossless",
                out.to_str().unwrap(),
                "-o",
                again.to_str().unwrap(),
            ]);
            assert_eq!(code, 0, "{name}: {err}");
            let back: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&again).unwrap()).unwrap();
            let left: Vec<i64> = back["channels"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| e["slot"].as_i64().unwrap())
                .collect();
            let expect: Vec<i64> = slots.iter().copied().filter(|s| *s != gone).collect();
            assert_eq!(left, expect, "{name} slot {gone}");
            done += 1;
        }
    }
    assert!(done >= 50, "{done}");
}
