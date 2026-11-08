//! Integration tier (SPEC R22): build and import of the ADMS-19 format (R9). Round trips over every fixture:
//! `parse -> build`, `export(lossless) -> import`, `export(plain) -> import` with and without a template, and the
//! edit-merge-export cycle. Run with `cargo test -p jayt-core --features integration`.
#![cfg(feature = "integration")]

use std::fs;
use std::path::{Path, PathBuf};

use jayt_core::{Error, ExportMode, ExportOptions, ImportOptions};
use serde_json::{json, Value};

fn conformance() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance")
}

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

fn export(bytes: &[u8], mode: ExportMode, country: Option<i64>) -> Value {
    jayt_core::parse(bytes)
        .unwrap()
        .export(ExportOptions { mode, country })
        .unwrap()
}

fn opts(template: Option<&[u8]>) -> ImportOptions {
    ImportOptions {
        to: Some("ftx1_adms".into()),
        template: template.map(<[u8]>::to_vec),
        country: None,
        region: None,
    }
}

fn name(p: &Path) -> String {
    p.file_name().unwrap().to_string_lossy().into_owned()
}

#[test]
fn parse_then_build_is_byte_identical_for_all_nine_fixtures() {
    let fixtures = adms_fixtures();
    assert_eq!(fixtures.len(), 9);
    for p in fixtures {
        let bytes = fs::read(&p).unwrap();
        let built = jayt_core::parse(&bytes).unwrap().build().unwrap();
        assert!(built == bytes, "{}: build differs", name(&p));
    }
}

#[test]
fn lossless_export_then_import_is_byte_identical() {
    for p in adms_fixtures() {
        let bytes = fs::read(&p).unwrap();
        let doc = export(&bytes, ExportMode::Lossless, None);
        let out =
            jayt_core::import(&doc, opts(None)).unwrap_or_else(|e| panic!("{}: {e}", name(&p)));
        assert!(out == bytes, "{}: import(lossless) differs", name(&p));
        // the default target is the source format of the document
        let out2 = jayt_core::import(&doc, ImportOptions::default()).unwrap();
        assert!(out2 == bytes, "{}", name(&p));
    }
}

#[test]
fn plain_export_then_import_regenerates_the_container_byte_identically() {
    for p in adms_fixtures() {
        let bytes = fs::read(&p).unwrap();
        let doc = export(&bytes, ExportMode::Plain, None);
        assert!(doc.pointer("/vendor/adms19/rebuild").is_none());
        let out =
            jayt_core::import(&doc, opts(None)).unwrap_or_else(|e| panic!("{}: {e}", name(&p)));
        assert!(out == bytes, "{}: import(plain) differs", name(&p));
    }
}

#[test]
fn plain_export_with_the_file_as_template_is_the_same_file() {
    for p in adms_fixtures() {
        let bytes = fs::read(&p).unwrap();
        let doc = export(&bytes, ExportMode::Plain, None);
        let out = jayt_core::import(&doc, opts(Some(&bytes)))
            .unwrap_or_else(|e| panic!("{}: {e}", name(&p)));
        assert!(
            out == bytes,
            "{}: import(plain, template) differs",
            name(&p)
        );
        // a lossless document as the template gives the same
        let tdoc = serde_json::to_vec(&export(&bytes, ExportMode::Lossless, None)).unwrap();
        let out = jayt_core::import(&doc, opts(Some(&tdoc))).unwrap();
        assert!(out == bytes, "{}: json template", name(&p));
    }
}

#[test]
fn a_bare_image_import_equals_the_image_inside_the_file() {
    let bytes = fs::read(&adms_fixtures()[1]).unwrap();
    let doc = export(&bytes, ExportMode::Plain, None);
    let img = jayt_core::import(
        &doc,
        ImportOptions {
            to: Some("ftx1_image".into()),
            ..ImportOptions::default()
        },
    )
    .unwrap();
    assert_eq!(img.len(), 129_011);
    assert_eq!(&bytes[541..541 + 129_011], img.as_slice());
}

fn channel_mut(doc: &mut Value, slot: u64) -> &mut Value {
    doc["channels"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["slot"] == json!(slot))
        .unwrap()
}

/// Every difference of two documents as `path` (leaves compared, lists by index).
fn diff(a: &Value, b: &Value, path: &str, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                match (x.get(k), y.get(k)) {
                    (Some(l), Some(r)) => diff(l, r, &format!("{path}.{k}"), out),
                    _ => out.push(format!("{path}.{k}")),
                }
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (l, r)) in x.iter().zip(y).enumerate() {
                diff(l, r, &format!("{path}[{i}]"), out);
            }
        }
        _ => {
            if a != b {
                out.push(path.to_owned());
            }
        }
    }
}

#[test]
fn edits_in_a_plain_document_come_back_as_exactly_those_edits() {
    for p in adms_fixtures() {
        let bytes = fs::read(&p).unwrap();
        let mut doc = export(&bytes, ExportMode::Plain, None);
        if doc["channels"].as_array().unwrap().is_empty() {
            continue;
        }
        let slot = doc["channels"][0]["slot"].as_u64().unwrap();
        {
            let c = channel_mut(&mut doc, slot);
            c["freq_hz"] = json!(433_500_000);
            c["name"] = json!("EDITED");
            c["mode"] = json!("AM");
            c["modes"]["CW"]["width_hz"] = json!(2400);
        }
        doc["memory_info"]["vfo_l_ch_no"] = json!(7);
        let out = jayt_core::import(&doc, opts(Some(&bytes))).unwrap();
        assert_ne!(out, bytes);
        let again = export(&out, ExportMode::Plain, None);
        let mut d = Vec::new();
        diff(&export(&bytes, ExportMode::Plain, None), &again, "", &mut d);
        d.sort();
        // the derived values and the file facts follow the edits; the named values are the edits themselves
        let named = [
            ".channels[0].freq_hz".into(),
            ".channels[0].mode".into(),
            ".channels[0].name".into(),
            ".channels[0].modes.CW.width_hz".into(),
            ".memory_info.vfo_l_ch_no".into(),
        ];
        for n in &named {
            assert!(d.contains(n), "{}: {n} not in {d:?}", name(&p));
        }
        for x in &d {
            let ok = named.contains(x)
                || x.starts_with(".source.")
                || x.starts_with(".channels[0].tx_")
                || x.starts_with(".vendor.adms19.mem_ch_info.derived_bits.")
                || x == ".vendor.adms19.container.image_offset"
                || x == ".vendor.adms19.container.image_length";
            assert!(ok, "{}: unexpected difference {x} in {d:?}", name(&p));
        }
        // and the same without the template (the document is complete)
        let out2 = jayt_core::import(&doc, opts(None)).unwrap();
        assert_eq!(out, out2, "{}", name(&p));
    }
}

#[test]
fn deleting_and_adding_channels_and_comments_survives_the_cycle() {
    let bytes = fs::read(&adms_fixtures()[1]).unwrap();
    let mut doc = export(&bytes, ExportMode::Plain, None);
    let n = doc["channels"].as_array().unwrap().len();
    // delete the first channel, add a copy of it at an unused slot, set two comments
    let mut copy = doc["channels"][0].clone();
    doc["channels"].as_array_mut().unwrap().remove(0);
    copy["slot"] = json!(500);
    copy["number"] = json!("501");
    copy["name"] = json!("NEW ONE");
    doc["channels"].as_array_mut().unwrap().push(copy);
    doc["vendor"]["adms19"]["comments"]["MEM-CH"]["text"]["500"] = json!("a new comment");
    doc["vendor"]["adms19"]["comments"]["HOME"]["text"]["0"] = json!("home note");
    let out = jayt_core::import(&doc, opts(Some(&bytes))).unwrap();
    let back = export(&out, ExportMode::Lossless, None);
    assert_eq!(back["channels"].as_array().unwrap().len(), n);
    assert!(back["channels"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["name"] == json!("NEW ONE") && c["slot"] == json!(500)));
    assert!(!back["channels"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["slot"] == json!(0)));
    assert_eq!(
        back["vendor"]["adms19"]["comments"]["MEM-CH"]["text"]["500"],
        json!("a new comment")
    );
    assert_eq!(
        back["vendor"]["adms19"]["comments"]["HOME"]["text"]["0"],
        json!("home note")
    );
    // the rebuild bytes of the document are regenerated, not the stale ones; the result parses and checks
    assert!(jayt_core::check(&out)
        .unwrap()
        .iter()
        .all(|f| f.severity != jayt_core::Severity::Error));
    // a lossless document with an edited comment is rebuilt from the facts, not from the stale raw bytes
    let mut lossless = export(&bytes, ExportMode::Lossless, None);
    lossless["vendor"]["adms19"]["comments"]["HOME"]["text"]["1"] = json!("x");
    let out = jayt_core::import(&lossless, opts(None)).unwrap();
    assert_eq!(
        export(&out, ExportMode::Plain, None)["vendor"]["adms19"]["comments"]["HOME"]["text"]["1"],
        json!("x")
    );
}

#[test]
fn refusals_are_document_errors() {
    let bytes = fs::read(&adms_fixtures()[1]).unwrap();
    let plain = export(&bytes, ExportMode::Plain, None);
    let mut bad = plain.clone();
    bad["channels"][0]["frequency"] = json!(1);
    assert!(
        matches!(jayt_core::import(&bad, opts(None)), Err(Error::Document(m)) if m.contains("frequency"))
    );
    let mut bad = plain.clone();
    bad["channels"][0]["mode"] = json!("NOPE");
    assert!(matches!(
        jayt_core::import(&bad, opts(None)),
        Err(Error::Document(_))
    ));
    let mut bad = plain.clone();
    bad["channels"][0]["name"] = json!("THIS NAME IS FAR TOO LONG");
    assert!(
        matches!(jayt_core::import(&bad, opts(None)), Err(Error::Document(m)) if m.contains("longer"))
    );
    let mut bad = plain.clone();
    bad["channels"][0]["dnr"] = json!(16);
    assert!(matches!(
        jayt_core::import(&bad, opts(None)),
        Err(Error::Document(_))
    ));
    let mut bad = plain.clone();
    let dup = bad["channels"][0].clone();
    bad["channels"].as_array_mut().unwrap().push(dup);
    assert!(
        matches!(jayt_core::import(&bad, opts(None)), Err(Error::Document(m)) if m.contains("twice"))
    );
    // a document without the container facts is built from the defaults of the spec (rule template_free), with notes
    let mut bare = plain.clone();
    bare["vendor"]["adms19"] = json!({});
    let (built, notes) = jayt_core::import_with_notes(&bare, opts(None)).unwrap();
    assert!(built.len() > 129_011);
    assert!(notes
        .iter()
        .any(|n| n.starts_with("ADMS-19 container written")));
    let out = jayt_core::import(&bare, opts(Some(&bytes))).unwrap();
    assert_eq!(out.len(), bytes.len());
    assert!(matches!(
        jayt_core::import(
            &plain,
            ImportOptions {
                to: Some("no_such_format".into()),
                ..ImportOptions::default()
            }
        ),
        Err(Error::Unsupported(_))
    ));
    // an RT file needs the RadioCountry, then a template that supplies the container
    assert!(matches!(
        jayt_core::import(
            &plain,
            ImportOptions {
                to: Some("ftx1_rt".into()),
                ..ImportOptions::default()
            }
        ),
        Err(Error::MissingCountry(_))
    ));
    assert!(matches!(
        jayt_core::import(
            &plain,
            ImportOptions {
                to: Some("ftx1_rt".into()),
                country: Some(4),
                ..ImportOptions::default()
            }
        ),
        Err(Error::TemplateRequired(_))
    ));
}

#[test]
fn a_missing_key_keeps_the_template_value_and_is_an_error_without_one() {
    let bytes = fs::read(&adms_fixtures()[1]).unwrap();
    let mut doc = export(&bytes, ExportMode::Plain, None);
    doc["channels"][0]
        .as_object_mut()
        .unwrap()
        .remove("dg_id_rx");
    assert!(
        matches!(jayt_core::import(&doc, opts(None)), Err(Error::Document(m)) if m.contains("dg_id_rx"))
    );
    let out = jayt_core::import(&doc, opts(Some(&bytes))).unwrap();
    assert!(out == bytes);
}

#[test]
fn the_check_engine_runs_rebuild_equals_and_finds_no_round_trip_gap() {
    let mut ran = 0;
    for p in adms_fixtures() {
        let bytes = fs::read(&p).unwrap();
        let report = jayt_core::check_report(&bytes).unwrap();
        assert!(
            !report.findings.iter().any(|f| f.code == "round-trip"),
            "{}",
            name(&p)
        );
        // a fixture that has error findings (unknown bits) is not rebuilt by rule; the others are
        if report.errors() == 0 {
            assert!(
                !report
                    .notes
                    .iter()
                    .any(|n| n.contains("rebuild_equals skipped")),
                "{}: {:?}",
                name(&p),
                report.notes
            );
            ran += 1;
        }
    }
    assert!(ran >= 8, "{ran}");
}

#[test]
fn every_adms_check_mutant_that_parses_rebuilds_to_itself() {
    let mut rebuilt = 0;
    for e in fs::read_dir(conformance().join("check"))
        .unwrap()
        .filter_map(|e| e.ok())
    {
        let p = e.path();
        let n = name(&p);
        if !n.starts_with("ftx1_adms_") || !n.ends_with(".FTX-1") {
            continue;
        }
        let bytes = fs::read(&p).unwrap();
        let Ok(parsed) = jayt_core::parse(&bytes) else {
            continue;
        };
        let built = parsed.build().unwrap_or_else(|e| panic!("{n}: {e}"));
        assert!(built == bytes, "{n}: build differs");
        rebuilt += 1;
    }
    assert!(rebuilt >= 5, "{rebuilt}");
}
