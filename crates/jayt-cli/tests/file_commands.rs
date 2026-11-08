//! CLI end to end (SPEC R22 integration tier) for the file commands of R11: `info`, `dump`, `diff` over the
//! conformance fixtures.
#![cfg(feature = "integration")]

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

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

/// The data file of a fixture stem (the file next to `<stem>.json` that is not a JSON companion).
fn fixture(stem: &str) -> String {
    let dir = conformance().join("files");
    for e in std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()) {
        let name = e.file_name().unwrap().to_string_lossy().into_owned();
        if name.starts_with(&format!("{stem}.")) && !name.ends_with(".json") {
            return e.to_str().unwrap().to_owned();
        }
    }
    panic!("no fixture {stem}");
}

fn info_stems() -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(conformance().join("files"))
        .unwrap()
        .filter_map(|e| {
            let n = e.unwrap().file_name().to_string_lossy().into_owned();
            n.strip_suffix(".info.json").map(str::to_owned)
        })
        .collect();
    v.sort();
    v
}

#[test]
fn info_equals_the_expected_info_of_every_fixture() {
    let stems = info_stems();
    assert_eq!(stems.len(), 49);
    for stem in &stems {
        let f = fixture(stem);
        let expected: Value = serde_json::from_slice(
            &std::fs::read(conformance().join(format!("files/{stem}.info.json"))).unwrap(),
        )
        .unwrap();
        let (code, out, err) = jayt(&["--json", "info", &f]);
        assert_eq!(code, 0, "{stem}: {err}");
        let got: Value = serde_json::from_str(out.trim()).unwrap();
        assert_eq!(got, expected, "{stem}");
        // the text form names every top-level fact
        let (code, text, _) = jayt(&["info", &f]);
        assert_eq!(code, 0, "{stem}");
        for k in expected.as_object().unwrap().keys() {
            assert!(
                text.contains(&format!("{k}: ")),
                "{stem}: {k} missing\n{text}"
            );
        }
    }
}

#[test]
fn info_of_an_unrecognised_file_fails() {
    let (code, out, err) = jayt(&["info", "/no/such/file"]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.contains("/no/such/file"), "{err}");
}

#[test]
fn dump_hex_of_regions_of_every_format() {
    for (stem, region, size) in [
        ("synthetic_ftx1_adms_basic", "ftx1_adms.prefix", 541usize),
        ("synthetic_ftx1_adms_basic", "ftx1_image.model_select", 8),
        ("synthetic_ftx1_rt_basic_new", "ftx1_rt.header", 94),
        ("synthetic_ftx1_rt_basic_new", "ftx1_image.home", 445),
        ("synthetic_ftx1_sd_memlist_basic", "ftx1_sd.banner", 576),
        ("synthetic_ftx1_sd_memlist_basic", "ftx1_sd_body.header", 16),
        ("synthetic_ft3185_image_basic", "ft3185_image.header", 0),
        ("synthetic_ft3185_rt_basic", "ft3185_rt.header", 94),
    ] {
        let f = fixture(stem);
        let (code, out, err) = jayt(&["dump", &f, region]);
        assert_eq!(code, 0, "{stem} {region}: {err}");
        let mut lines = out.lines();
        let head = lines.next().unwrap();
        assert!(head.starts_with(region), "{head}");
        let rows: Vec<&str> = lines.collect();
        if size > 0 {
            assert!(head.contains(&format!("{size} bytes")), "{head}");
            assert_eq!(rows.len(), size.div_ceil(16), "{stem} {region}");
            assert!(rows[0].contains("  |"), "{}", rows[0]);
        }
        // --hex is the default
        let (c2, o2, _) = jayt(&["dump", &f, region, "--hex"]);
        assert_eq!((c2, &o2), (0, &out));
        // --json: the bytes as one hex string
        let (c3, o3, _) = jayt(&["--json", "dump", &f, region]);
        assert_eq!(c3, 0);
        let j: Value = serde_json::from_str(o3.trim()).unwrap();
        assert_eq!(j["region"], region);
        if size > 0 {
            assert_eq!(j["hex"].as_str().unwrap().len(), size * 2);
        }
    }
}

#[test]
fn dump_offsets_match_the_file_bytes() {
    // the first rows of `ftx1_adms.prefix` are the first bytes of the file
    let f = fixture("synthetic_ftx1_adms_basic");
    let bytes = std::fs::read(&f).unwrap();
    let (_, out, _) = jayt(&["dump", &f, "ftx1_adms.prefix"]);
    let row = out.lines().nth(1).unwrap();
    assert!(row.starts_with("00000000  "), "{row}");
    let first: Vec<String> = bytes[..16].iter().map(|b| format!("{b:02x}")).collect();
    assert!(row.contains(&first.join(" ")), "{row}");
    // an embedded image region is addressed by its file offset
    let (_, out, _) = jayt(&["dump", &f, "ftx1_image.model_select"]);
    let off = usize::from_str_radix(
        out.lines()
            .nth(1)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap(),
        16,
    )
    .unwrap();
    assert_eq!(off, 541 + 265);
    let (_, j, _) = jayt(&["--json", "dump", &f, "ftx1_image.model_select"]);
    let j: Value = serde_json::from_str(j.trim()).unwrap();
    let want: String = bytes[off..off + 8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(j["hex"], want);
}

#[test]
fn dump_by_name_and_short_key() {
    let f = fixture("synthetic_ftx1_adms_basic");
    let (_, by_key, _) = jayt(&["--json", "dump", &f, "ftx1_image.home"]);
    let (c, by_short, _) = jayt(&["--json", "dump", &f, "home"]);
    assert_eq!((c, &by_short), (0, &by_key));
    let (c, by_name, _) = jayt(&["--json", "dump", &f, "HOME channels"]);
    assert_eq!((c, &by_name), (0, &by_key));
}

#[test]
fn dump_decoded_gives_the_fields_as_json() {
    let f = fixture("synthetic_ftx1_adms_basic");
    let (code, out, err) = jayt(&["dump", &f, "ftx1_image.home", "--decoded"]);
    assert_eq!(code, 0, "{err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    let homes = v.as_array().unwrap();
    assert_eq!(homes.len(), 5);
    // the decoded HOME channels are the ones of the expected document
    let doc: Value = serde_json::from_slice(
        &std::fs::read(conformance().join("files/synthetic_ftx1_adms_basic.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(homes[0]["freq_hz"], doc["home"][0]["freq_hz"]);
    // a grouping region gives an object of its sub-regions
    let (code, out, _) = jayt(&["dump", &f, "ftx1_image.status_new", "--decoded"]);
    assert_eq!(code, 0);
    let v: Value = serde_json::from_str(&out).unwrap();
    assert!(v.get("ftx1_image.status_head_new").is_some(), "{v}");
    // a region without decoded structure says so
    let (code, out, err) = jayt(&["dump", &f, "ftx1_image.mgmt", "--decoded"]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.contains("use --hex"), "{err}");
    // --hex and --decoded exclude each other (usage error)
    let (code, _, _) = jayt(&["dump", &f, "home", "--hex", "--decoded"]);
    assert_eq!(code, 2);
}

#[test]
fn dump_unknown_region_lists_the_keys() {
    let f = fixture("synthetic_ft3185_image_basic");
    let (code, out, err) = jayt(&["dump", &f, "no_such_region"]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.contains("unknown region"), "{err}");
    assert!(err.contains("ft3185_image.header"), "{err}");
}

#[test]
fn diff_of_a_file_with_itself_is_empty() {
    for stem in info_stems() {
        let f = fixture(&stem);
        let (code, out, err) = jayt(&["diff", &f, &f]);
        assert_eq!(code, 0, "{stem}: {out}{err}");
        assert_eq!(out.trim(), "no differences", "{stem}");
        let (code, out, _) = jayt(&["--json", "diff", &f, &f]);
        assert_eq!(code, 0);
        let j: Value = serde_json::from_str(out.trim()).unwrap();
        assert_eq!(j["differs"], false);
        assert_eq!(j["named"].as_array().unwrap().len(), 0);
        assert_eq!(j["ranges"].as_array().unwrap().len(), 0);
    }
}

#[test]
fn diff_basic_against_values_names_the_changed_channel_fields() {
    for (a, b) in [
        ("synthetic_ftx1_adms_basic", "synthetic_ftx1_adms_values"),
        (
            "synthetic_ft3185_image_basic",
            "synthetic_ft3185_image_values",
        ),
        ("synthetic_ft3185_rt_basic", "synthetic_ft3185_rt_values"),
        (
            "synthetic_ftx1_sd_memlist_basic",
            "synthetic_ftx1_sd_memlist_values",
        ),
    ] {
        let (fa, fb) = (fixture(a), fixture(b));
        let (code, out, err) = jayt(&["diff", &fa, &fb]);
        assert_eq!(code, 1, "{a}: {err}");
        let first = out.lines().next().unwrap();
        assert!(first.contains(": ") && first.contains(" -> "), "{first}");
        // the named differences are the expected documents' differences
        let (code, js, _) = jayt(&["--json", "diff", &fa, &fb]);
        assert_eq!(code, 1);
        let j: Value = serde_json::from_str(js.trim()).unwrap();
        assert_eq!(j["differs"], true);
        let named = j["named"].as_array().unwrap();
        assert!(!named.is_empty());
        // channels come first
        assert!(
            named[0]["path"].as_str().unwrap().starts_with("channels["),
            "{a}: {}",
            named[0]["path"]
        );
        // diff is symmetric in what it names
        let (code, rev, _) = jayt(&["--json", "diff", &fb, &fa]);
        assert_eq!(code, 1);
        let r: Value = serde_json::from_str(rev.trim()).unwrap();
        assert_eq!(r["named"].as_array().unwrap().len(), named.len(), "{a}");
    }
}

#[test]
fn diff_names_a_known_value_change() {
    let (a, b) = (
        fixture("synthetic_ft3185_image_basic"),
        fixture("synthetic_ft3185_image_values"),
    );
    let (_, out, _) = jayt(&["--json", "diff", &a, &b]);
    let j: Value = serde_json::from_str(out.trim()).unwrap();
    let docs = |s: &str| -> Value {
        serde_json::from_slice(
            &std::fs::read(conformance().join(format!("files/{s}.json"))).unwrap(),
        )
        .unwrap()
    };
    let (da, db) = (
        docs("synthetic_ft3185_image_basic"),
        docs("synthetic_ft3185_image_values"),
    );
    let hit = j["named"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["path"] == "channels[slot=0].freq_hz")
        .expect("slot 0 frequency named");
    assert_eq!(hit["old"], da["channels"][0]["freq_hz"]);
    assert_eq!(hit["new"], db["channels"][0]["freq_hz"]);
}

#[test]
fn diff_names_changed_unknown_bytes_and_leaves_no_range() {
    // flip one reserved header byte of an FT-3185 image: an `unknown_hex` named difference explains it
    let a = fixture("synthetic_ft3185_image_basic");
    let mut bytes = std::fs::read(&a).unwrap();
    bytes[7] ^= 0x55;
    let dir = std::env::temp_dir().join(format!("jayt-diff-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let b = dir.join("changed.bin");
    std::fs::write(&b, &bytes).unwrap();
    let (code, out, err) = jayt(&["diff", &a, b.to_str().unwrap()]);
    assert_eq!(code, 1, "{err}");
    // the unknown_hex entry of the document names it; no byte range is left over
    assert!(
        out.contains("unknown_hex[name=image:header-reserved"),
        "{out}"
    );
    assert!(!out.contains("bytes 0x"), "{out}");
    let (_, js, _) = jayt(&["--json", "diff", &a, b.to_str().unwrap()]);
    let j: Value = serde_json::from_str(js.trim()).unwrap();
    assert_eq!(j["ranges"].as_array().unwrap().len(), 0);
}

#[test]
fn diff_across_radios_is_an_error() {
    let (a, b) = (
        fixture("synthetic_ftx1_adms_basic"),
        fixture("synthetic_ft3185_image_basic"),
    );
    let (code, out, err) = jayt(&["diff", &a, &b]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(err.contains("different radios"), "{err}");
    let (code, _, err) = jayt(&["diff", &a, "/no/such/file"]);
    assert_eq!(code, 1);
    assert!(err.contains("/no/such/file"), "{err}");
}

/// Every data fixture of `conformance/files`.
fn data_files() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(conformance().join("files"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x != "json"))
        .collect();
    v.sort();
    v
}

#[test]
fn yaml_export_of_every_fixture_describes_the_same_document_and_imports_back_byte_identical() {
    let dir = std::env::temp_dir().join(format!("jayt-yaml-it-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let files = data_files();
    assert_eq!(files.len(), 49);
    for p in files {
        let f = p.to_str().unwrap();
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        // an RT Systems file does not store its country; the fixtures were converted with 4 (UK) or 1 (USA)
        let country = if name.contains("country_us") {
            "1"
        } else {
            "4"
        };
        for lossless in [false, true] {
            let mut base = vec!["export", f, "--country", country];
            if lossless {
                base.push("--lossless");
            }
            let (code, json_text, err) = jayt(&base);
            assert_eq!(code, 0, "{name}: {err}");
            base.extend(["--format", "yaml"]);
            let (code, yaml_text, err) = jayt(&base);
            assert_eq!(code, 0, "{name}: {err}");
            assert!(!yaml_text.starts_with('{'), "{name}");
            let from_json: Value = serde_json::from_str(&json_text).unwrap();
            let from_yaml = jayt_core::yaml::document_from_yaml(&yaml_text).unwrap();
            assert_eq!(from_yaml, from_json, "{name} lossless={lossless}");
            if lossless {
                let doc = dir.join(format!("{name}.doc"));
                std::fs::write(&doc, &yaml_text).unwrap();
                let rebuilt = dir.join(format!("{name}.rebuilt"));
                let (code, _, err) = jayt(&[
                    "import",
                    doc.to_str().unwrap(),
                    "-o",
                    rebuilt.to_str().unwrap(),
                    "--force",
                ]);
                assert_eq!(code, 0, "{name}: {err}");
                assert!(
                    std::fs::read(&rebuilt).unwrap() == std::fs::read(&p).unwrap(),
                    "{name}: import of the YAML document differs"
                );
                // (--force: some fixtures hold values the check refuses on purpose); check reads the document by content
                let (code, _, err) = jayt(&["check", doc.to_str().unwrap()]);
                assert!(code == 0 || code == 1, "{name}: {err}");
                assert!(!err.contains("not a recognised"), "{name}: {err}");
            }
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}
