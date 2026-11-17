//! Integration tier (SPEC R22): the notes of the RT FT-3185 build (values the RT record cannot store) never show up
//! without an edit and never change the bytes. For every RT FT-3185 file of `conformance/files` (found by content):
//! `parse -> build` and `export(lossless) -> import -> build` are byte-identical to the file, and an edit-free
//! `import_with_notes` with the file as template gives the same bytes and no note.
//! Run with `cargo test -p jayt-core --features integration`.
#![cfg(feature = "integration")]

use std::fs;
use std::path::{Path, PathBuf};

use jayt_core::{ExportMode, ExportOptions, ImportOptions};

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

#[test]
fn an_edit_free_build_of_every_rt_file_gives_no_note_and_the_same_bytes() {
    let mut seen = 0;
    for p in files() {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = fs::read(&p).unwrap();
        let parsed = jayt_core::parse(&bytes).unwrap();
        if parsed.detected().format != "ft3185_rt" {
            continue;
        }
        seen += 1;
        assert_eq!(parsed.build().unwrap(), bytes, "{name}: parse -> build");

        let doc = parsed
            .export(ExportOptions {
                mode: ExportMode::Lossless,
                country: None,
            })
            .unwrap();
        let options = |template: Option<Vec<u8>>| ImportOptions {
            to: Some("ft3185_rt".into()),
            template,
            country: None,
            region: None,
        };
        let plain = jayt_core::import(&doc, options(None)).unwrap();
        assert_eq!(plain, bytes, "{name}: export -> import -> build");

        let (noted, notes) = jayt_core::import_with_notes(&doc, options(Some(bytes.clone())))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(noted, bytes, "{name}: import_with_notes bytes");
        assert!(notes.is_empty(), "{name}: {notes:?}");
    }
    assert!(seen >= 1, "no RT FT-3185 file in conformance/files");
}
