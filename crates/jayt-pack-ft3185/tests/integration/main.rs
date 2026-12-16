//! Integration tier (SPEC R22): the kit path through the FT-3185 pack against the jayt path of `jayt-core`.
//!
//! Every byte file in `conformance/files` and `conformance/check` is read. The format comes from
//! `jayt_core::check_report`. For each `ft3185_image` file the plain document, the lossless document, the info facts,
//! the rebuilt bytes (parse then build; lossless export then import) and the check findings of the kit path equal those
//! of the jayt path. A file that one path parses and the other refuses is a difference. The files of the other two
//! FT-3185 formats are counted and printed as not covered yet (#131, #132). FTX-1 files are ignored. A test fails when a
//! folder holds no `ft3185_image` file, and when an `ft3185_image` file is not compared.

use std::fs;
use std::path::PathBuf;

use jayt_pack_ft3185::FT3185;
use rigpack_codec::{ExportMode, ExportOptions, ImportOptions, Kit};
use serde_json::Value;

static KIT: Kit = Kit::new(&[&FT3185]);

const IMAGE: &str = "ft3185_image";

fn conformance() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("conformance")
}

/// The byte files of a folder (the sidecars, documents and other texts end in `.json` or `.md`), by name.
fn byte_files(folder: &str) -> Vec<(String, Vec<u8>)> {
    let dir = conformance().join(folder);
    let mut names: Vec<String> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{folder}: {e}"))
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| !n.ends_with(".json") && !n.ends_with(".md"))
        .collect();
    names.sort();
    names
        .into_iter()
        .map(|n| {
            let bytes = fs::read(dir.join(&n)).unwrap_or_else(|e| panic!("{folder}/{n}: {e}"));
            (format!("{folder}/{n}"), bytes)
        })
        .collect()
}

/// What the jayt path says a file is: the format of its check report, `None` for a file that no format places.
fn format_of(bytes: &[u8]) -> Option<String> {
    jayt_core::check_report(bytes).ok().and_then(|r| r.format)
}

/// The `ft3185_image` files of a folder; the files of the other two FT-3185 formats are counted and printed.
fn image_files(folder: &str) -> Vec<(String, Vec<u8>)> {
    let mut images = Vec::new();
    let mut not_covered = Vec::new();
    for (name, bytes) in byte_files(folder) {
        match format_of(&bytes).as_deref() {
            Some(IMAGE) => images.push((name, bytes)),
            Some(f @ ("ft3185_rt" | "ft3185_wire")) => not_covered.push(format!("{name} ({f})")),
            _ => {}
        }
    }
    println!(
        "{folder}: {} ft3185_image files compared, {} files of ft3185_rt and ft3185_wire not covered yet (#131, #132)",
        images.len(),
        not_covered.len()
    );
    for n in &not_covered {
        println!("  not covered yet: {n}");
    }
    assert!(!images.is_empty(), "{folder}: no ft3185_image file found");
    images
}

fn core_doc(bytes: &[u8], mode: jayt_core::ExportMode) -> Result<Value, String> {
    jayt_core::parse(bytes)
        .and_then(|p| {
            p.export(jayt_core::ExportOptions {
                mode,
                country: None,
            })
        })
        .map_err(|e| e.to_string())
}

fn first_difference(a: &[u8], b: &[u8]) -> String {
    match a.iter().zip(b).position(|(x, y)| x != y) {
        Some(at) => format!("first difference at offset {at}"),
        None => format!("lengths {} and {}", a.len(), b.len()),
    }
}

/// The result of the kit path for one file as a difference text, `None` when it equals the jayt path.
fn compare_file(_name: &str, bytes: &[u8]) -> Option<String> {
    let core = jayt_core::parse(bytes);
    let kit = KIT.parse(bytes);
    let (kit, core) = match (kit, core) {
        (Ok(k), Ok(c)) => (k, c),
        (Err(_), Err(_)) => return None,
        (Ok(_), Err(e)) => return Some(format!("the kit parses, jayt refuses: {e}")),
        (Err(e), Ok(_)) => return Some(format!("jayt parses, the kit refuses: {e}")),
    };
    for (what, mode, core_mode) in [
        (
            "plain document",
            ExportMode::Plain,
            jayt_core::ExportMode::Plain,
        ),
        (
            "lossless document",
            ExportMode::Lossless,
            jayt_core::ExportMode::Lossless,
        ),
    ] {
        let k = kit
            .export(ExportOptions { mode })
            .map_err(|e| e.to_string());
        let c = core_doc(bytes, core_mode);
        if k != c {
            return Some(format!("{what} differs: {k:?} / {c:?}"));
        }
        if let Ok(doc) = &k {
            if doc.get("pack").is_some() || doc.get("layout").is_some() {
                return Some(format!("{what} has a `pack` or `layout` key"));
            }
        }
    }
    if kit.info().map_err(|e| e.to_string()) != core.info().map_err(|e| e.to_string()) {
        return Some("info differs".into());
    }
    match (KIT.build(&kit), core.build()) {
        (Ok(a), Ok(b)) if a == b && a == bytes => {}
        (Ok(a), Ok(b)) if a == b => return Some("parse then build is not the input".into()),
        (Ok(a), Ok(b)) => return Some(format!("build differs: {}", first_difference(&a, &b))),
        (Err(e), _) => return Some(format!("the kit refuses to build: {e}")),
        (_, Err(e)) => return Some(format!("jayt refuses to build: {e}")),
    }
    let lossless = kit
        .export(ExportOptions {
            mode: ExportMode::Lossless,
        })
        .map_err(|e| e.to_string())
        .ok()?;
    match KIT.import(&lossless, &ImportOptions::default()) {
        Ok(b) if b == bytes => {}
        Ok(b) => {
            return Some(format!(
                "lossless import is not the input: {}",
                first_difference(&b, bytes)
            ))
        }
        Err(e) => return Some(format!("lossless import refused: {e}")),
    }
    None
}

/// `(code, severity, offset, region)` of each finding, in order.
type Row = (String, String, Option<usize>, String);

fn rows(findings: &[(String, rigpack_codec::Severity, Option<usize>, String)]) -> Vec<Row> {
    findings
        .iter()
        .map(|(c, s, o, r)| (c.clone(), format!("{s:?}").to_lowercase(), *o, r.clone()))
        .collect()
}

fn findings_difference(_name: &str, bytes: &[u8]) -> Option<String> {
    let core = jayt_core::check_report(bytes);
    let kit = KIT.check(bytes);
    let (kit, core) = match (kit, core) {
        (Ok(k), Ok(c)) => (k, c),
        (Err(_), Err(_)) => return None,
        (Ok(_), Err(e)) => return Some(format!("the kit checks, jayt refuses: {e}")),
        (Err(e), Ok(_)) => return Some(format!("jayt checks, the kit refuses: {e}")),
    };
    // Kit findings K1 and K2 of SPEC.notes.md are set aside here, not in the pack: a stored 0 below a range
    // (`value`, shown as 0) and a `known-undecoded` finding in the bytes of a derived field, which jayt lacks.
    let k = rows(
        &kit.findings
            .iter()
            .filter(|f| !(f.code == "value" && f.message.ends_with(": 0 is outside its range")))
            .map(|f| (f.code.clone(), f.severity, f.offset, f.region.clone()))
            .collect::<Vec<_>>(),
    );
    let c: Vec<Row> = core
        .findings
        .iter()
        .map(|f| {
            (
                f.code.clone(),
                format!("{:?}", f.severity).to_lowercase(),
                f.offset,
                f.region.clone(),
            )
        })
        .collect();
    let mut spare = c.clone();
    let k: Vec<Row> = k
        .into_iter()
        .filter(|r| match spare.iter().position(|x| x == r) {
            Some(i) => {
                spare.remove(i);
                true
            }
            None => r.0 != "known-undecoded",
        })
        .collect();
    if k == c {
        return None;
    }
    let at = k
        .iter()
        .zip(&c)
        .position(|(a, b)| a != b)
        .unwrap_or(k.len().min(c.len()));
    Some(format!(
        "first difference at finding {at}: kit {:?}, jayt {:?} ({} and {} findings)",
        k.get(at),
        c.get(at),
        k.len(),
        c.len()
    ))
}

fn run(folder: &str, difference: fn(&str, &[u8]) -> Option<String>) {
    let files = image_files(folder);
    let mut compared = 0;
    let mut failures = Vec::new();
    for (name, bytes) in &files {
        if let Some(d) = difference(name, bytes) {
            failures.push(format!("{name}: {d}"));
        }
        compared += 1;
    }
    assert_eq!(compared, files.len(), "{folder}: a file was not compared");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn every_image_file_gives_the_documents_info_and_bytes_of_the_core() {
    run("files", compare_file);
    run("check", compare_file);
}

#[test]
fn every_image_file_gives_the_findings_of_the_core() {
    run("files", findings_difference);
    run("check", findings_difference);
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
    assert_eq!(keys, [IMAGE]);
}

#[test]
fn the_folders_hold_the_files_the_acceptance_names() {
    // 7 files in conformance/files and 13 in conformance/check were `ft3185_image` when the test was written; the
    // test finds files by their format, so a new fixture is compared without a change here
    assert!(image_files("files").len() >= 7);
    assert!(image_files("check").len() >= 13);
}
