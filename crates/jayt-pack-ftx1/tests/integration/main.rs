//! Integration tier (SPEC R22): the kit path through the FTX-1 pack against the jayt path of `jayt-core`.
//!
//! Every byte file in `conformance/files` and `conformance/check` is read. The format comes from
//! `jayt_core::check_report`. For each `ftx1_image` and `ftx1_adms` file the plain document, the lossless document, the
//! info facts, the rebuilt bytes (parse then build; lossless export then import; import of the plain document) and the
//! check findings of the kit path equal those of the jayt path. Each file has one outcome: compared, both refuse
//! (allowed only with a fatal jayt finding) or difference. Both paths agree on which files are `ftx1_adms`. Files of
//! other FTX-1 formats are counted per folder and printed as not covered yet; FT-3185 files are ignored.
//!
//! The findings are compared strictly, apart from the kit finding K1 of `SPEC.notes.md` (R26). Only this test sets it
//! aside, and only where jayt lacks it: a `value` finding of the kit for a stored 0 in a field whose range starts
//! above 0, at an offset inside the image.

use std::fs;
use std::ops::Range;
use std::path::PathBuf;

use jayt_pack_ftx1::{ftx1_spec, FTX1};
use rigpack_codec::{ExportMode, ExportOptions, ImportOptions, Kit};
use serde_json::Value;

#[path = "../../src/tally.rs"]
mod tally;
use tally::{tally, Outcome};

static KIT: Kit = Kit::new(&[&FTX1]);

const IMAGE: &str = "ftx1_image";
const ADMS: &str = "ftx1_adms";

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

/// The files of the pack's formats in a folder; the files of other FTX-1 formats are counted and printed.
fn pack_files(folder: &str) -> Vec<(String, Vec<u8>)> {
    let mut files = Vec::new();
    let mut others = 0;
    for (name, bytes) in byte_files(folder) {
        match format_of(&bytes).as_deref() {
            Some(IMAGE | ADMS) => files.push((name, bytes)),
            Some(f) if f.starts_with("ftx1_") => others += 1,
            _ => {}
        }
    }
    println!(
        "{folder}: {} files of the pack's formats; {others} files of other FTX-1 formats are not covered yet",
        files.len()
    );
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

/// Compare the two paths for one file.
fn compare_file(bytes: &[u8]) -> Outcome {
    let core = jayt_core::parse(bytes);
    let kit = KIT.parse(bytes);
    let (kit, core) = match (kit, core) {
        (Ok(k), Ok(c)) => (k, c),
        (Err(_), Err(_)) => return Outcome::BothRefuse,
        (Ok(_), Err(e)) => {
            return Outcome::Difference(format!("the kit parses, jayt refuses: {e}"))
        }
        (Err(e), Ok(_)) => {
            return Outcome::Difference(format!("jayt parses, the kit refuses: {e}"))
        }
    };
    match steps(bytes, &kit, &core) {
        Ok(()) => Outcome::Compared,
        Err(d) => Outcome::Difference(d),
    }
}

/// The steps of the comparison of a file that both paths parse.
fn steps(
    bytes: &[u8],
    kit: &rigpack_codec::Parsed,
    core: &jayt_core::Parsed,
) -> Result<(), String> {
    let export = |mode, core_mode| -> Result<Value, String> {
        let k = kit
            .export(ExportOptions { mode })
            .map_err(|e| e.to_string())?;
        let c = core_doc(bytes, core_mode)?;
        if k != c {
            return Err(format!("{mode:?} document differs: {k} / {c}"));
        }
        if k.get("pack").is_some() {
            return Err("a document has a `pack` key".into());
        }
        Ok(k)
    };
    let plain = export(ExportMode::Plain, jayt_core::ExportMode::Plain)?;
    let lossless = export(ExportMode::Lossless, jayt_core::ExportMode::Lossless)?;
    if kit.info().map_err(|e| e.to_string())? != core.info().map_err(|e| e.to_string())? {
        return Err("info differs".into());
    }
    let same = |what: &str, got: Vec<u8>, want: &[u8]| {
        if got == want {
            Ok(())
        } else {
            Err(format!("{what}: {}", first_difference(&got, want)))
        }
    };
    let built = KIT
        .build(kit)
        .map_err(|e| format!("the kit refuses to build: {e}"))?;
    same("the kit's build is not the input", built, bytes)?;
    let built = core
        .build()
        .map_err(|e| format!("jayt refuses to build: {e}"))?;
    same("jayt's build is not the input", built, bytes)?;
    let back = KIT
        .import(&lossless, &ImportOptions::default())
        .map_err(|e| format!("lossless import refused: {e}"))?;
    same("lossless import is not the input", back, bytes)?;
    let k = KIT.import(&plain, &ImportOptions::default());
    let c = jayt_core::import(&plain, jayt_core::ImportOptions::default());
    match (k, c) {
        (Ok(k), Ok(c)) => same("plain import differs", k, &c),
        // a bare image: jayt fills from built-in defaults, which the pack does not have (rule `template_free`)
        (Err(_), _) if plain["source"]["format"] == IMAGE => Ok(()),
        (k, c) => Err(format!(
            "plain import: the kit {:?}, jayt {:?}",
            k.map(|b| b.len()).map_err(|e| e.to_string()),
            c.map(|b| b.len()).map_err(|e| e.to_string())
        )),
    }
}

/// `(code, severity, offset, region)` of each finding, in order.
type Row = (String, String, Option<usize>, String);

/// A finding of the kit path: the compared row, and the message that names the field of a `value` finding.
struct KitFinding {
    row: Row,
    message: String,
}

/// Where the radio image of a file is: in a container from the facts of jayt's document, else the whole file.
fn image_range(bytes: &[u8]) -> Range<usize> {
    if format_of(bytes).as_deref() != Some(ADMS) {
        return 0..bytes.len();
    }
    let Ok(doc) = core_doc(bytes, jayt_core::ExportMode::Plain) else {
        return 0..0;
    };
    let c = &doc["vendor"]["adms19"]["container"];
    let at = c["image_offset"].as_u64().unwrap_or(0) as usize;
    at..at + c["image_length"].as_u64().unwrap_or(0) as usize
}

/// K1: a `value` finding for a stored 0 in a field whose range starts above 0. The range comes from the spec and the
/// stored bytes from the file.
fn is_k1(bytes: &[u8], image: &Range<usize>, f: &KitFinding) -> bool {
    let (code, _, Some(offset), _) = &f.row else {
        return false;
    };
    if !image.contains(offset) {
        return false;
    }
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
    let image = image_range(bytes);
    let mut spare = core.to_vec();
    let k: Vec<&Row> = kit
        .iter()
        .filter(|f| match spare.iter().position(|x| *x == f.row) {
            Some(i) => {
                spare.remove(i);
                true
            }
            None => !is_k1(bytes, &image, f),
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
                if f.rule.starts_with("adms_") {
                    format!("{}:{}", f.region, f.rule)
                } else {
                    f.region.clone()
                },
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
                if f.rule.starts_with("adms_") {
                    format!("{}:{}", f.region, f.rule)
                } else {
                    f.region.clone()
                },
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

/// Has the jayt path a fatal finding for the file?
fn has_fatal(bytes: &[u8]) -> bool {
    jayt_core::check_report(bytes).is_ok_and(|r| {
        r.findings.iter().any(|f| {
            ftx1_spec()
                .check_rule(&f.rule)
                .is_some_and(|rule| rule.fatal)
        })
    })
}

fn run(folder: &str) -> (usize, usize) {
    let results: Vec<_> = pack_files(folder)
        .into_iter()
        .map(|(name, bytes)| (name, compare_file(&bytes), has_fatal(&bytes)))
        .collect();
    let (compared, refused) = tally(&results).unwrap_or_else(|e| panic!("{e}"));
    println!("{folder}: {compared} compared, {refused} refused by both");
    (compared, refused)
}

#[test]
fn every_file_gives_the_documents_info_and_bytes_of_the_core() {
    let (compared, refused) = run("files");
    assert!(compared >= 9, "files: {compared} compared");
    assert_eq!(refused, 0);
    assert_eq!(run("check"), (10, 1));
}

#[test]
fn every_file_gives_the_findings_of_the_core() {
    for folder in ["files", "check"] {
        let failures: Vec<String> = pack_files(folder)
            .iter()
            .filter_map(|(name, bytes)| findings_difference(bytes).map(|d| format!("{name}: {d}")))
            .collect();
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

/// The pack and jayt agree on which files are ADMS containers, and on their layout.
#[test]
fn both_paths_detect_the_same_containers() {
    let mut containers = 0;
    for folder in ["files", "check"] {
        for (name, bytes) in byte_files(folder) {
            let of = |format: String, layout: String| (format == ADMS).then_some(layout);
            let kit = jayt_pack_ftx1::detect(&bytes)
                .ok()
                .and_then(|d| of(d.format, d.layout));
            let core = jayt_core::detect(&bytes)
                .ok()
                .and_then(|d| of(d.format, d.layout));
            assert_eq!(kit, core, "{name}");
            containers += usize::from(core.is_some());
        }
    }
    assert!(containers >= 20, "{containers} containers");
}

/// Without the set-aside, each container has the documented number of K1 findings (`SPEC.notes.md`).
#[test]
fn the_number_of_k1_findings_per_container_is_the_documented_one() {
    let mut containers = 0;
    for (name, bytes) in pack_files("files") {
        if format_of(&bytes).as_deref() != Some(ADMS) {
            continue;
        }
        let image = image_range(&bytes);
        let kit = KIT.check(&bytes).unwrap();
        let k1 = kit_findings(&kit.findings)
            .iter()
            .filter(|f| is_k1(&bytes, &image, f))
            .count();
        assert_eq!(k1, 1308, "{name}");
        containers += 1;
    }
    assert_eq!(containers, 9);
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
