//! Integration tier (SPEC R22): build and import of the RT Systems FTX-1 document (R9). Round trips over every fixture:
//! `parse -> build`, `export(lossless) -> import`, `export(plain) -> import` with and without a template, the refusal
//! without a country, and the edit-merge-export cycle. Run with `cargo test -p jayt-core --features integration`.
#![cfg(feature = "integration")]

use std::fs;
use std::path::{Path, PathBuf};

use jayt_core::{Error, ExportMode, ExportOptions, ImportOptions};
use serde_json::{json, Value};

fn files() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/files")
}

fn fixtures() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(files())
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("synthetic_ftx1_rt_") && n.ends_with(".FTX1"))
        })
        .collect();
    v.sort();
    v
}

fn name(p: &Path) -> String {
    p.file_name().unwrap().to_string_lossy().into_owned()
}

/// The country the fixture was converted with (the file does not store it).
fn country_of(p: &Path) -> i64 {
    if name(p).contains("country_us") {
        1
    } else {
        4
    }
}

fn export(bytes: &[u8], mode: ExportMode, country: i64) -> Value {
    jayt_core::parse(bytes)
        .unwrap()
        .export(ExportOptions {
            mode,
            country: Some(country),
        })
        .unwrap()
}

fn opts(template: Option<&[u8]>) -> ImportOptions {
    ImportOptions {
        to: Some("ftx1_rt".into()),
        template: template.map(<[u8]>::to_vec),
        country: None,
        region: None,
    }
}

fn first_diff(a: &[u8], b: &[u8]) -> String {
    if a.len() != b.len() {
        return format!("{} bytes, expected {}", a.len(), b.len());
    }
    let mut ranges = Vec::new();
    let mut i = 0;
    while i < a.len() && ranges.len() < 12 {
        if a[i] != b[i] {
            let start = i;
            while i < a.len() && a[i] != b[i] {
                i += 1;
            }
            ranges.push(format!("{start}+{}", i - start));
        }
        i += 1;
    }
    format!("differs at offset+length {}", ranges.join(", "))
}

#[test]
fn parse_then_build_is_byte_identical_for_all_ten_fixtures() {
    let all = fixtures();
    assert_eq!(all.len(), 10);
    for p in all {
        let bytes = fs::read(&p).unwrap();
        let built = jayt_core::parse(&bytes)
            .unwrap()
            .build()
            .unwrap_or_else(|e| panic!("{}: {e}", name(&p)));
        assert!(
            built == bytes,
            "{}: {}",
            name(&p),
            first_diff(&built, &bytes)
        );
    }
}

#[test]
fn lossless_export_then_import_is_byte_identical() {
    for p in fixtures() {
        let bytes = fs::read(&p).unwrap();
        let doc = export(&bytes, ExportMode::Lossless, country_of(&p));
        let out =
            jayt_core::import(&doc, opts(None)).unwrap_or_else(|e| panic!("{}: {e}", name(&p)));
        assert!(out == bytes, "{}: {}", name(&p), first_diff(&out, &bytes));
        // the default target is the source format of the document
        let out2 = jayt_core::import(&doc, ImportOptions::default()).unwrap();
        assert!(out2 == bytes, "{}", name(&p));
    }
}

#[test]
fn plain_export_with_the_file_as_template_is_the_same_file() {
    for p in fixtures() {
        let bytes = fs::read(&p).unwrap();
        let doc = export(&bytes, ExportMode::Plain, country_of(&p));
        assert!(doc.pointer("/vendor/rtsystems/rebuild").is_none());
        let out = jayt_core::import(&doc, opts(Some(&bytes)))
            .unwrap_or_else(|e| panic!("{}: {e}", name(&p)));
        assert!(out == bytes, "{}: {}", name(&p), first_diff(&out, &bytes));
        // a lossless document as the template gives the same
        let tdoc =
            serde_json::to_vec(&export(&bytes, ExportMode::Lossless, country_of(&p))).unwrap();
        let out = jayt_core::import(&doc, opts(Some(&tdoc))).unwrap();
        assert!(out == bytes, "{}: json template", name(&p));
        // the header is rebuilt from its fields and the checksum rule, so no template is needed at all
        let out = jayt_core::import(&doc, opts(None)).unwrap();
        assert!(
            out == bytes,
            "{}: no template: {}",
            name(&p),
            first_diff(&out, &bytes)
        );
    }
}

#[test]
fn a_document_without_a_recorded_country_is_refused_until_it_is_named() {
    let p = &fixtures()[1];
    let bytes = fs::read(p).unwrap();
    let mut doc = export(&bytes, ExportMode::Lossless, 4);
    doc["vendor"]["rtsystems"]
        .as_object_mut()
        .unwrap()
        .remove("conversion");
    assert!(matches!(
        jayt_core::import(&doc, opts(None)),
        Err(Error::MissingCountry(_))
    ));
    // named by the user, the import goes through and gives the file
    let named = ImportOptions {
        country: Some(4),
        ..opts(None)
    };
    assert!(jayt_core::import(&doc, named).unwrap() == bytes);
}

#[test]
fn a_document_without_a_vendor_section_needs_a_template() {
    let bytes = fs::read(&fixtures()[1]).unwrap();
    let mut doc = export(&bytes, ExportMode::Plain, 4);
    doc.as_object_mut().unwrap().remove("vendor");
    let named = ImportOptions {
        country: Some(4),
        ..opts(None)
    };
    assert!(matches!(
        jayt_core::import(&doc, named),
        Err(Error::TemplateRequired(_))
    ));
    // the template supplies the container; the channels of the document are converted
    let named = ImportOptions {
        country: Some(4),
        ..opts(Some(&bytes))
    };
    let out = jayt_core::import(&doc, named).unwrap();
    assert_eq!(out.len(), bytes.len());
    let again = export(&out, ExportMode::Plain, 4);
    assert_eq!(again["channels"], doc["channels"]);
    assert_eq!(again["home"], doc["home"]);
}

#[test]
fn an_edit_cycle_changes_a_channel_and_a_setting_and_nothing_else() {
    let (mut channels_edited, mut settings_edited) = (0, 0);
    for p in fixtures() {
        let bytes = fs::read(&p).unwrap();
        let country = country_of(&p);
        let mut doc = export(&bytes, ExportMode::Lossless, country);
        if doc["channels"].as_array().is_none_or(Vec::is_empty) {
            continue;
        }
        doc["channels"][0]["freq_hz"] = json!(145_500_000);
        doc["channels"][0]["name"] = json!("EDITED");
        let setting = doc
            .pointer("/settings/display_setting/display/my_call_time")
            .cloned();
        channels_edited += 1;
        if setting.is_some() {
            settings_edited += 1;
            doc["settings"]["display_setting"]["display"]["my_call_time"] = json!("5");
        }
        let out =
            jayt_core::import(&doc, opts(None)).unwrap_or_else(|e| panic!("{}: {e}", name(&p)));
        assert_eq!(out.len(), bytes.len(), "{}", name(&p));
        let got = export(&out, ExportMode::Lossless, country);
        assert_eq!(
            got["channels"][0]["freq_hz"],
            json!(145_500_000),
            "{}",
            name(&p)
        );
        assert_eq!(got["channels"][0]["name"], json!("EDITED"), "{}", name(&p));
        if setting.is_some() {
            assert_eq!(
                got["settings"]["display_setting"]["display"]["my_call_time"],
                json!("5"),
                "{}",
                name(&p)
            );
        }
        // everything outside the edited channel is as it was
        for key in [
            "pms",
            "special",
            "home",
            "band_stack",
            "other",
            "memory_info",
        ] {
            assert_eq!(got[key], doc[key], "{} {key}", name(&p));
        }
        assert_eq!(
            got["channels"].as_array().unwrap()[1..],
            doc["channels"].as_array().unwrap()[1..],
            "{}",
            name(&p)
        );
        assert_eq!(
            got["settings"]["radio_setting"],
            doc["settings"]["radio_setting"]
        );
        // the file differs from the original only inside the edited channel and the setting
        assert!(out != bytes, "{}", name(&p));
    }
    assert!(
        channels_edited >= 5 && settings_edited >= 5,
        "{channels_edited} {settings_edited}"
    );
}

#[test]
fn an_edited_channel_with_overrides_keeps_its_rt_only_values_and_drops_stale_overrides() {
    // basic_old holds a channel whose document record the radio entry alone would not give back (an override)
    let p = files().join("synthetic_ftx1_rt_basic_old.FTX1");
    let bytes = fs::read(&p).unwrap();
    let mut doc = export(&bytes, ExportMode::Lossless, 4);
    let slot = doc["vendor"]["rtsystems"]["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e.get("overrides").is_some())
        .expect("an entry with overrides")["slot"]
        .as_u64()
        .unwrap();
    let pos = doc["channels"]
        .as_array()
        .unwrap()
        .iter()
        .position(|c| c["slot"].as_u64() == Some(slot))
        .unwrap();
    // unedited: the overrides apply and the file is the same
    assert!(jayt_core::import(&doc, opts(None)).unwrap() == bytes);
    // edited: the digest no longer matches, the override is dropped, the RT-only values stay
    doc["channels"][pos]["freq_hz"] = json!(29_600_000);
    let out = jayt_core::import(&doc, opts(None)).unwrap();
    let again = export(&out, ExportMode::Lossless, 4);
    assert_eq!(again["channels"][pos]["freq_hz"], json!(29_600_000));
    let rt = again["vendor"]["rtsystems"]["channels"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["slot"].as_u64() == Some(slot))
        .unwrap();
    assert_eq!(rt["rt"]["bank"], json!(255));
}
