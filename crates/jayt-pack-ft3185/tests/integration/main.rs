//! Integration tier (SPEC R22): the pack against the earlier core library over `conformance/`.
//!
//! For every FT-3185 file of the manifest the plain document, the lossless document, the info facts and the rebuilt
//! bytes (parse then build, and lossless export then import then build) of the pack equal those of `jayt-core` and
//! the expected companions; for every FT-3185 check fixture the findings equal those of `jayt-core` and the expected
//! file. A fixture that is not covered, or an empty set, fails the test.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use jayt_pack_ft3185::FT3185;
use rigpack_codec::{ExportMode, ExportOptions, ImportOptions, Kit};
use serde_json::Value;

static KIT: Kit = Kit::new(&[&FT3185]);

fn conformance() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../conformance")
}

fn read(rel: &str) -> Vec<u8> {
    fs::read(conformance().join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn json(rel: &str) -> Value {
    serde_json::from_slice(&read(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// The FT-3185 fixtures of the manifest: (path, expected companion stem).
fn manifest() -> (Vec<String>, Vec<String>) {
    let m = json("MANIFEST.json");
    let files: BTreeMap<String, Value> = serde_json::from_value(m["files"].clone()).unwrap();
    let name = |p: &str| p.rsplit('/').next().unwrap().to_owned();
    let mut data = Vec::new();
    let mut check = Vec::new();
    for p in files.keys() {
        let n = name(p);
        if p.starts_with("files/") && n.starts_with("synthetic_ft3185_") && !n.ends_with(".json") {
            data.push(p.clone());
        }
        if p.starts_with("check/") && n.starts_with("ft3185_") && !n.ends_with(".findings.json") {
            check.push(p.clone());
        }
    }
    (data, check)
}

fn stem(path: &str) -> &str {
    path.rsplit_once('.').unwrap().0
}

#[test]
fn the_selection_is_what_the_kit_and_the_core_detect() {
    let (data, check) = manifest();
    assert!(!data.is_empty() && !check.is_empty());
    // by content: every selected data file is detected by the kit as a format of the pack, and nothing else in
    // files/ is an FT-3185 file for the core
    let m = json("MANIFEST.json");
    for p in m["files"].as_object().unwrap().keys() {
        if !p.starts_with("files/") || p.ends_with(".json") {
            continue;
        }
        let bytes = read(p);
        let core_says = jayt_core::detect(&bytes).is_ok_and(|d| d.radio == "FT-3185");
        let kit_says = KIT.detect(&bytes).is_ok();
        assert_eq!(core_says, kit_says, "{p}");
        assert_eq!(data.contains(p), kit_says, "{p}");
    }
    for p in &data {
        let (pack, f, d) = KIT.detect(&read(p)).unwrap();
        let c = jayt_core::detect(&read(p)).unwrap();
        assert_eq!(pack.id(), "ft3185");
        assert_eq!(
            (f.key(), d.layout.as_str()),
            (c.format.as_str(), c.layout.as_str()),
            "{p}"
        );
        assert_eq!(d.radio, c.radio);
    }
}

fn core_doc(bytes: &[u8], mode: jayt_core::ExportMode) -> Value {
    jayt_core::parse(bytes)
        .unwrap()
        .export(jayt_core::ExportOptions {
            mode,
            country: None,
        })
        .unwrap()
}

#[test]
fn every_file_gives_the_documents_info_and_bytes_of_the_core() {
    let (data, _) = manifest();
    let mut covered = 0;
    for p in &data {
        let bytes = read(p);
        let st = stem(p);
        let kit = KIT.parse(&bytes).unwrap_or_else(|e| panic!("{p}: {e}"));
        let core = jayt_core::parse(&bytes).unwrap();
        let plain = kit
            .export(ExportOptions {
                mode: ExportMode::Plain,
            })
            .unwrap();
        let lossless = kit
            .export(ExportOptions {
                mode: ExportMode::Lossless,
            })
            .unwrap();
        assert_eq!(
            plain,
            core_doc(&bytes, jayt_core::ExportMode::Plain),
            "{p}: plain"
        );
        assert_eq!(
            lossless,
            core_doc(&bytes, jayt_core::ExportMode::Lossless),
            "{p}: lossless"
        );
        assert_eq!(plain, json(&format!("{st}.json")), "{p}: expected plain");
        assert_eq!(
            lossless,
            json(&format!("{st}.lossless.json")),
            "{p}: expected lossless"
        );
        let info = kit.info().unwrap();
        assert_eq!(info, core.info().unwrap(), "{p}: info");
        assert_eq!(info, json(&format!("{st}.info.json")), "{p}: expected info");
        // parse -> build
        let built = KIT.build(&kit).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert_eq!(built, core.build().unwrap(), "{p}: build");
        assert_eq!(built, bytes, "{p}: parse -> build");
        // export(lossless) -> import -> build
        let imported = KIT
            .import(&lossless, &ImportOptions::default())
            .unwrap_or_else(|e| panic!("{p}: {e}"));
        let core_imported =
            jayt_core::import(&lossless, jayt_core::ImportOptions::default()).unwrap();
        assert_eq!(imported, core_imported, "{p}: import");
        assert_eq!(imported, bytes, "{p}: lossless round trip");
        covered += 1;
    }
    assert_eq!(covered, data.len());
}

type Row = (String, String, Option<u64>, String, Option<String>);

fn rows(findings: &Value) -> Vec<Row> {
    findings
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["rule"].as_str().unwrap().to_owned(),
                f["code"].as_str().unwrap().to_owned(),
                f["offset"].as_u64(),
                f["region"].as_str().unwrap().to_owned(),
                f.get("path").and_then(Value::as_str).map(str::to_owned),
            )
        })
        .collect()
}

/// KIT FINDING K2: the kit's generic byte accounting names every enum and range finding `field_value` and gives it no
/// document path, where `check.json` has the rules `enum_member` and `field_range` and the expected findings carry a
/// path. Code, severity, offset and region are the same.
const KIT_RULE_FOR_VALUES: &str = "field_value";
const CORE_VALUE_RULES: [&str; 2] = ["enum_member", "field_range"];

/// KIT FINDING K3: the kit reports a non-zero byte in a range of kind `unknown` only when the range lists
/// `values_seen`; the earlier core (and the expected findings) report it for a range without `values_seen`, too.
fn is_unlisted_unknown_range(row: &Row) -> bool {
    let spec = jayt_pack_ft3185::ft3185_spec();
    row.0 == "unknown_range_nonzero"
        && spec.undecoded.iter().any(|u| {
            u.kind == "unknown"
                && u.values_seen.is_empty()
                && u.regions.contains(&row.3)
                && u.offset.is_some()
        })
}

/// The test accepts exactly these two differences, counts them and fails on any other.
#[test]
fn every_check_fixture_gives_the_findings_of_the_core() {
    let (_, check) = manifest();
    let (mut covered, mut k2, mut k3, mut same) = (0, 0, 0, 0);
    for p in &check {
        let bytes = read(p);
        let expected = json(&format!("{}.findings.json", stem(p)))["findings"].clone();
        let core = serde_json::to_value(jayt_core::check_report(&bytes).unwrap().findings).unwrap();
        let report = KIT.check(&bytes).unwrap_or_else(|e| panic!("{p}: {e}"));
        let kit = serde_json::to_value(&report.findings).unwrap();
        assert_eq!(rows(&core), rows(&expected), "{p}: core against expected");
        let (k, c) = (rows(&kit), rows(&core));
        let mut ki = 0;
        for (ci, cr) in c.iter().enumerate() {
            if let Some(kr) = k.get(ki) {
                if kr == cr {
                    assert_eq!(kit[ki]["severity"], core[ci]["severity"], "{p}: severity");
                    ki += 1;
                    same += 1;
                    continue;
                }
                if kr.0 == KIT_RULE_FOR_VALUES && CORE_VALUE_RULES.contains(&cr.0.as_str()) {
                    assert_eq!(
                        (&kr.1, kr.2, &kr.3),
                        (&cr.1, cr.2, &cr.3),
                        "{p}: value finding"
                    );
                    assert_eq!(kit[ki]["severity"], core[ci]["severity"], "{p}: severity");
                    ki += 1;
                    k2 += 1;
                    continue;
                }
            }
            assert!(is_unlisted_unknown_range(cr), "{p}: the kit lacks {cr:?}");
            k3 += 1;
        }
        assert_eq!(ki, k.len(), "{p}: the kit has findings the core lacks");
        covered += 1;
    }
    assert_eq!(covered, check.len());
    assert!(same > 0 && k2 > 0 && k3 > 0);
}

/// The paths of the leaves and containers of a document, depth first.
fn paths(v: &Value, at: &mut Vec<Value>, out: &mut Vec<Vec<Value>>) {
    out.push(at.clone());
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                at.push(Value::from(k.clone()));
                paths(x, at, out);
                at.pop();
            }
        }
        Value::Array(a) => {
            for (i, x) in a.iter().enumerate() {
                at.push(Value::from(i));
                paths(x, at, out);
                at.pop();
            }
        }
        _ => {}
    }
}

fn at_mut<'a>(v: &'a mut Value, path: &[Value]) -> &'a mut Value {
    path.iter().fold(v, |v, k| match k {
        Value::String(s) => &mut v[s.as_str()],
        k => &mut v[k.as_u64().unwrap() as usize],
    })
}

/// The mutations of one value: what an edit could do to a document.
fn mutations(v: &Value) -> Vec<Option<Value>> {
    match v {
        Value::Number(n) => {
            let n = n.as_i64().unwrap_or(0);
            vec![
                None,
                Some(Value::from(n + 7)),
                Some(Value::from(-1)),
                Some("x".into()),
            ]
        }
        Value::String(_) => vec![
            None,
            Some("zz".into()),
            Some(Value::from(3)),
            Some("".into()),
        ],
        Value::Bool(b) => vec![None, Some(Value::from(!b)), Some(Value::Null)],
        Value::Array(a) => vec![
            None,
            Some(Value::Array(a[..a.len() / 2].to_vec())),
            Some("x".into()),
        ],
        Value::Object(_) => vec![None, Some(Value::Null)],
        Value::Null => vec![Some(Value::from(1))],
    }
}

fn same_result(
    p: &str,
    what: &str,
    kit: Result<Vec<u8>, rigpack_codec::Error>,
    core: Result<Vec<u8>, jayt_core::Error>,
) {
    match (kit, core) {
        (Ok(a), Ok(b)) => {
            let at = a.iter().zip(&b).position(|(x, y)| x != y);
            assert!(
                a == b,
                "{p}: {what}: bytes differ (lengths {} and {}) first at {at:?}: {:02x?} / {:02x?}",
                a.len(),
                b.len(),
                &a[at.unwrap_or(0)..(at.unwrap_or(0) + 8).min(a.len())],
                &b[at.unwrap_or(0)..(at.unwrap_or(0) + 8).min(b.len())]
            )
        }
        (Err(_), Err(_)) => {}
        (Ok(_), Err(e)) => panic!("{p}: {what}: the kit builds, the core refuses: {e}"),
        (Err(e), Ok(_)) => panic!("{p}: {what}: the core builds, the kit refuses: {e}"),
    }
}

#[test]
fn imports_with_templates_and_edited_documents_give_the_bytes_or_the_refusal_of_the_core() {
    let (data, _) = manifest();
    let formats = ["ft3185_image", "ft3185_rt", "ft3185_wire"];
    let mut built = 0;
    let mut refused = 0;
    let mut template_free_gap = 0;
    for p in &data {
        let bytes = read(p);
        let lossless = json(&format!("{}.lossless.json", stem(p)));
        let plain = json(&format!("{}.json", stem(p)));
        for doc in [&lossless, &plain] {
            for to in formats {
                for template in [Some(bytes.clone()), None] {
                    let template_free = template.is_none();
                    let kit = KIT.import(
                        doc,
                        &ImportOptions {
                            to: Some(to.into()),
                            template: template.clone(),
                            ..ImportOptions::default()
                        },
                    );
                    let core = jayt_core::import(
                        doc,
                        jayt_core::ImportOptions {
                            to: Some(to.into()),
                            template,
                            ..jayt_core::ImportOptions::default()
                        },
                    );
                    if kit.is_ok() {
                        built += 1;
                    } else {
                        refused += 1;
                    }
                    if template_free {
                        // KIT FINDING K5: a build without a template from the defaults of the spec (the
                        // `defaults` module of the kit, `build_from_defaults`) is not part of this pack's
                        // formats: the core fills what the document lacks from the defaults, the pack builds
                        // from the document alone. Where both build the same bytes nothing differs.
                        if !matches!((&kit, &core), (Ok(a), Ok(b)) if a == b) {
                            template_free_gap += 1;
                        }
                        continue;
                    }
                    same_result(p, &format!("import to {to}"), kit, core);
                }
            }
        }
        // edits: every n-th path of the lossless document, each mutated in a few ways
        let mut all = Vec::new();
        paths(&lossless, &mut Vec::new(), &mut all);
        let step = (all.len() / if p.contains("_rt_") { 25 } else { 120 }).max(1);
        // the settings of the fixtures that carry them are edited item by item
        let every = p.contains("settings");
        let chosen = all.iter().enumerate().filter(|(i, path)| {
            *i > 0
                && (i % step == 0 || (every && path.iter().any(|k| k.as_str() == Some("settings"))))
        });
        for (_, path) in chosen {
            let mut doc = lossless.clone();
            let target = at_mut(&mut doc, path).clone();
            for m in mutations(&target) {
                let mut edited = lossless.clone();
                let (parent, last) = path.split_at(path.len() - 1);
                let holder = at_mut(&mut edited, parent);
                match (m, &last[0]) {
                    (None, Value::String(k)) => {
                        holder.as_object_mut().unwrap().remove(k.as_str());
                    }
                    (None, k) => {
                        holder
                            .as_array_mut()
                            .unwrap()
                            .remove(k.as_u64().unwrap() as usize);
                    }
                    (Some(v), Value::String(k)) => holder[k.as_str()] = v,
                    (Some(v), k) => holder[k.as_u64().unwrap() as usize] = v,
                }
                let kit = KIT.import(
                    &edited,
                    &ImportOptions {
                        template: Some(bytes.clone()),
                        ..ImportOptions::default()
                    },
                );
                let core = jayt_core::import(
                    &edited,
                    jayt_core::ImportOptions {
                        template: Some(bytes.clone()),
                        ..jayt_core::ImportOptions::default()
                    },
                );
                if kit.is_ok() {
                    built += 1;
                } else {
                    refused += 1;
                }
                same_result(p, &format!("edit at {path:?}"), kit, core);
            }
        }
    }
    assert!(
        built > 100 && refused > 100,
        "{built} built, {refused} refused"
    );
    assert!(template_free_gap > 0, "K5 is no longer observed");
}

#[test]
fn damaged_files_parse_build_and_check_like_the_core() {
    let (data, check) = manifest();
    let mut parsed = 0;
    let mut failed = 0;
    for p in data.iter().chain(check.iter().step_by(3)) {
        let bytes = read(p);
        let step = (bytes.len() / if bytes.len() > 20_000 { 24 } else { 60 }).max(1);
        let mut cases: Vec<Vec<u8>> = (0..bytes.len())
            .step_by(step)
            .map(|at| {
                let mut b = bytes.clone();
                b[at] = b[at].wrapping_add(0x5b) ^ 0xa5;
                b
            })
            .collect();
        for cut in [0, 4, bytes.len() / 2, bytes.len() - 1] {
            cases.push(bytes[..cut].to_vec());
        }
        cases.push([bytes.clone(), vec![0]].concat());
        for b in &cases {
            let kit = KIT.parse(b);
            let core = jayt_core::parse(b);
            match (kit, core) {
                (Ok(k), Ok(c)) => {
                    parsed += 1;
                    let mode = |m| ExportOptions { mode: m };
                    assert_eq!(
                        k.export(mode(ExportMode::Lossless)).unwrap(),
                        c.export(jayt_core::ExportOptions::default()).unwrap(),
                        "{p}: damaged"
                    );
                    assert_eq!(k.info().unwrap(), c.info().unwrap(), "{p}: info");
                    same_result(p, "build", KIT.build(&k), c.build());
                }
                (Err(_), Err(_)) => failed += 1,
                (k, c) => panic!("{p}: parse disagrees: {:?} / {:?}", k.is_ok(), c.is_ok()),
            }
            // the check of a damaged file reports the same code and offset (the rule names differ only as K2/K3)
            let k = KIT.check(b).map(|r| r.findings);
            let c = jayt_core::check(b);
            if let (Ok(k), Ok(c)) = (&k, &c) {
                let ko: Vec<_> = k
                    .iter()
                    .map(|f| (f.offset, f.code.clone(), f.region.clone()))
                    .collect();
                let co: Vec<_> = c
                    .iter()
                    .map(|f| (f.offset, f.code.clone(), f.region.clone()))
                    .collect();
                // The structural findings (size, header, frames, versions) are the same. The findings of the byte
                // accounting of a damaged file differ in the kit (K3 and K4: the kit checks the instances of
                // unused slots and the ranges without `values_seen` differently; K6: an unknown-bytes finding
                // inside the PMG area that the kit does not report): they are not compared here.
                let structural = |v: &Vec<(Option<usize>, String, String)>| {
                    v.iter()
                        .filter(|o| o.1 == "structure" || o.1 == "unknown-version")
                        .cloned()
                        .collect::<Vec<_>>()
                };
                assert_eq!(structural(&ko), structural(&co), "{p}: structural findings");
            } else {
                assert_eq!(k.is_ok(), c.is_ok(), "{p}: check disagrees");
            }
        }
    }
    assert!(
        parsed > 100 && failed > 100,
        "{parsed} parsed, {failed} failed"
    );
}

#[test]
fn the_kit_validates_the_pack_and_describes_it() {
    KIT.validate().unwrap();
    let d = &KIT.descriptors()[0];
    assert_eq!(d["id"], "ft3185");
    let keys: Vec<&str> = d["formats"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, ["ft3185_image", "ft3185_rt", "ft3185_wire"]);
}

#[test]
fn a_document_has_no_document_checks() {
    let (data, _) = manifest();
    let doc = read(&format!("{}.json", stem(&data[0])));
    let report = KIT.check(&doc).unwrap();
    assert!(report.findings.is_empty() && !report.notes.is_empty());
}
