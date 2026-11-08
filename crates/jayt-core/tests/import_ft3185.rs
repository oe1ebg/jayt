//! Integration tier (SPEC R22): build and import of the three FT-3185 formats (R9). Round trips over the twelve
//! synthetic fixtures: `parse -> build`, `export(lossless) -> import`, `export(plain) -> import` with the file as
//! template, and the edit-merge-export cycle. Run with `cargo test -p jayt-core --features integration`.
#![cfg(feature = "integration")]

use std::fs;
use std::path::{Path, PathBuf};

use jayt_core::{ExportMode, ExportOptions, ImportOptions};
use serde_json::{json, Value};

fn conformance() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance")
}

/// (path, format key) of every synthetic FT-3185 fixture.
fn fixtures() -> Vec<(PathBuf, &'static str)> {
    let mut v: Vec<(PathBuf, &'static str)> = fs::read_dir(conformance().join("files"))
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter_map(|p| {
            let n = p.file_name()?.to_str()?.to_owned();
            let fmt = if n.starts_with("synthetic_ft3185_image_") && n.ends_with(".bin") {
                "ft3185_image"
            } else if n.starts_with("synthetic_ft3185_wire_") && n.ends_with(".bin") {
                "ft3185_wire"
            } else if n.starts_with("synthetic_ft3185_rt_") && n.ends_with(".FT3185") {
                "ft3185_rt"
            } else {
                return None;
            };
            Some((p, fmt))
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

fn opts(to: &str, template: Option<&[u8]>) -> ImportOptions {
    ImportOptions {
        to: Some(to.into()),
        template: template.map(<[u8]>::to_vec),
        country: None,
        region: None,
    }
}

fn name(p: &Path) -> String {
    p.file_name().unwrap().to_string_lossy().into_owned()
}

/// The first byte at which two files differ, for a readable failure.
fn diff(a: &[u8], b: &[u8]) -> String {
    match a.iter().zip(b).position(|(x, y)| x != y) {
        Some(i) => format!(
            "first difference at {i}: {:#04x} against {:#04x}",
            a[i], b[i]
        ),
        None => format!("lengths {} and {}", a.len(), b.len()),
    }
}

#[test]
fn there_are_twelve_fixtures() {
    assert_eq!(fixtures().len(), 12);
}

#[test]
fn parse_then_build_is_byte_identical() {
    for (p, _) in fixtures() {
        let bytes = fs::read(&p).unwrap();
        let built = jayt_core::parse(&bytes)
            .unwrap()
            .build()
            .unwrap_or_else(|e| panic!("{}: {e}", name(&p)));
        assert!(
            built == bytes,
            "{}: build differs, {}",
            name(&p),
            diff(&built, &bytes)
        );
    }
}

#[test]
fn lossless_export_then_import_is_byte_identical() {
    for (p, fmt) in fixtures() {
        let bytes = fs::read(&p).unwrap();
        let doc = export(&bytes, ExportMode::Lossless);
        let out = jayt_core::import(&doc, opts(fmt, None))
            .unwrap_or_else(|e| panic!("{}: {e}", name(&p)));
        assert!(
            out == bytes,
            "{}: import(lossless) differs, {}",
            name(&p),
            diff(&out, &bytes)
        );
        // the default target is the source format of the document
        let out2 = jayt_core::import(&doc, ImportOptions::default()).unwrap();
        assert!(out2 == bytes, "{}", name(&p));
    }
}

#[test]
fn plain_export_with_the_file_as_template_is_the_same_file() {
    for (p, fmt) in fixtures() {
        let bytes = fs::read(&p).unwrap();
        let doc = export(&bytes, ExportMode::Plain);
        let out = jayt_core::import(&doc, opts(fmt, Some(&bytes)))
            .unwrap_or_else(|e| panic!("{}: {e}", name(&p)));
        assert!(
            out == bytes,
            "{}: import(plain, template) differs, {}",
            name(&p),
            diff(&out, &bytes)
        );
        // a lossless JSON document as the template gives the same
        let tdoc = serde_json::to_vec(&export(&bytes, ExportMode::Lossless)).unwrap();
        let out = jayt_core::import(&doc, opts(fmt, Some(&tdoc))).unwrap();
        assert!(out == bytes, "{}: json template", name(&p));
    }
}

#[test]
fn plain_export_without_a_template_regenerates_the_file() {
    for (p, fmt) in fixtures() {
        let bytes = fs::read(&p).unwrap();
        let doc = export(&bytes, ExportMode::Plain);
        let out = jayt_core::import(&doc, opts(fmt, None))
            .unwrap_or_else(|e| panic!("{}: {e}", name(&p)));
        assert!(
            out == bytes,
            "{}: import(plain) differs, {}",
            name(&p),
            diff(&out, &bytes)
        );
    }
}

#[test]
fn an_edit_changes_the_channel_and_nothing_else() {
    for (p, fmt) in fixtures() {
        let bytes = fs::read(&p).unwrap();
        let mut doc = export(&bytes, ExportMode::Lossless);
        let Some(ch) = doc["channels"].get_mut(0) else {
            continue;
        };
        ch["freq_hz"] = json!(146_520_000);
        ch["name"] = json!("EDIT");
        let out = jayt_core::import(&doc, opts(fmt, Some(&bytes))).unwrap();
        assert_eq!(out.len(), bytes.len(), "{}", name(&p));
        let again = export(&out, ExportMode::Lossless);
        assert_eq!(
            again["channels"][0]["freq_hz"],
            json!(146_520_000),
            "{}",
            name(&p)
        );
        assert_eq!(again["channels"][0]["name"], json!("EDIT"), "{}", name(&p));
        assert_eq!(again["channels"][1], doc["channels"][1], "{}", name(&p));
        assert_eq!(again["settings"], doc["settings"], "{}", name(&p));
    }
}

fn fixture_of(fmt: &str, stem: &str) -> Vec<u8> {
    let (p, _) = fixtures()
        .into_iter()
        .find(|(p, f)| *f == fmt && name(p).contains(stem))
        .unwrap();
    fs::read(p).unwrap()
}

#[test]
fn an_edit_of_settings_home_and_a_removed_channel_survives_the_rebuild() {
    for (p, fmt) in fixtures() {
        let bytes = fs::read(&p).unwrap();
        let mut doc = export(&bytes, ExportMode::Lossless);
        let before = doc["channels"].as_array().map_or(0, Vec::len);
        doc["settings"]["apo"] = json!("5.0H");
        doc["settings"]["dt_mem"][1] = json!("123A#");
        doc["home"][0]["freq_hz"] = json!(145_000_000);
        doc["vfo"][0]["freq_hz"] = json!(146_000_000);
        if before > 1 {
            doc["channels"].as_array_mut().unwrap().remove(1);
        }
        let out = jayt_core::import(&doc, opts(fmt, Some(&bytes))).unwrap();
        let again = export(&out, ExportMode::Lossless);
        assert_eq!(again["settings"]["apo"], json!("5.0H"), "{}", name(&p));
        assert_eq!(
            again["settings"]["dt_mem"][1],
            json!("123A#"),
            "{}",
            name(&p)
        );
        assert_eq!(
            again["home"][0]["freq_hz"],
            json!(145_000_000),
            "{}",
            name(&p)
        );
        assert_eq!(
            again["vfo"][0]["freq_hz"],
            json!(146_000_000),
            "{}",
            name(&p)
        );
        assert_eq!(
            again["channels"].as_array().map_or(0, Vec::len),
            before.saturating_sub(usize::from(before > 1)),
            "{}",
            name(&p)
        );
        // building the result again changes nothing
        let twice = jayt_core::parse(&out).unwrap().build().unwrap();
        assert!(twice == out, "{}", name(&p));
    }
}

#[test]
fn a_template_supplies_the_vendor_parts_of_an_rt_document() {
    let bytes = fixture_of("ft3185_rt", "_values");
    let mut doc = export(&bytes, ExportMode::Plain);
    // what a cross-radio conversion leaves: the radio sections only
    let root = doc.as_object_mut().unwrap();
    root.remove("vendor");
    root.remove("source");
    root.remove("special");
    let doc = Value::Object(root.clone());
    let out = jayt_core::import(&doc, opts("ft3185_rt", Some(&bytes))).unwrap();
    // channels with overrides keep them (the radio entries are unchanged); the rest comes from the template
    assert!(out == bytes, "{}", diff(&out, &bytes));
    // without a template the vendor parts come from the defaults of the spec (rule template_free); the document has
    // its settings and HOME, so no region is needed
    let bare = jayt_core::import(&doc, opts("ft3185_rt", None)).unwrap();
    assert_eq!(bare.len(), bytes.len());
    assert_eq!(jayt_core::check_report(&bare).unwrap().errors(), 0);
    let again = export(&bare, ExportMode::Plain);
    assert_eq!(again["settings"], doc["settings"]);
}

#[test]
fn an_image_document_builds_the_image_and_the_stream_alike() {
    let image = fixture_of("ft3185_image", "_values");
    let doc = export(&image, ExportMode::Lossless);
    let stream = jayt_core::import(&doc, opts("ft3185_wire", None)).unwrap();
    let parsed = jayt_core::parse(&stream).unwrap();
    assert_eq!(parsed.detected().format, "ft3185_wire");
    let again = parsed
        .export(ExportOptions {
            mode: ExportMode::Lossless,
            country: None,
        })
        .unwrap();
    assert_eq!(again["channels"], doc["channels"]);
    assert_eq!(again["settings"], doc["settings"]);
    // the stream as the template of an image import gives the image back
    let back = jayt_core::import(&again, opts("ft3185_image", Some(&stream))).unwrap();
    assert!(back == image, "{}", diff(&back, &image));
}

#[test]
fn refusals_name_the_problem() {
    let image = fixture_of("ft3185_image", "_basic");
    let doc = export(&image, ExportMode::Lossless);
    for to in ["ft3185_image", "ft3185_wire", "ft3185_rt"] {
        // an FTX-1 document is not built into an FT-3185 file
        let mut ftx = doc.clone();
        ftx["radio"] = json!("FTX-1");
        assert!(jayt_core::import(&ftx, opts(to, None)).is_err(), "{to}");
        // a template that is no file of the family, or not the size of the file
        assert!(
            jayt_core::import(&doc, opts(to, Some(&[0u8; 129_011]))).is_err(),
            "{to}"
        );
        assert!(
            jayt_core::import(&doc, opts(to, Some(b"{broken"))).is_err(),
            "{to}"
        );
    }
    let rt = fixture_of("ft3185_rt", "_basic");
    let mut doc = export(&rt, ExportMode::Lossless);
    doc["channels"][0]["freq_hz"] = json!("fast");
    assert!(jayt_core::import(&doc, opts("ft3185_rt", None)).is_err());
    let mut doc = export(&rt, ExportMode::Lossless);
    doc["pmg"]["channels"] = json!([]);
    assert!(jayt_core::import(&doc, opts("ft3185_rt", None)).is_err());
}
