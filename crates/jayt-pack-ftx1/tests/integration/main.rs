//! Integration tier (SPEC R22): the kit path through the FTX-1 pack against the jayt path of `jayt-core`.
//!
//! Every byte file in `conformance/files` and `conformance/check` is read. The format comes from
//! `jayt_core::check_report`. For each `ftx1_image` file the plain document, the lossless document, the info facts, the
//! rebuilt bytes (parse then build; lossless export then import) and the check findings of the kit path equal those of
//! the jayt path. A file that one path parses and the other refuses is a difference. Files of other FTX-1 formats are
//! counted per folder and printed as not covered yet; FT-3185 files are ignored.
//!
//! The findings are compared strictly, apart from the kit finding K1 of `SPEC.notes.md` (R26). Only this test sets it
//! aside, and only where jayt lacks it: a `value` finding of the kit for a stored 0 in a field whose range starts
//! above 0.

use std::fs;
use std::path::PathBuf;

use jayt_pack_ftx1::{ftx1_spec, FTX1};
use rigpack_codec::{ExportMode, ExportOptions, ImportOptions, Kit};
use serde_json::Value;

static KIT: Kit = Kit::new(&[&FTX1]);

const IMAGE: &str = "ftx1_image";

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

/// The `ftx1_image` files of a folder; the files of other FTX-1 formats are counted and printed.
fn pack_files(folder: &str) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    let mut others = 0;
    for (name, bytes) in byte_files(folder) {
        match format_of(&bytes).as_deref() {
            Some(IMAGE) => files.push((name, bytes)),
            Some(f) if f.starts_with("ftx1_") => others += 1,
            _ => {}
        }
    }
    println!(
        "{folder}: {} {IMAGE} files compared; {others} files of other FTX-1 formats are not covered yet",
        files.len()
    );
    let floor = if folder == "files" { 7 } else { 0 };
    assert!(files.len() >= floor, "{folder}: {IMAGE} files missing");
    files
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
fn compare_file(bytes: &[u8]) -> Option<String> {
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
            if doc.get("pack").is_some() {
                return Some(format!("{what} has a `pack` key"));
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

/// A finding of the kit path: the compared row, and the message that names the field of a `value` finding.
struct KitFinding {
    row: Row,
    message: String,
}

/// K1: a `value` finding for a stored 0 in a field whose range starts above 0. The range comes from the spec and the
/// stored bytes from the file.
fn is_k1(bytes: &[u8], f: &KitFinding) -> bool {
    let (code, _, Some(offset), _) = &f.row else {
        return false;
    };
    let Some(key) = f.message.strip_suffix(": 0 is outside its range") else {
        return false;
    };
    let Some(field) = ftx1_spec().field(key) else {
        return false;
    };
    let above_zero = field
        .range
        .as_ref()
        .and_then(|r| r.get("min"))
        .and_then(Value::as_f64)
        .is_some_and(|min| min > 0.0);
    let each = (field.size / field.count.unwrap_or(1).max(1)).max(1);
    let stored_zero = bytes
        .get(*offset..*offset + each)
        .is_some_and(|b| b.iter().all(|&x| x == 0));
    code == "value" && above_zero && stored_zero
}

/// The difference between the findings of the two paths, `None` when they are equal in order once the K1 findings that
/// jayt lacks are set aside. A finding of jayt that the kit lacks is always a difference.
fn difference_of(bytes: &[u8], kit: &[KitFinding], core: &[Row]) -> Option<String> {
    let mut spare = core.to_vec();
    let k: Vec<&Row> = kit
        .iter()
        .filter(|f| match spare.iter().position(|x| *x == f.row) {
            Some(i) => {
                spare.remove(i);
                true
            }
            None => !is_k1(bytes, f),
        })
        .map(|f| &f.row)
        .collect();
    if k.iter().copied().eq(core) {
        return None;
    }
    let at = k
        .iter()
        .zip(core)
        .position(|(a, b)| *a != b)
        .unwrap_or(k.len().min(core.len()));
    Some(format!(
        "first difference at finding {at}: kit {:?}, jayt {:?} ({} and {} findings)",
        k.get(at),
        core.get(at),
        k.len(),
        core.len()
    ))
}

fn kit_findings(findings: &[rigpack_codec::Finding]) -> Vec<KitFinding> {
    findings
        .iter()
        .map(|f| KitFinding {
            row: (
                f.code.clone(),
                format!("{:?}", f.severity).to_lowercase(),
                f.offset,
                f.region.clone(),
            ),
            message: f.message.clone(),
        })
        .collect()
}

fn core_rows(findings: &[jayt_core::Finding]) -> Vec<Row> {
    findings
        .iter()
        .map(|f| {
            (
                f.code.clone(),
                format!("{:?}", f.severity).to_lowercase(),
                f.offset,
                f.region.clone(),
            )
        })
        .collect()
}

fn findings_difference(bytes: &[u8]) -> Option<String> {
    let core = jayt_core::check_report(bytes);
    let kit = KIT.check(bytes);
    let (kit, core) = match (kit, core) {
        (Ok(k), Ok(c)) => (k, c),
        (Err(_), Err(_)) => return None,
        (Ok(_), Err(e)) => return Some(format!("the kit checks, jayt refuses: {e}")),
        (Err(e), Ok(_)) => return Some(format!("jayt checks, the kit refuses: {e}")),
    };
    difference_of(
        bytes,
        &kit_findings(&kit.findings),
        &core_rows(&core.findings),
    )
}

fn run(folder: &str, difference: fn(&[u8]) -> Option<String>) {
    let files = pack_files(folder);
    let mut compared = 0;
    let mut failures = Vec::new();
    for (name, bytes) in &files {
        if let Some(d) = difference(bytes) {
            failures.push(format!("{name}: {d}"));
        }
        compared += 1;
    }
    assert_eq!(compared, files.len(), "{folder}: a file was not compared");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn every_image_gives_the_documents_info_and_bytes_of_the_core() {
    run("files", compare_file);
    run("check", compare_file);
}

#[test]
fn every_image_gives_the_findings_of_the_core() {
    run("files", findings_difference);
    run("check", findings_difference);
}

/// The set-aside step removes a K1 finding and keeps everything else.
#[test]
fn the_set_aside_step_removes_k1_only() {
    let spec = ftx1_spec();
    let field = spec
        .fields
        .iter()
        .find(|f| {
            f.count.is_none()
                && f.range
                    .as_ref()
                    .and_then(|r| r["min"].as_f64())
                    .is_some_and(|m| m > 0.0)
        })
        .expect("a field whose range starts above 0");
    let finding = |code: &str, value: u8| KitFinding {
        row: (code.into(), "error".into(), Some(0), "r".into()),
        message: format!("{}: {value} is outside its range", field.key),
    };
    let zeros = vec![0u8; 8];
    let ones = vec![1u8; 8];
    assert_eq!(difference_of(&zeros, &[finding("value", 0)], &[]), None);
    // a stored value other than 0, another code, and a finding of jayt that the kit lacks
    assert!(difference_of(&ones, &[finding("value", 0)], &[]).is_some());
    assert!(difference_of(&ones, &[finding("value", 1)], &[]).is_some());
    assert!(difference_of(&zeros, &[finding("unknown-bytes", 0)], &[]).is_some());
    assert!(difference_of(&zeros, &[], &[finding("value", 0).row]).is_some());
}
