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

// ---- RT document: HOME flag bits and DTMF memory bytes survive parse, build and import (R9)

/// The file offsets of the HOME flag byte of the embedded image and of the DTMF memories of an RT document.
fn rt_offsets() -> (usize, usize, usize) {
    let s = jayt_core::spec::spec().unwrap();
    let region = |k: &str| s.region(k).unwrap_or_else(|| panic!("{k}")).offset;
    (
        region("ft3185_rt.image") + region("ft3185_image.home_info"),
        region("ft3185_rt.dtmf"),
        33,
    )
}

fn rt_basic() -> Vec<u8> {
    fs::read(conformance().join("files/synthetic_ft3185_rt_basic.FT3185")).unwrap()
}

/// `bytes` -> parse -> build, lossless -> import, plain -> import with the file as template: all the same bytes.
fn assert_round_trips(bytes: &[u8], what: &str) {
    assert!(
        jayt_core::parse(bytes).unwrap().build().unwrap() == bytes,
        "{what}: build"
    );
    let doc = export(bytes, ExportMode::Lossless);
    assert!(
        jayt_core::import(&doc, opts("ft3185_rt", None)).unwrap() == bytes,
        "{what}: lossless import"
    );
    let plain = export(bytes, ExportMode::Plain);
    assert!(
        jayt_core::import(&plain, opts("ft3185_rt", Some(bytes))).unwrap() == bytes,
        "{what}: plain import with a template"
    );
}

#[test]
fn rt_home_flag_high_bits_survive_and_follow_info_unknown() {
    let (home, _, _) = rt_offsets();
    let base = rt_basic();
    let home_info = |d: &Value| d["vendor"]["rtsystems"]["image"]["home_info"].clone();
    let doc = export(&base, ExportMode::Lossless);
    assert!(home_info(&doc).get("info_unknown").is_none());

    let mut b = base.clone();
    b[home] = (b[home] & 0x0F) | 0x10;
    assert_round_trips(&b, "0x1_");
    let doc = export(&b, ExportMode::Lossless);
    assert_eq!(home_info(&doc)["info_unknown"], json!(1));
    for k in ["used", "show_name", "priority", "scan_skip"] {
        assert_eq!(
            home_info(&doc)[k],
            home_info(&export(&base, ExportMode::Lossless))[k]
        );
    }

    // a named flag changes alone
    let mut edited = doc.clone();
    let shown = edited["vendor"]["rtsystems"]["image"]["home_info"]["show_name"]
        .as_bool()
        .unwrap();
    edited["vendor"]["rtsystems"]["image"]["home_info"]["show_name"] = json!(!shown);
    let out = jayt_core::import(&edited, opts("ft3185_rt", Some(&b))).unwrap();
    assert_eq!((out[home] ^ b[home]).count_ones(), 1);
    assert_eq!(out[home] & 0xF0, 0x10);

    // the key sets the bits, and its absence clears them (with and without a template)
    let mut set = doc.clone();
    set["vendor"]["rtsystems"]["image"]["home_info"]["info_unknown"] = json!(3);
    assert_eq!(
        jayt_core::import(&set, opts("ft3185_rt", None)).unwrap()[home] >> 4,
        3
    );
    let mut gone = doc;
    gone["vendor"]["rtsystems"]["image"]["home_info"]
        .as_object_mut()
        .unwrap()
        .remove("info_unknown");
    for template in [None, Some(&b[..])] {
        let out = jayt_core::import(&gone, opts("ft3185_rt", template)).unwrap();
        assert_eq!(out[home] >> 4, 0, "{}", template.is_some());
    }
}

/// An RT file with the DTMF memory `i` set to `field` (33 bytes).
fn with_dtmf(base: &[u8], i: usize, field: &[u8]) -> Vec<u8> {
    let (_, o, n) = rt_offsets();
    let mut b = base.to_vec();
    b[o + n * i..o + n * (i + 1)].fill(0);
    b[o + n * i..o + n * i + field.len()].copy_from_slice(field);
    b
}

#[test]
fn rt_dtmf_memories_keep_their_stored_bytes() {
    let (_, o, n) = rt_offsets();
    let base = rt_basic();
    // a stored trailing '-'
    let dash = with_dtmf(&base, 0, b"12-");
    assert_round_trips(&dash, "12-");
    assert_eq!(
        export(&dash, ExportMode::Plain)["settings"]["dt_mem"][0],
        json!("12-")
    );
    // bytes after the first NUL
    let mut tail = vec![0u8; 33];
    tail[..3].copy_from_slice(b"123");
    tail[10..13].copy_from_slice(&[7, 8, 9]);
    let odd = with_dtmf(&base, 1, &tail);
    assert_round_trips(&odd, "tail after NUL");
    let doc = export(&odd, ExportMode::Plain);
    let hex = doc["settings"]["dt_mem"][1]["hex"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(hex.len(), 66);
    // a hex value is written unchanged; a text replaces it, padded with NUL
    let built =
        jayt_core::import(&export(&odd, ExportMode::Lossless), opts("ft3185_rt", None)).unwrap();
    assert_eq!(built[o + n..o + 2 * n], tail[..]);
    let mut text = export(&odd, ExportMode::Lossless);
    text["settings"]["dt_mem"][1] = json!("45");
    let built = jayt_core::import(&text, opts("ft3185_rt", None)).unwrap();
    let mut want = vec![0u8; 33];
    want[..2].copy_from_slice(b"45");
    assert_eq!(built[o + n..o + 2 * n], want[..]);
    // plain text without a trailing '-' reads as before
    let plain = with_dtmf(&base, 2, b"A*#9");
    assert_round_trips(&plain, "plain text");
    assert_eq!(
        export(&plain, ExportMode::Plain)["settings"]["dt_mem"][2],
        json!("A*#9")
    );
    // a wrong length of hex is refused, with the memory named
    let mut bad = export(&odd, ExportMode::Lossless);
    bad["settings"]["dt_mem"][1] = json!({"hex": "3132"});
    let e = jayt_core::import(&bad, opts("ft3185_rt", None))
        .unwrap_err()
        .to_string();
    assert!(e.contains("dt_mem[1]"), "{e}");
}

#[test]
fn rt_dtmf_hex_does_not_convert_to_the_image_format() {
    let base = rt_basic();
    let mut tail = vec![0u8; 33];
    tail[..3].copy_from_slice(b"123");
    tail[10] = 7;
    let doc = export(&with_dtmf(&base, 1, &tail), ExportMode::Lossless);
    let e = jayt_core::import(&doc, opts("ft3185_image", None))
        .unwrap_err()
        .to_string();
    assert!(e.contains("dt_mem"), "{e}");
    // the stored text with a trailing '-' converts to the same image bytes as the text without it
    let dash = export(&with_dtmf(&base, 0, b"12-"), ExportMode::Lossless);
    let none = export(&with_dtmf(&base, 0, b"12"), ExportMode::Lossless);
    assert!(
        jayt_core::import(&dash, opts("ft3185_image", None)).unwrap()
            == jayt_core::import(&none, opts("ft3185_image", None)).unwrap()
    );
}
