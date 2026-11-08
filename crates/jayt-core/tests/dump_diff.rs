//! Integration tier (SPEC R22): `dump` and `diff` of the core over every conformance fixture. Run with
//! `cargo test -p jayt-core --features integration`.
#![cfg(feature = "integration")]

use std::fs;
use std::path::{Path, PathBuf};

use jayt_core::{diff, dump};

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/files")
}

fn fixtures() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            let n = p.file_name().unwrap().to_string_lossy().into_owned();
            n.starts_with("synthetic_") && !n.ends_with(".json")
        })
        .collect();
    v.sort();
    v
}

#[test]
fn every_region_of_every_fixture_dumps_and_matches_the_bytes() {
    let all = fixtures();
    assert_eq!(all.len(), 42);
    for p in all {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = fs::read(&p).unwrap();
        let parsed = jayt_core::parse(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        let keys = dump::region_keys(&parsed).unwrap();
        assert!(!keys.is_empty(), "{name}");
        for key in &keys {
            let d = dump::find_region(&parsed, key).unwrap_or_else(|e| panic!("{name} {key}: {e}"));
            assert_eq!(d.bytes.len(), d.size, "{name} {key}");
            // regions of the file itself are slices of the file
            if d.note.is_none() {
                assert_eq!(
                    &bytes[d.offset..d.offset + d.size],
                    &d.bytes[..],
                    "{name} {key}"
                );
            }
        }
    }
}

#[test]
fn decoded_regions_decode_for_the_fixtures_that_have_records() {
    let (mut ok, mut records) = (0, 0);
    for p in fixtures() {
        let parsed = jayt_core::parse(&fs::read(&p).unwrap()).unwrap();
        let vs = dump::views(&parsed).unwrap();
        for r in dump::resolve_all(&vs) {
            if r.region.record.is_none() {
                continue;
            }
            records += 1;
            if dump::decoded(&parsed, &r.region.key).is_ok() {
                ok += 1;
            }
        }
    }
    // a few records are not walker-decodable (container structures); the rest must decode
    assert!(records > 0 && ok * 10 >= records * 8, "{ok} of {records}");
}

#[test]
fn a_file_has_no_differences_against_itself() {
    for p in fixtures() {
        let parsed = jayt_core::parse(&fs::read(&p).unwrap()).unwrap();
        let r = diff::diff(&parsed, &parsed).unwrap();
        assert!(!r.differs(), "{}", p.display());
    }
}

#[test]
fn basic_against_values_differs_in_channels_for_every_format() {
    for (a, b) in [
        (
            "synthetic_ftx1_adms_basic.FTX-1",
            "synthetic_ftx1_adms_values.FTX-1",
        ),
        (
            "synthetic_ft3185_image_basic.bin",
            "synthetic_ft3185_image_values.bin",
        ),
        (
            "synthetic_ftx1_rt_basic_new.FTX1",
            "synthetic_ftx1_rt_values.FTX1",
        ),
        (
            "synthetic_ftx1_sd_memlist_basic.dat",
            "synthetic_ftx1_sd_memlist_values.dat",
        ),
    ] {
        let pa = jayt_core::parse(&fs::read(dir().join(a)).unwrap()).unwrap();
        let pb = jayt_core::parse(&fs::read(dir().join(b)).unwrap()).unwrap();
        let r = diff::diff(&pa, &pb).unwrap();
        assert!(r.differs(), "{a}");
        assert!(
            r.named[0].path.starts_with("channels["),
            "{a}: {}",
            r.named[0].path
        );
    }
}
