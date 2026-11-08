//! Integration tier (SPEC R22): build and import of the FTX-1 microSD files (R9). Run with
//! `cargo test -p jayt-core --features integration`.
#![cfg(feature = "integration")]

use std::fs;
use std::path::{Path, PathBuf};

use jayt_core::{Error, ExportMode, ExportOptions, ImportOptions};
use serde_json::{json, Value};

fn conformance() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance")
}

fn files(dir: &str, prefix: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(conformance().join(dir))
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(prefix) && n.ends_with(".dat"))
        })
        .collect();
    v.sort();
    v
}

fn fixtures() -> Vec<PathBuf> {
    files("files", "synthetic_ftx1_sd_")
}

fn fixture(stem: &str) -> Vec<u8> {
    fs::read(conformance().join(format!("files/synthetic_ftx1_sd_{stem}.dat"))).unwrap()
}

fn name(p: &Path) -> String {
    p.file_name().unwrap().to_string_lossy().into_owned()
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

fn opts(template: Option<&[u8]>) -> ImportOptions {
    ImportOptions {
        to: Some("ftx1_sd".into()),
        template: template.map(<[u8]>::to_vec),
        country: None,
        region: None,
    }
}

fn first_diff(a: &[u8], b: &[u8]) -> Option<usize> {
    a.iter()
        .zip(b)
        .position(|(x, y)| x != y)
        .or((a.len() != b.len()).then(|| a.len().min(b.len())))
}

#[test]
fn parse_then_build_is_byte_identical_for_all_eleven_fixtures() {
    let fx = fixtures();
    assert_eq!(fx.len(), 11);
    for p in fx {
        let bytes = fs::read(&p).unwrap();
        let built = jayt_core::parse(&bytes).unwrap().build().unwrap();
        assert!(
            built == bytes,
            "{}: build differs at {:?}",
            name(&p),
            first_diff(&built, &bytes)
        );
    }
}

#[test]
fn lossless_export_then_import_is_byte_identical() {
    for p in fixtures() {
        let bytes = fs::read(&p).unwrap();
        let doc = export(&bytes, ExportMode::Lossless);
        let out =
            jayt_core::import(&doc, opts(None)).unwrap_or_else(|e| panic!("{}: {e}", name(&p)));
        assert!(
            out == bytes,
            "{}: import(lossless) differs at {:?}",
            name(&p),
            first_diff(&out, &bytes)
        );
        assert!(jayt_core::import(&doc, ImportOptions::default()).unwrap() == bytes);
    }
}

#[test]
fn plain_export_with_the_file_as_template_is_the_same_file() {
    for p in fixtures() {
        let bytes = fs::read(&p).unwrap();
        let doc = export(&bytes, ExportMode::Plain);
        let out = jayt_core::import(&doc, opts(Some(&bytes)))
            .unwrap_or_else(|e| panic!("{}: {e}", name(&p)));
        assert!(
            out == bytes,
            "{}: import(plain, template) differs at {:?}",
            name(&p),
            first_diff(&out, &bytes)
        );
        // a lossless document as the template gives the same
        let tdoc = serde_json::to_vec(&export(&bytes, ExportMode::Lossless)).unwrap();
        let out = jayt_core::import(&doc, opts(Some(&tdoc))).unwrap();
        assert!(out == bytes, "{}: json template", name(&p));
    }
}

#[test]
fn a_menu_import_from_another_length_field_writes_the_canonical_one_with_a_note() {
    let bytes = fixture("menu_settings");
    let mut doc = export(&bytes, ExportMode::Lossless);
    doc["vendor"]["sd_menu"]["length_field_hex"] = json!("00000000");
    let (out, notes) = jayt_core::import_with_notes(&doc, opts(None)).unwrap();
    assert!(out == bytes, "the canonical field is written");
    assert!(
        notes.iter().any(|n| n.contains("length field")),
        "{notes:?}"
    );
    // a document that says nothing about the field gets the required value, too
    doc["vendor"]["sd_menu"]
        .as_object_mut()
        .unwrap()
        .remove("length_field_hex");
    let (out, notes) = jayt_core::import_with_notes(&doc, opts(None)).unwrap();
    assert!(out == bytes && notes.is_empty(), "{notes:?}");
    // a parse and a build of a file with another field keeps it (never repairs) ...
    let bad = files("check", "ftx1_sd_menu_length_field");
    assert_eq!(bad.len(), 2);
    for p in bad {
        let b = fs::read(&p).unwrap();
        let parsed = jayt_core::parse(&b).unwrap();
        assert!(parsed.build().unwrap() == b, "{}", name(&p));
        // ... and an import of its document does repair it, with a note
        let doc = parsed
            .export(ExportOptions {
                mode: ExportMode::Lossless,
                country: None,
            })
            .unwrap();
        let (out, notes) = jayt_core::import_with_notes(&doc, opts(None)).unwrap();
        assert_ne!(out, b, "{}", name(&p));
        assert!(notes.iter().any(|n| n.contains("length field")));
        let again = export(&out, ExportMode::Lossless);
        assert_eq!(again["vendor"]["sd_menu"]["length_field_hex"], "00001063");
        assert!(jayt_core::check(&out)
            .unwrap()
            .iter()
            .all(|f| f.rule != "sd_menu_length_field"));
    }
}

#[test]
fn the_prefix_is_the_model_word_of_the_image_unless_named() {
    let bytes = fixture("menu_settings");
    let mut doc = export(&bytes, ExportMode::Plain);
    doc["vendor"]["sd_menu"]
        .as_object_mut()
        .unwrap()
        .remove("prefix_hex");
    // no model word anywhere: the fallback, with a note
    let (out, notes) = jayt_core::import_with_notes(&doc, opts(None)).unwrap();
    assert!(notes.iter().any(|n| n.contains("fallback")), "{notes:?}");
    assert_eq!(
        export(&out, ExportMode::Plain)["vendor"]["sd_menu"]["prefix_hex"],
        "83a9"
    );
    // the model word of a template image (file order: image byte 0x10A, then 0x109)
    let mut image = vec![0u8; 129_011];
    image[0x109] = 0x12;
    image[0x10A] = 0x34;
    let (out, _) = jayt_core::import_with_notes(
        &doc,
        ImportOptions {
            template: Some(image.clone()),
            ..opts(None)
        },
    )
    .unwrap();
    assert_eq!(
        export(&out, ExportMode::Plain)["vendor"]["sd_menu"]["prefix_hex"],
        "3412"
    );
}

#[test]
fn the_menu_tail_is_the_memlist_body_when_the_document_names_none() {
    let memlist = fixture("memlist_values");
    let menu = fixture("menu_settings");
    let mut doc = export(&menu, ExportMode::Plain);
    doc["vendor"]["sd_menu"]
        .as_object_mut()
        .unwrap()
        .remove("tail");
    // with a MemList file as the template the tail is its body at the same offsets
    let (out, _) = jayt_core::import_with_notes(&doc, opts(Some(&memlist))).unwrap();
    let plain = |b: &[u8]| -> Vec<u8> {
        // the body is the file after the 576-byte banner, minus the key: compare through the document instead
        b[576..].to_vec()
    };
    assert_ne!(plain(&out), plain(&menu));
    let tail = &export(&out, ExportMode::Plain)["vendor"]["sd_menu"]["tail"];
    assert_eq!(tail["length"], 96_805);
    // without any MemList data the tail is zero, with a note
    let (out, notes) = jayt_core::import_with_notes(&doc, opts(None)).unwrap();
    assert!(notes.iter().any(|n| n.contains("tail")), "{notes:?}");
    assert_eq!(
        export(&out, ExportMode::Plain)["vendor"]["sd_menu"]["tail"]["zero"],
        true
    );
}

fn diff(a: &Value, b: &Value, path: &str, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))) {
                match (x.get(k), y.get(k)) {
                    (Some(l), Some(r)) => diff(l, r, &format!("{path}.{k}"), out),
                    _ => out.push(format!("{path}.{k}")),
                }
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (l, r)) in x.iter().zip(y).enumerate() {
                diff(l, r, &format!("{path}[{i}]"), out);
            }
        }
        _ => {
            if a != b {
                out.push(path.to_owned());
            }
        }
    }
}

#[test]
fn edits_in_a_memlist_document_come_back_as_exactly_those_edits() {
    let bytes = fixture("memlist_values");
    let mut doc = export(&bytes, ExportMode::Plain);
    let c = doc["channels"][0].as_object_mut().unwrap();
    c.insert("freq_hz".into(), json!(433_500_000));
    c.insert("name".into(), json!("EDITED"));
    doc["memory_info"]["vfo_l_ch_no"] = json!(7);
    let out = jayt_core::import(&doc, opts(Some(&bytes))).unwrap();
    assert_ne!(out, bytes);
    let again = export(&out, ExportMode::Plain);
    let mut d = Vec::new();
    diff(&export(&bytes, ExportMode::Plain), &again, "", &mut d);
    d.sort();
    for n in [
        ".channels[0].freq_hz",
        ".channels[0].name",
        ".memory_info.vfo_l_ch_no",
    ] {
        assert!(d.contains(&n.to_owned()), "{n} not in {d:?}");
    }
    for x in &d {
        let ok = x.starts_with(".source.")
            || x.starts_with(".channels[0].")
            || x.starts_with(".vendor.sd_memlist.mem_ch_info.derived_bits.")
            || x == ".memory_info.vfo_l_ch_no";
        assert!(ok, "unexpected difference {x} in {d:?}");
    }
    // the same without the template (the document is complete)
    assert_eq!(out, jayt_core::import(&doc, opts(None)).unwrap());
    assert!(jayt_core::check(&out)
        .unwrap()
        .iter()
        .all(|f| f.severity != jayt_core::Severity::Error));
}

#[test]
fn edits_in_a_menu_document_come_back_as_exactly_those_edits() {
    let bytes = fixture("menu_settings");
    let mut doc = export(&bytes, ExportMode::Plain);
    // the first shown setting that is a number, and the first channel of the QMB
    fn first_int(v: &mut Value, path: &mut Vec<String>) -> bool {
        match v {
            Value::Object(m) => {
                for (k, x) in m.iter_mut() {
                    path.push(k.clone());
                    if first_int(x, path) {
                        return true;
                    }
                    path.pop();
                }
                false
            }
            Value::Number(_) => true,
            _ => false,
        }
    }
    let mut path = Vec::new();
    assert!(first_int(&mut doc["settings"], &mut path));
    let mut cur = &mut doc["settings"];
    for k in &path {
        cur = &mut cur[k.as_str()];
    }
    let old = cur.as_i64().unwrap();
    *cur = json!(old - 1);
    doc["qmb"][0]["name"] = json!("QMB EDIT");
    let out = jayt_core::import(&doc, opts(Some(&bytes))).unwrap();
    assert_ne!(out, bytes);
    let again = export(&out, ExportMode::Plain);
    let mut d = Vec::new();
    diff(&export(&bytes, ExportMode::Plain), &again, "", &mut d);
    assert!(
        d.contains(&format!(".settings.{}", path.join("."))),
        "{d:?}"
    );
    assert!(d.contains(&".qmb[0].name".to_owned()), "{d:?}");
    assert_eq!(jayt_core::import(&doc, opts(None)).unwrap(), out);
}

#[test]
fn refusals_are_document_errors() {
    let bytes = fixture("memlist_values");
    let plain = export(&bytes, ExportMode::Plain);
    let mut bad = plain.clone();
    bad["channels"][0]["mode"] = json!("NOPE");
    assert!(matches!(
        jayt_core::import(&bad, opts(None)),
        Err(Error::Document(_))
    ));
    let mut bad = plain.clone();
    bad["vendor"]["sd_memlist"]["pad"] = json!({"length": 5, "zero": true});
    assert!(matches!(
        jayt_core::import(&bad, opts(None)),
        Err(Error::Document(m)) if m.contains("pad")
    ));
    let mut bad = plain.clone();
    bad["vendor"]["sd_memlist"]["pad"] =
        json!({"length": 177, "b64z": "eJwDAAAAAAE=", "sha256": "00"});
    assert!(jayt_core::import(&bad, opts(None)).is_err());
    let mut bad = plain.clone();
    bad["radio"] = json!("FT-3185");
    assert!(matches!(
        jayt_core::import(&bad, opts(None)),
        Err(Error::Document(_))
    ));
    // a document that is neither kind
    assert!(matches!(
        jayt_core::import(&json!({"radio": "FTX-1"}), opts(None)),
        Err(Error::Document(_))
    ));
    // a menu setting out of its range
    let menu = export(&fixture("menu_settings"), ExportMode::Plain);
    let mut bad = menu.clone();
    bad["qmb"][0]["freq_hz"] = json!(-5);
    assert!(jayt_core::import(&bad, opts(None)).is_err());
}

#[test]
fn every_sd_check_mutant_that_parses_rebuilds_to_itself_or_is_not_canonical() {
    let mut rebuilt = 0;
    for p in files("check", "ftx1_sd_") {
        let bytes = fs::read(&p).unwrap();
        let Ok(parsed) = jayt_core::parse(&bytes) else {
            continue;
        };
        let built = parsed
            .build()
            .unwrap_or_else(|e| panic!("{}: {e}", name(&p)));
        let canonical = !parsed
            .detected()
            .notes
            .iter()
            .any(|n| n.contains("canonical"));
        if canonical {
            assert!(built == bytes, "{}: build differs", name(&p));
            rebuilt += 1;
        } else {
            // the writer is canonical: only the banner differs
            assert_eq!(&built[576..], &bytes[576..], "{}", name(&p));
        }
    }
    assert!(rebuilt >= 8, "{rebuilt}");
}
