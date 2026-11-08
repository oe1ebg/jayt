//! Integration tier (SPEC R22): deleting a memory channel from a radio document leaves nothing of it behind in the
//! built file (rule `derived_bitmaps_follow_slots`). For every fixture file that has channels, with the lossless and
//! the plain document: delete the first and the last channel through `jayt_core::edit`, import with the original as
//! template, check the result (no finding the original did not have) and export it again (the channel is gone, the
//! others are still there). A document that is not edited builds the original bytes. Run with
//! `cargo test -p jayt-core --features integration`.
#![cfg(feature = "integration")]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use jayt_core::{edit, ExportMode, ExportOptions, ImportOptions};
use serde_json::Value;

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

fn slots(doc: &Value, list: &str) -> Vec<i64> {
    doc.get(list)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|e| e["slot"].as_i64()).collect())
        .unwrap_or_default()
}

fn import(doc: &Value, fmt: &str, template: &[u8], country: Option<u32>) -> Vec<u8> {
    jayt_core::import(
        doc,
        ImportOptions {
            to: Some(fmt.to_owned()),
            template: Some(template.to_vec()),
            country,
            region: None,
        },
    )
    .unwrap()
}

#[test]
fn deleting_the_first_and_the_last_channel_of_every_fixture_builds_a_file_that_checks_clean() {
    let mut deleted = 0;
    let mut formats = BTreeSet::new();
    for p in files() {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = fs::read(&p).unwrap();
        let parsed = jayt_core::parse(&bytes).unwrap();
        let fmt = parsed.detected().format.clone();
        let baseline = findings(&bytes);
        for mode in [ExportMode::Lossless, ExportMode::Plain] {
            let doc = parsed
                .export(ExportOptions {
                    mode,
                    country: None,
                })
                .unwrap();
            // nothing edited: the original bytes
            if mode == ExportMode::Lossless {
                assert!(
                    import(&doc, &fmt, &bytes, None) == bytes,
                    "{name}: unedited import differs"
                );
            }
            for list in ["channels", "pms"] {
                let all = slots(&doc, list);
                let Some((&first, &last)) = all.first().zip(all.last()) else {
                    continue;
                };
                for gone in [first, last] {
                    let mut d = doc.clone();
                    edit::channels_delete(&mut d, list, &[gone]).unwrap();
                    let built = import(&d, &fmt, &bytes, Some(1));
                    let now = findings(&built);
                    assert!(
                        now.is_subset(&baseline),
                        "{name} {mode:?} {list} {gone}: new findings {:?}",
                        now.difference(&baseline).collect::<Vec<_>>()
                    );
                    let again = jayt_core::parse(&built)
                        .unwrap()
                        .export(ExportOptions {
                            mode,
                            country: None,
                        })
                        .unwrap();
                    let left = slots(&again, list);
                    let expect: Vec<i64> = all.iter().copied().filter(|s| *s != gone).collect();
                    assert_eq!(
                        left, expect,
                        "{name} {mode:?} {list}: slot {gone} still there or others lost"
                    );
                    deleted += 1;
                    formats.insert(fmt.clone());
                }
            }
        }
    }
    // FTX-1 ADMS-19, bare image, RT Systems and microSD files, FT-3185 image, wire and RT Systems files
    assert_eq!(formats.len(), 7, "{formats:?}");
    assert!(deleted >= 150, "{deleted}");
}
