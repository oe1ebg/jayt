//! Integration tier (SPEC R22): builds without a template (rule `template_free`, R9). The documents of the FTX-1
//! ADMS-19 fixtures are converted to the FT-3185 without a template and built as image, clone stream and RT file; the
//! files pass the check without errors, export to documents whose settings are the spec defaults of the region, and
//! carry the notes of what was defaulted. A channels-only document builds an ADMS-19 file, a bare image and a MEM LIST
//! file; the FTX-1 RT and MENU files are refused with the reason; a missing region is a clear error.
//! Run with `cargo test -p jayt-core --features integration`.
#![cfg(feature = "integration")]

use std::fs;
use std::path::{Path, PathBuf};

use jayt_core::convert::convert;
use jayt_core::spec::spec;
use jayt_core::{Error, ExportMode, ExportOptions, ImportOptions};
use serde_json::{json, Value};

fn adms_fixtures() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/files");
    let mut v: Vec<PathBuf> = fs::read_dir(dir)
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

fn export(bytes: &[u8], mode: ExportMode) -> Value {
    jayt_core::parse(bytes)
        .unwrap()
        .export(ExportOptions {
            mode,
            country: None,
        })
        .unwrap()
}

fn build(doc: &Value, to: &str, region: Option<&str>) -> jayt_core::Result<(Vec<u8>, Vec<String>)> {
    jayt_core::import_with_notes(
        doc,
        ImportOptions {
            to: Some(to.into()),
            template: None,
            country: None,
            region: region.map(str::to_owned),
        },
    )
}

/// The defaults the menu dictionary names for `region`, as (document path below `settings`, value).
fn expected_settings(region: &str) -> Vec<(String, Value)> {
    let menu = &spec().unwrap().menu_ft3185;
    let mut out = Vec::new();
    for list in ["items", "other_items"] {
        for it in menu[list].as_array().unwrap() {
            let Some(dk) = it["doc_key"]
                .as_str()
                .filter(|d| d.starts_with("settings."))
            else {
                continue;
            };
            if it["kind"] != "value" || it["value"]["type"] == "text_list" {
                continue;
            }
            let v = if let Some(d) = it.get("default_doc") {
                d.clone()
            } else if let Some(by_region) = it["default_by_region"].as_object() {
                match by_region.get(region) {
                    Some(t) => t.clone(),
                    None => continue,
                }
            } else if it["value"]["type"] == "int" {
                json!(it["default"].as_str().unwrap().parse::<i64>().unwrap())
            } else {
                it["default"].clone()
            };
            out.push((dk["settings.".len()..].to_owned(), v));
        }
    }
    out
}

fn at<'a>(doc: &'a Value, path: &str) -> &'a Value {
    path.split('.').fold(doc, |d, k| &d[k])
}

#[test]
fn the_adms_fixtures_convert_and_build_the_three_ft3185_formats_without_a_template() {
    let fixtures = adms_fixtures();
    assert_eq!(fixtures.len(), 9);
    for p in fixtures {
        let bytes = fs::read(&p).unwrap();
        let doc = export(&bytes, ExportMode::Plain);
        let converted = convert(&doc, "FT-3185", None).unwrap();
        let listed = converted.fragment["channels"].as_array().unwrap().len()
            + converted.fragment["pms"].as_array().map_or(0, Vec::len);
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        for region in ["USA", "Asia", "Europe"] {
            for to in ["ft3185_image", "ft3185_wire", "ft3185_rt"] {
                let (file, notes) = build(&converted.fragment, to, Some(region))
                    .unwrap_or_else(|e| panic!("{name} {to} {region}: {e}"));
                let report = jayt_core::check_report(&file).unwrap();
                assert_eq!(
                    report.errors(),
                    0,
                    "{name} {to} {region}: {:?}",
                    report.findings
                );
                // what was defaulted is said
                for needle in [
                    &format!("taken for {region}"),
                    "settings not in the document were set to the factory defaults",
                    "settings without a documented default are zero: dt_mem",
                    "undecoded ranges that hold one constant",
                    "zero placeholders (not a calibrated radio)",
                    "VFO, PMG, weather names",
                ] {
                    assert!(
                        notes.iter().any(|n| n.contains(needle)),
                        "{name} {to}: {needle}: {notes:?}"
                    );
                }
                // the file holds the converted channels and the defaults of the region
                let back = export(&file, ExportMode::Plain);
                let got = back["channels"].as_array().map_or(0, Vec::len)
                    + back["pms"].as_array().map_or(0, Vec::len);
                assert_eq!(got, listed, "{name} {to} {region}: listed slots");
                for (path, want) in expected_settings(region) {
                    // the ARTS flag is a setting of the RT document only; the image has no such flag
                    if path == "other.arts_enable" && to != "ft3185_rt" {
                        assert!(back["settings"]["other"].get("arts_enable").is_none());
                        continue;
                    }
                    if path == "function_list" {
                        for (k, v) in want.as_object().unwrap() {
                            assert_eq!(
                                &back["settings"]["function_list"][k], v,
                                "{name} {to} {region}"
                            );
                        }
                        continue;
                    }
                    assert_eq!(
                        at(&back["settings"], &path),
                        &want,
                        "{name} {to} {region}: settings.{path}"
                    );
                }
                // the three region-dependent items differ the way the manual says
                let (tot, p4) = match region {
                    "USA" => ("3MIN", "WX-CH"),
                    _ => ("OFF", "T-CALL"),
                };
                assert_eq!(back["settings"]["tot"], tot, "{name} {to} {region}");
                assert_eq!(back["settings"]["prg_p4"], p4, "{name} {to} {region}");
                // a second build of the parsed file changes nothing
                assert!(
                    jayt_core::parse(&file).unwrap().build().unwrap() == file,
                    "{name} {to} {region}"
                );
            }
        }
    }
}

#[test]
fn the_home_without_a_usable_2m_home_is_the_frequency_of_the_region() {
    // a document with channels only: no HOME to convert
    let doc = json!({"radio": "FTX-1", "channels": [], "pms": []});
    let converted = convert(&doc, "FT-3185", None).unwrap();
    assert!(converted.fragment.get("home").is_none());
    for (region, hz) in [
        ("USA", 146_520_000),
        ("Asia", 144_000_000),
        ("Europe", 144_000_000),
    ] {
        let (file, notes) = build(&converted.fragment, "ft3185_image", Some(region)).unwrap();
        assert_eq!(jayt_core::check_report(&file).unwrap().errors(), 0);
        let back = export(&file, ExportMode::Plain);
        assert_eq!(back["home"][0]["freq_hz"], hz, "{region}");
        assert!(
            notes
                .iter()
                .any(|n| n.starts_with("HOME channel defaulted")),
            "{notes:?}"
        );
    }
}

#[test]
fn a_missing_region_is_a_clear_error_and_never_a_silent_default() {
    let doc = json!({"radio": "FT-3185", "channels": []});
    for to in ["ft3185_image", "ft3185_wire", "ft3185_rt"] {
        match build(&doc, to, None) {
            Err(Error::Request(m)) => {
                assert!(m.contains("--region USA|Asia|Europe"), "{to}: {m}");
                assert!(
                    m.contains("tot") && m.contains("prg_p4") && m.contains("HOME"),
                    "{to}: {m}"
                );
            }
            other => panic!("{to}: {other:?}"),
        }
        assert!(
            matches!(build(&doc, to, Some("Mars")), Err(Error::Request(m)) if m.contains("USA, Asia, Europe"))
        );
    }
    // a document that names the region-dependent settings and its HOME needs none
    let named = json!({"radio": "FT-3185", "channels": [],
        "home": [{"index": 0, "used": true, "freq_hz": 146_000_000, "mode": "FM"}],
        "settings": {"tot": "5MIN", "prg_p4": "DW", "wx_alt": "ON", "wx_vol": "NOR.VOL"}});
    let (file, _) = build(&named, "ft3185_image", None).unwrap();
    let back = export(&file, ExportMode::Plain);
    assert_eq!(back["settings"]["tot"], "5MIN");
    assert_eq!(back["home"][0]["freq_hz"], 146_000_000);
    // the settings the document names are never replaced by a default
    assert_eq!(back["settings"]["apo"], "OFF");
}

#[test]
fn a_channels_only_document_builds_the_ftx1_files_that_hold_no_menu() {
    for p in adms_fixtures() {
        let bytes = fs::read(&p).unwrap();
        let full = export(&bytes, ExportMode::Plain);
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        // the fixture of deliberately set unnamed bits is not a clean file itself; its channels carry them into the build
        if name.contains("unknown_bits") {
            assert!(jayt_core::check_report(&bytes).unwrap().errors() > 0);
            continue;
        }
        let channels = full["channels"].clone();
        let doc = json!({"radio": "FTX-1", "channels": channels});
        for to in ["ftx1_adms", "ftx1_image", "ftx1_sd"] {
            let (file, notes) =
                build(&doc, to, None).unwrap_or_else(|e| panic!("{name} {to}: {e}"));
            let report = jayt_core::check_report(&file).unwrap();
            assert_eq!(report.errors(), 0, "{name} {to}: {:?}", report.findings);
            assert!(
                notes
                    .iter()
                    .any(|n| n.starts_with("HOME bands missing from the document")),
                "{name} {to}: {notes:?}"
            );
            assert!(
                notes
                    .iter()
                    .any(|n| n.starts_with("slots the document does not list are blank")),
                "{name} {to}"
            );
            let back = export(&file, ExportMode::Plain);
            assert_eq!(
                back["channels"].as_array().map(Vec::len),
                channels.as_array().map(Vec::len),
                "{name} {to}"
            );
            // the five HOME bands of rule cross_home
            let home = back["home"].as_array().unwrap();
            assert_eq!(home.len(), 5, "{name} {to}");
            assert_eq!(home[3]["freq_hz"], 145_500_000, "{name} {to}");
            assert_eq!(
                jayt_core::parse(&file).unwrap().build().unwrap(),
                file,
                "{name} {to}"
            );
        }
        let (adms, notes) = build(&doc, "ftx1_adms", None).unwrap();
        assert!(notes
            .iter()
            .any(|n| n.starts_with("ADMS-19 container written")));
        assert_eq!(export(&adms, ExportMode::Plain)["model_code"], "AH084M");
    }
}

#[test]
fn the_ftx1_files_that_carry_the_menu_are_refused_with_the_reason() {
    let doc = json!({"radio": "FTX-1", "channels": []});
    let rt = jayt_core::import(
        &doc,
        ImportOptions {
            to: Some("ftx1_rt".into()),
            country: Some(1),
            ..ImportOptions::default()
        },
    );
    match rt {
        Err(Error::TemplateRequired(m)) => {
            assert!(m.contains("RT Systems FTX-1 file"), "{m}");
            assert!(m.contains("not documented"), "{m}");
        }
        other => panic!("{other:?}"),
    }
    let menu = json!({"radio": "FTX-1", "settings": {"radio_setting": {}}});
    match build(&menu, "ftx1_sd", None) {
        Err(Error::TemplateRequired(m)) => {
            assert!(m.contains("MENU file"), "{m}");
            assert!(m.contains("not documented"), "{m}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_document_with_container_facts_is_built_as_before() {
    // a lossless export is complete: no defaults, no notes of the rule
    for p in adms_fixtures() {
        let bytes = fs::read(&p).unwrap();
        let doc = export(&bytes, ExportMode::Lossless);
        let (file, notes) = build(&doc, "ftx1_adms", None).unwrap();
        assert!(file == bytes, "{}", p.display());
        assert!(notes.is_empty(), "{notes:?}");
    }
}
