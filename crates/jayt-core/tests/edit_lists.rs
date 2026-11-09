//! Integration tier (SPEC R22): every list of a radio document that `edit::lists` names (from the schema) can be edited
//! and the edit survives a build. For every fixture file and every such list the document has, with the lossless
//! document: change the name of the first entry (and delete the last entry where the list allows it), import with the
//! original as template, check the result (no finding the original did not have) and export it again (the change is
//! there). Also: `regions` of every fixture is consistent (parents exist in the same space, the spaces are the file and
//! the derived bodies, the keys are the keys of `dump`). Run with `cargo test -p jayt-core --features integration`.
#![cfg(feature = "integration")]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use jayt_core::{edit, ExportMode, ExportOptions, ImportOptions};
use serde_json::{json, Map, Value};

fn files() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> =
        fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/files"))
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|e| e != "json"))
            .collect();
    v.sort();
    v
}

fn findings(bytes: &[u8]) -> BTreeSet<String> {
    jayt_core::check(bytes)
        .unwrap()
        .into_iter()
        .map(|f| format!("{} {}", f.rule, f.message))
        .collect()
}

fn import(doc: &Value, fmt: &str, template: &[u8]) -> Vec<u8> {
    jayt_core::import(
        doc,
        ImportOptions {
            to: Some(fmt.to_owned()),
            template: Some(template.to_vec()),
            country: Some(1),
            region: None,
        },
    )
    .unwrap()
}

fn export(bytes: &[u8]) -> Value {
    jayt_core::parse(bytes)
        .unwrap()
        .export(ExportOptions {
            mode: ExportMode::Lossless,
            country: None,
        })
        .unwrap()
}

fn at<'a>(doc: &'a Value, list: &str) -> Option<&'a Vec<Value>> {
    list.split('.')
        .try_fold(doc, |v, k| v.get(k))
        .and_then(Value::as_array)
}

/// The edit to try on an entry: its name, else a frequency (the FT-3185 VFO and PMG records have no name).
fn probe(e: &Value) -> (String, Value) {
    if e.get("name").is_some() {
        return ("name".into(), json!("ZZ"));
    }
    assert!(
        e.get("freq_hz").is_some(),
        "an entry with a name or a frequency"
    );
    ("freq_hz".into(), json!(145_500_000))
}

fn address(l: &edit::ListInfo, pos: usize, e: &Value) -> i64 {
    match l.address {
        edit::Address::Slot => e["slot"].as_i64().unwrap(),
        edit::Address::Index => e["index"].as_i64().unwrap(),
        edit::Address::Position => pos as i64,
    }
}

#[test]
fn an_edit_of_every_list_the_schema_names_survives_a_build() {
    let mut edited = BTreeSet::new();
    let mut removed = 0;
    for p in files() {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = fs::read(&p).unwrap();
        let parsed = jayt_core::parse(&bytes).unwrap();
        let fmt = parsed.detected().format.clone();
        let baseline = findings(&bytes);
        let doc = export(&bytes);
        let radio = doc["radio"].as_str().unwrap().to_owned();
        for l in edit::lists(&radio).unwrap() {
            let Some(entries) = at(&doc, &l.name).filter(|a| !a.is_empty()) else {
                continue;
            };
            let first = address(&l, 0, &entries[0]);
            let mut d = doc.clone();
            let (key, value) = probe(&entries[0]);
            let fields: Map<String, Value> = [(key.clone(), value.clone())].into_iter().collect();
            edit::channels_set(&mut d, &l.name, first, &fields)
                .unwrap_or_else(|e| panic!("{name} {}: {e}", l.name));
            let built = import(&d, &fmt, &bytes);
            let now = findings(&built);
            assert!(
                now.is_subset(&baseline),
                "{name} {}: new findings {:?}",
                l.name,
                now.difference(&baseline).collect::<Vec<_>>()
            );
            let again = export(&built);
            let back = at(&again, &l.name).expect("list survives");
            let hit = back
                .iter()
                .enumerate()
                .find(|(i, e)| address(&l, *i, e) == first)
                .unwrap_or_else(|| panic!("{name} {}: entry {first} lost", l.name))
                .1;
            assert_eq!(hit[&key], value, "{name} {} {key}", l.name);
            edited.insert(format!("{radio} {}", l.name));

            if l.delete {
                let last = address(&l, entries.len() - 1, &entries[entries.len() - 1]);
                let mut d = doc.clone();
                edit::channels_delete(&mut d, &l.name, &[last]).unwrap();
                let built = import(&d, &fmt, &bytes);
                assert!(
                    findings(&built).is_subset(&baseline),
                    "{name} {} delete",
                    l.name
                );
                let left = at(&export(&built), &l.name).map_or(0, Vec::len);
                assert_eq!(left, entries.len() - 1, "{name} {} delete", l.name);
                removed += 1;
            } else {
                assert!(edit::channels_delete(&mut doc.clone(), &l.name, &[first]).is_err());
            }
        }
    }
    // every list of the schema is exercised on some fixture, except what no fixture file carries
    let all: BTreeSet<String> = ["FTX-1", "FT-3185"]
        .iter()
        .flat_map(|r| {
            edit::lists(r)
                .unwrap()
                .into_iter()
                .map(move |l| format!("{r} {}", l.name))
        })
        .collect();
    let missing: Vec<&String> = all.difference(&edited).collect();
    assert!(
        missing.is_empty(),
        "lists no fixture exercises: {missing:?}"
    );
    assert!(removed >= 10, "{removed}");
}

#[test]
fn the_regions_of_every_fixture_are_consistent() {
    let mut spaces = BTreeSet::new();
    for p in files() {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = fs::read(&p).unwrap();
        let v = jayt_core::api::regions(&bytes).unwrap();
        let rows = v.as_array().unwrap();
        let keys: BTreeSet<&str> = rows.iter().map(|r| r["key"].as_str().unwrap()).collect();
        assert!(!rows.is_empty(), "{name}");
        for r in rows {
            let space = r["space"].as_str().unwrap();
            spaces.insert(space.to_owned());
            assert!(
                ["structure", "decoded", "unused", "zero", "unknown"]
                    .contains(&r["kind"].as_str().unwrap()),
                "{name}"
            );
            if let Some(parent) = r["parent"].as_str() {
                assert!(keys.contains(parent), "{name}: parent {parent} missing");
                let p = rows.iter().find(|x| x["key"] == parent).unwrap();
                assert_eq!(
                    p["space"], r["space"],
                    "{name}: {} crosses spaces",
                    r["key"]
                );
            }
            // a key `regions` names is a key `dump` accepts, and its offset and size are the ones `dump` reports
            let d = jayt_core::api::dump_region(&bytes, r["key"].as_str().unwrap(), false).unwrap();
            assert_eq!(d["offset"], r["offset"], "{name} {}", r["key"]);
            assert_eq!(d["size"], r["size"], "{name} {}", r["key"]);
            assert_eq!(d["note"].is_string(), r["note"].is_string());
        }
    }
    assert_eq!(
        spaces.into_iter().collect::<Vec<_>>(),
        ["file", "ftx1_sd_body"]
    );
}
