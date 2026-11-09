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

fn entry_at<'a>(doc: &'a Value, l: &edit::ListInfo, a: i64) -> &'a Value {
    at(doc, &l.name)
        .unwrap()
        .iter()
        .enumerate()
        .find(|(i, x)| address(l, *i, x) == a)
        .unwrap_or_else(|| panic!("{}: entry {a} lost", l.name))
        .1
}

/// Every entry of every list with a frequency: edit `freq_hz`, build with the original as template, read back. The
/// edited entry (derived `tx_hz`/`tx_derived_by` included) is what the file gives back, with these documented
/// exceptions (SPEC.notes.md, 2026-11-09, fix-RT):
/// - an RT Systems FT-3185 file stores no offset of 0: rule `ft3185_rt_direction_offset` substitutes the standard offset
///   of the band (600 kHz on 2 m) for a record with a receive frequency, so a document offset of 0 reads back as 600000;
/// - an FTX-1 document that does not record its shifts and country has no `tx_hz` after an edit (rule `tx_derivation`,
///   `after_edit`: dropped, not left stale); the file read back has it.
#[test]
fn an_edit_of_a_frequency_reads_back_as_edited() {
    let mut checked = BTreeSet::new();
    for p in files() {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = fs::read(&p).unwrap();
        let fmt = jayt_core::parse(&bytes).unwrap().detected().format.clone();
        let doc = export(&bytes);
        let radio = doc["radio"].as_str().unwrap().to_owned();
        for l in edit::lists(&radio).unwrap() {
            let Some(entries) = at(&doc, &l.name) else {
                continue;
            };
            // the first entry with a frequency of each list (an import per entry would take minutes)
            for (pos, e) in entries
                .iter()
                .enumerate()
                .filter(|(_, e)| e.get("freq_hz").is_some())
                .take(1)
            {
                let a = address(&l, pos, e);
                let mut d = doc.clone();
                let f: Map<String, Value> = [("freq_hz".to_owned(), json!(145_500_000))]
                    .into_iter()
                    .collect();
                edit::channels_set(&mut d, &l.name, a, &f).unwrap();
                let want = entry_at(&d, &l, a);
                if radio == "FT-3185" && want["tx_derived_by"] == json!("simplex") {
                    assert_eq!(want["tx_hz"], json!(145_500_000), "{name} {} {a}", l.name);
                }
                let back_doc = export(&import(&d, &fmt, &bytes));
                let got = entry_at(&back_doc, &l, a);
                for (k, v) in want.as_object().unwrap() {
                    if k == "offset_hz" && fmt == "ft3185_rt" && *v == json!(0) {
                        assert_eq!(got[k], json!(600_000), "{name} {} {a} {k}", l.name);
                        continue;
                    }
                    assert_eq!(&got[k], v, "{name} {} {a}: {k}", l.name);
                }
                if radio == "FT-3185" {
                    assert!(want.get("tx_hz").is_some(), "{name} {} {a}", l.name);
                }
                checked.insert(format!("{radio} {}", l.name));
            }
        }
    }
    assert!(checked.contains("FT-3185 vfo") && checked.contains("FT-3185 pmg.channels"));
}

/// RT Systems FT-3185 records have no place for `auto_step` (always set, cleared on HOME) and `bell`: rule
/// `ft3185_rt_channel_fields`. The image stores both. Pins what the spec says today.
#[test]
fn auto_step_and_bell_are_stored_by_the_image_and_fixed_by_the_rt_file() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/files");
    for (n, rt) in [
        ("synthetic_ft3185_rt_basic.FT3185", true),
        ("synthetic_ft3185_image_basic.bin", false),
    ] {
        let bytes = fs::read(dir.join(n)).unwrap();
        let fmt = jayt_core::parse(&bytes).unwrap().detected().format.clone();
        let doc = export(&bytes);
        for list in ["pmg.channels", "vfo", "channels"] {
            let mut d = doc.clone();
            let f: Map<String, Value> = [
                ("auto_step".to_owned(), json!(false)),
                ("bell".to_owned(), json!(2)),
            ]
            .into_iter()
            .collect();
            let first = at(&doc, list).unwrap()[0].clone();
            let a = first
                .get("index")
                .or(first.get("slot"))
                .unwrap()
                .as_i64()
                .unwrap();
            edit::channels_set(&mut d, list, a, &f).unwrap();
            let back = export(&import(&d, &fmt, &bytes));
            let e = &at(&back, list).unwrap()[0];
            if rt {
                assert_eq!(e["auto_step"], json!(true), "{n} {list}");
                assert_eq!(e["bell"], json!(0), "{n} {list}");
            } else {
                assert_eq!(e["auto_step"], json!(false), "{n} {list}");
                assert_eq!(e["bell"], json!(2), "{n} {list}");
            }
        }
    }
}

/// OWNER DECISION pending: what should an edit of `auto_step`/`bell` of an RT FT-3185 record do, given that the RT file
/// cannot store them? Options: (A) leave it (the build drops it silently; today); (B) the build reports a note per
/// dropped value; (C) `channels_set` refuses a key the document's source format cannot store. This test states B.
#[test]
#[ignore = "owner decision: auto_step/bell of an RT FT-3185 record cannot be stored; silent drop (A), build note (B) or refusal (C)"]
fn a_value_the_rt_file_cannot_store_is_reported_by_the_build() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/files");
    let bytes = fs::read(dir.join("synthetic_ft3185_rt_basic.FT3185")).unwrap();
    let mut d = export(&bytes);
    let f: Map<String, Value> = [("bell".to_owned(), json!(2))].into_iter().collect();
    edit::channels_set(&mut d, "pmg.channels", 0, &f).unwrap();
    let (_, notes) = jayt_core::import_with_notes(
        &d,
        ImportOptions {
            to: Some("ft3185_rt".into()),
            template: Some(bytes),
            country: Some(1),
            region: None,
        },
    )
    .unwrap();
    assert!(notes.iter().any(|n| n.contains("bell")), "{notes:?}");
}
