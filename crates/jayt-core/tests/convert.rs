//! Conformance of the cross-radio conversion (SPEC R9/R11/R22, integration tier): every `cross_*.json` case of
//! `conformance/normalisation/` must give its `expected` sections and `notes`; a case without a template must be
//! refused with its `refusal` text.
#![cfg(feature = "integration")]

use std::fs;
use std::path::Path;

use jayt_core::convert::{convert, convert_fragment};
use jayt_core::Error;
use serde_json::Value;

fn cases() -> Vec<(String, Value)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/normalisation");
    let mut v: Vec<(String, Value)> = fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| {
            let p = e.unwrap().path();
            let name = p.file_stem()?.to_str()?.to_owned();
            if !name.starts_with("cross_") || p.extension()? != "json" {
                return None;
            }
            Some((
                name,
                serde_json::from_slice(&fs::read(&p).unwrap()).unwrap(),
            ))
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

#[test]
fn every_cross_case_agrees() {
    let all = cases();
    assert_eq!(all.len(), 26);
    for (name, case) in &all {
        let rule = case["rule"].as_str().unwrap();
        let with_template = case.get("template") != Some(&Value::Bool(false));
        let res = convert_fragment(rule, &case["document"], with_template);
        if !with_template {
            match res {
                Err(Error::TemplateRequired(t)) => {
                    assert_eq!(t, case["refusal"].as_str().unwrap(), "{name}")
                }
                other => panic!("{name}: expected a refusal, got {other:?}"),
            }
            continue;
        }
        let res = res.unwrap_or_else(|e| panic!("{name}: {e}"));
        for (k, want) in case["expected"].as_object().unwrap() {
            assert_eq!(&res.fragment[k], want, "{name}: section {k}");
        }
        let notes: Vec<&str> = case["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_str().unwrap())
            .collect();
        assert_eq!(res.notes, notes, "{name}: notes");
    }
}

#[test]
fn convert_merges_into_a_template_and_wraps_the_ftx1_fragment() {
    for (name, case) in cases() {
        let rule = case["rule"].as_str().unwrap();
        let mut doc = case["document"].clone();
        let (from, to) = if rule == "cross_ft3185_to_ftx1" {
            ("FT-3185", "FTX-1")
        } else {
            ("FTX-1", "FT-3185")
        };
        doc["radio"] = Value::String(from.into());
        let tpl = serde_json::json!({"radio": "FT-3185", "settings": {"keep": true}});
        let template = (to == "FT-3185").then_some(&tpl);
        let res = convert(&doc, to, template);
        if case.get("template") == Some(&Value::Bool(false)) {
            // `convert` is given a template here, so the case is converted
            assert!(res.is_ok(), "{name}");
            continue;
        }
        let res = res.unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(res.fragment["radio"], to, "{name}");
        if to == "FT-3185" {
            assert_eq!(res.fragment["settings"]["keep"], true, "{name}");
        }
    }
}
