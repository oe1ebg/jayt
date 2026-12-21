//! Integration tier (SPEC R22): the kit path through the FTX-1 pack against the jayt path of `jayt-core`.
//!
//! Every byte file in `conformance/files` and `conformance/check` is read. The format comes from
//! `jayt_core::check_report`. For each `ftx1_image` and `ftx1_adms` file the plain document, the lossless document, the
//! info facts, the rebuilt bytes (parse then build; lossless export then import; import of the plain document) and the
//! check findings of the kit path equal those of the jayt path. Each file has one outcome: compared, both refuse
//! (allowed only with a fatal jayt finding) or difference. Both paths agree on which files are `ftx1_adms`. Files of
//! other FTX-1 formats are in the same comparison: the test `every_ftx1_file_is_covered` fails for any FTX-1 file that is
//! neither compared nor refused by both paths with a jayt finding that explains it; FT-3185 files are ignored.
//!
//! The same comparison runs for the `ftx1_sd` files, with two differences: parse then build and the lossless import
//! are compared with the bytes that jayt builds (and are the file when jayt's are), because both paths write the
//! canonical banner and the canonical length field; and a refusal by both paths is explained by an error finding of
//! jayt, not only by a fatal one (a wrong checksum and a wrong kind are errors that do not end the check).
//!
//! The findings are compared strictly, with two exceptions, the kit findings K1 and K8 of `SPEC.notes.md` (R26). Only
//! this test sets them aside. K1, only where jayt lacks it: a `value` finding of the kit for a stored 0 in a field
//! whose range starts above 0, at an offset inside the image (inside the plain body of a microSD file, where the
//! stored bytes are read after removing the key). K8 (owner decision 2026-12-20): one `round-trip` error finding at
//! offset 520, in the one memory-list fixture with non-canonical banner spacing, and nowhere else; the test fails
//! unless exactly one K8 finding is set aside across the whole corpus.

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
const SD: &str = "ftx1_sd";
const RT: &str = "ftx1_rt";
/// The length of the banner of a microSD file: the body, and the stored bytes of the copies, start there.
const SD_BANNER: usize = 576;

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

/// The files of the given formats in a folder.
fn files_of(folder: &str, formats: &[&str]) -> Vec<(String, Vec<u8>)> {
    byte_files(folder)
        .into_iter()
        .filter(|(_, bytes)| format_of(bytes).is_some_and(|f| formats.contains(&f.as_str())))
        .collect()
}

/// Does the name of a file say FTX-1?
fn name_says_ftx1(name: &str) -> bool {
    let lower = name.rsplit('/').next().unwrap_or(name).to_ascii_lowercase();
    lower.contains("ftx1") || lower.contains("ftx-1")
}

/// The set to cover: every byte file of a folder whose jayt format says FTX-1 or whose name does, so a file that no
/// format places is in the set, too.
fn ftx1_files(folder: &str) -> Vec<(String, Vec<u8>)> {
    byte_files(folder)
        .into_iter()
        .filter(|(name, bytes)| {
            name_says_ftx1(name) || format_of(bytes).is_some_and(|f| f.starts_with("ftx1_"))
        })
        .collect()
}

/// The names of the files that the comparison covers neither by comparing nor by a refusal of both paths that a jayt
/// finding explains. Each row is `(name, outcome, a jayt finding explains a refusal)`.
fn uncovered(rows: &[(String, Outcome, bool)]) -> Vec<String> {
    rows.iter()
        .filter(|(_, o, explained)| match o {
            Outcome::Compared => false,
            Outcome::BothRefuse => !explained,
            _ => true,
        })
        .map(|(name, _, _)| name.clone())
        .collect()
}

/// The coverage of a folder: `(FTX-1 files, compared, refused by both)`. An uncovered file fails.
fn cover(folder: &str) -> (usize, usize, usize) {
    let rows: Vec<_> = ftx1_files(folder)
        .into_iter()
        .map(|(name, bytes)| {
            let explained = if format_of(&bytes).as_deref() == Some(SD) {
                has_error(&bytes)
            } else {
                has_fatal(&bytes)
            };
            (name, compare_file(&bytes), explained)
        })
        .collect();
    let missed = uncovered(&rows);
    assert!(
        missed.is_empty(),
        "{folder}: FTX-1 files not covered: {missed:?}"
    );
    let compared = rows
        .iter()
        .filter(|r| matches!(r.1, Outcome::Compared))
        .count();
    (rows.len(), compared, rows.len() - compared)
}

/// The files of the image and container formats in a folder.
fn pack_files(folder: &str) -> Vec<(String, Vec<u8>)> {
    files_of(folder, &[IMAGE, ADMS])
}

/// The files of the microSD format in a folder.
fn sd_files(folder: &str) -> Vec<(String, Vec<u8>)> {
    files_of(folder, &[SD])
}

/// The files of the RT document format in a folder.
fn rt_files(folder: &str) -> Vec<(String, Vec<u8>)> {
    files_of(folder, &[RT])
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

/// The path of the first difference of two JSON values, with both values (cut short).
fn json_difference(path: &str, a: &Value, b: &Value) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (k, v) in x {
                match y.get(k) {
                    Some(w) => {
                        if let Some(d) = json_difference(&format!("{path}.{k}"), v, w) {
                            return Some(d);
                        }
                    }
                    None => return Some(format!("{path}.{k}: only in the kit's")),
                }
            }
            y.keys()
                .find(|k| !x.contains_key(*k))
                .map(|k| format!("{path}.{k}: only in jayt's"))
        }
        (Value::Array(x), Value::Array(y)) => {
            for (i, (v, w)) in x.iter().zip(y).enumerate() {
                if let Some(d) = json_difference(&format!("{path}[{i}]"), v, w) {
                    return Some(d);
                }
            }
            (x.len() != y.len()).then(|| format!("{path}: lengths {} and {}", x.len(), y.len()))
        }
        _ if a == b => None,
        _ => {
            let cut = |v: &Value| v.to_string().chars().take(80).collect::<String>();
            Some(format!("{path}: kit {}, jayt {}", cut(a), cut(b)))
        }
    }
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
            return Err(format!(
                "{mode:?} document differs at {}",
                json_difference("$", &k, &c).unwrap_or_default()
            ));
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
    let is_sd = kit.detected().format == SD;
    let built = KIT
        .build(kit)
        .map_err(|e| format!("the kit refuses to build: {e}"))?;
    let core_built = core
        .build()
        .map_err(|e| format!("jayt refuses to build: {e}"))?;
    let back = KIT
        .import(&lossless, &ImportOptions::default())
        .map_err(|e| format!("lossless import refused: {e}"))?;
    if is_sd {
        // both paths write the canonical banner, and import writes the canonical length field of a MENU file
        let core_back = jayt_core::import(&lossless, jayt_core::ImportOptions::default())
            .map_err(|e| format!("jayt refuses the lossless import: {e}"))?;
        same("the kit's build is not jayt's", built, &core_built)?;
        same("the kit's lossless import is not jayt's", back, &core_back)?;
    } else {
        same("the kit's build is not the input", built, bytes)?;
        same("jayt's build is not the input", core_built, bytes)?;
        same("lossless import is not the input", back, bytes)?;
    }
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
    match format_of(bytes).as_deref() {
        Some(SD) => return SD_BANNER..bytes.len(),
        Some(RT) => {
            // the embedded image: its offset and length are facts of jayt's info
            let Ok(info) = jayt_core::parse(bytes).and_then(|p| p.info()) else {
                return 0..0;
            };
            let at = info["image_offset"].as_u64().unwrap_or(0) as usize;
            return at..at + info["image_length"].as_u64().unwrap_or(0) as usize;
        }
        Some(ADMS) => {}
        _ => return 0..bytes.len(),
    }
    let Ok(doc) = core_doc(bytes, jayt_core::ExportMode::Plain) else {
        return 0..0;
    };
    let c = &doc["vendor"]["adms19"]["container"];
    let at = c["image_offset"].as_u64().unwrap_or(0) as usize;
    at..at + c["image_length"].as_u64().unwrap_or(0) as usize
}

/// The bytes as the spec's offsets see them: the file itself, and for a microSD file the plain body (the key removed)
/// after the banner, so that a file offset still indexes the stored value.
fn stored_view(bytes: &[u8]) -> Vec<u8> {
    if format_of(bytes).as_deref() != Some(SD) {
        return bytes.to_vec();
    }
    let codec = jayt_core::format::ftx1_sd::Codec::load(jayt_core::spec::spec().unwrap()).unwrap();
    let mut out = bytes[..SD_BANNER].to_vec();
    out.extend(codec.decrypt(&bytes[SD_BANNER..]));
    out
}

/// K1: a `value` finding for a stored 0 in a field whose range starts above 0. The range comes from the spec and the
/// stored bytes from the file.
fn is_k1(plain: &[u8], image: &Range<usize>, f: &KitFinding) -> bool {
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
    let stored_zero = plain
        .get(*offset..*offset + each)
        .is_some_and(|b| b.iter().all(|&x| x == 0));
    code == "value" && above_zero && stored_zero
}

/// The only file with the K8 difference: the memory-list file whose banner has non-canonical spacing.
const K8_FILE: &str = "ftx1_sd_memlist_banner_spacing.dat";

/// K8 (owner decision 2026-12-19): the kit's generic round trip reports one error at offset 520 for the banner that
/// jayt writes in canonical form. Only that one finding, only in the named file.
fn is_k8(name: &str, f: &KitFinding) -> bool {
    name.ends_with(K8_FILE) && f.row.0 == "round-trip" && f.row.1 == "error" && f.row.2 == Some(520)
}

/// The difference between the findings of the two paths, `None` when they are equal in order once the K1 findings that
/// jayt lacks and the one K8 finding are set aside. A finding of jayt that the kit lacks is always a difference.
fn difference_of(name: &str, bytes: &[u8], kit: &[KitFinding], core: &[Row]) -> Option<String> {
    compare_findings(name, bytes, kit, core).0
}

/// The difference of `difference_of`, and the number of K8 findings that were set aside to reach it.
fn compare_findings(
    name: &str,
    bytes: &[u8],
    kit: &[KitFinding],
    core: &[Row],
) -> (Option<String>, usize) {
    let image = image_range(bytes);
    let plain = stored_view(bytes);
    let mut spare = core.to_vec();
    let mut k8_left = 1;
    let k: Vec<&Row> = kit
        .iter()
        .filter(|f| match spare.iter().position(|x| *x == f.row) {
            Some(i) => {
                spare.remove(i);
                true
            }
            None if is_k8(name, f) && k8_left > 0 => {
                k8_left -= 1;
                false
            }
            None => !is_k1(&plain, &image, f),
        })
        .map(|f| &f.row)
        .collect();
    let set_aside = 1 - k8_left;
    if k.iter().copied().eq(core) {
        return (None, set_aside);
    }
    let at = k
        .iter()
        .zip(core)
        .position(|(a, b)| *a != b)
        .unwrap_or(k.len().min(core.len()));
    let message = format!(
        "first difference at finding {at}: kit {:?}, jayt {:?} ({} and {} findings)",
        k.get(at),
        core.get(at),
        k.len(),
        core.len()
    );
    (Some(message), set_aside)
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

fn findings_difference(name: &str, bytes: &[u8]) -> (Option<String>, usize) {
    let core = jayt_core::check_report(bytes);
    let kit = KIT.check(bytes);
    let (kit, core) = match (kit, core) {
        (Ok(k), Ok(c)) => (k, c),
        (Err(_), Err(_)) => return (None, 0),
        (Ok(_), Err(e)) => return (Some(format!("the kit checks, jayt refuses: {e}")), 0),
        (Err(e), Ok(_)) => return (Some(format!("jayt checks, the kit refuses: {e}")), 0),
    };
    compare_findings(
        name,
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

/// Has the jayt path an error finding for the file? (A refusal of a microSD file by both paths is explained by an
/// error finding that is not fatal: a wrong checksum or a wrong kind.)
fn has_error(bytes: &[u8]) -> bool {
    jayt_core::check_report(bytes).is_ok_and(|r| {
        r.findings
            .iter()
            .any(|f| f.severity == jayt_core::Severity::Error)
    })
}

fn run(folder: &str) -> (usize, usize) {
    tally_of(folder, pack_files(folder), has_fatal)
}

fn run_rt(folder: &str) -> (usize, usize) {
    tally_of(folder, rt_files(folder), has_fatal)
}

fn run_sd(folder: &str) -> (usize, usize) {
    tally_of(folder, sd_files(folder), has_error)
}

fn tally_of(
    folder: &str,
    files: Vec<(String, Vec<u8>)>,
    explains: fn(&[u8]) -> bool,
) -> (usize, usize) {
    let results: Vec<_> = files
        .into_iter()
        .map(|(name, bytes)| (name, compare_file(&bytes), explains(&bytes)))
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

/// The microSD files: each is compared, or both paths refuse it (REQ-7).
#[test]
fn every_sd_file_gives_the_documents_info_and_bytes_of_the_core() {
    assert_eq!(run_sd("files"), (11, 0));
    assert_eq!(run_sd("check"), (12, 5));
}

/// The RT document files: each is compared (documents, info, build, lossless import and plain import), or both paths
/// refuse it, and a refusal is explained by a fatal finding of jayt.
#[test]
fn every_rt_file_gives_the_documents_and_info_of_the_core() {
    assert_eq!(run_rt("files"), (10, 0));
    assert_eq!(run_rt("check"), (14, 1));
}

/// Every FTX-1 byte file of the corpus is covered (REQ-8): compared, or refused by both paths with a jayt finding.
#[test]
fn every_ftx1_file_is_covered() {
    assert_eq!(cover("files"), (37, 37, 0));
    assert_eq!(cover("check"), (43, 36, 7));
}

/// The coverage step names an uncovered file and passes when every file is covered.
#[test]
fn the_coverage_step_names_an_uncovered_file() {
    let row = |name: &str, o: Outcome, explained: bool| (name.to_owned(), o, explained);
    let all = [
        row("a", Outcome::Compared, false),
        row("b", Outcome::BothRefuse, true),
    ];
    assert!(uncovered(&all).is_empty());
    let one = [
        row("a", Outcome::Compared, false),
        row("lost", Outcome::Skipped, true),
    ];
    assert_eq!(uncovered(&one), vec!["lost".to_owned()]);
    let unexplained = [row("c", Outcome::BothRefuse, false)];
    assert_eq!(uncovered(&unexplained), vec!["c".to_owned()]);
    assert_eq!(
        uncovered(&[row("d", Outcome::Difference("x".into()), true)]),
        vec!["d".to_owned()]
    );
    assert!(name_says_ftx1("check/ftx1_rt_x.FTX1") && name_says_ftx1("files/a.FTX-1"));
    assert!(!name_says_ftx1("check/ft3185_rt_x.FT3185"));
}

#[test]
fn every_file_gives_the_findings_of_the_core() {
    let mut k8_total = 0;
    for folder in ["files", "check"] {
        let mut failures: Vec<String> = Vec::new();
        for (name, bytes) in pack_files(folder)
            .iter()
            .chain(sd_files(folder).iter())
            .chain(rt_files(folder).iter())
        {
            let (difference, k8) = findings_difference(name, bytes);
            k8_total += k8;
            if let Some(d) = difference {
                failures.push(format!("{name}: {d}"));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
    // K8 is set aside exactly once in the whole corpus: if the kit stops reporting it, or reports it again, look again.
    assert_eq!(k8_total, 1, "K8 findings set aside across the corpus");
}

/// The pack and jayt agree on which files are RT documents, and on their layout; a file that jayt places in no FTX-1
/// format, or in an FT-3185 format, is no RT document of the pack.
#[test]
fn both_paths_detect_the_same_rt_files() {
    let mut rt = 0;
    for folder in ["files", "check"] {
        for (name, bytes) in byte_files(folder) {
            let of = |format: String, layout: String| (format == RT).then_some(layout);
            let kit = jayt_pack_ftx1::detect(&bytes)
                .ok()
                .and_then(|d| of(d.format, d.layout));
            let core = jayt_core::detect(&bytes)
                .ok()
                .and_then(|d| of(d.format, d.layout));
            assert_eq!(kit, core, "{name}");
            rt += usize::from(core.is_some());
            // loose identification: the kit's check names the format that jayt's check names
            let core_format = jayt_core::check_report(&bytes).ok().and_then(|r| r.format);
            if core_format.as_deref() == Some(RT) {
                let kit_format = KIT.check(&bytes).ok().and_then(|r| r.format);
                assert_eq!(kit_format.as_deref(), Some(RT), "{name}");
            }
        }
    }
    assert_eq!(rt, 24, "RT documents that both paths detect");
}

/// No file is detected as the plain body `ftx1_sd_body`; the pack and jayt agree on which files are microSD files,
/// and on their layout and detection by the banner (loose identification included).
#[test]
fn both_paths_detect_the_same_sd_files() {
    let mut sd = 0;
    for folder in ["files", "check"] {
        for (name, bytes) in byte_files(folder) {
            let of = |format: String, layout: String| (format == SD).then_some(layout);
            let kit = jayt_pack_ftx1::detect(&bytes)
                .ok()
                .and_then(|d| of(d.format, d.layout));
            let core = jayt_core::detect(&bytes)
                .ok()
                .and_then(|d| of(d.format, d.layout));
            assert_eq!(kit, core, "{name}");
            sd += usize::from(core.is_some());
            if let Ok(d) = jayt_pack_ftx1::detect(&bytes) {
                assert_ne!(d.format, "ftx1_sd_body", "{name}");
            }
            // loose identification: the kit's check names the format that jayt's check names, for the microSD files
            let core_format = jayt_core::check_report(&bytes).ok().and_then(|r| r.format);
            if core_format.as_deref() == Some(SD) {
                let kit_format = KIT.check(&bytes).ok().and_then(|r| r.format);
                assert_eq!(kit_format.as_deref(), Some(SD), "{name}");
            }
        }
    }
    assert!(sd >= 20, "{sd} microSD files");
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
    assert_eq!(difference_of("", &zeros, &[finding("value", 0)], &[]), None);
    // a stored value other than 0, another code, and a finding of jayt that the kit lacks
    assert!(difference_of("", &ones, &[finding("value", 0)], &[]).is_some());
    assert!(difference_of("", &ones, &[finding("value", 1)], &[]).is_some());
    assert!(difference_of("", &zeros, &[finding("unknown-bytes", 0)], &[]).is_some());
    assert!(difference_of("", &zeros, &[], &[finding("value", 0).row]).is_some());
}

/// A K1-like finding at another offset is no set-aside: the step names only the conditions of K1 and the mapped offset.
#[test]
fn a_finding_at_another_offset_is_not_set_aside() {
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
    let at = |offset: usize| KitFinding {
        row: ("value".into(), "error".into(), Some(offset), "r".into()),
        message: format!("{}: 0 is outside its range", field.key),
    };
    let zeros = vec![0u8; 8];
    // offset 0 is inside the whole file range of a plain image; an offset beyond the bytes is outside it
    assert_eq!(difference_of("", &zeros, &[at(0)], &[]), None);
    assert!(difference_of("", &zeros, &[at(8)], &[]).is_some());
    // a finding without an offset is never set aside
    let none = KitFinding {
        row: ("value".into(), "error".into(), None, "r".into()),
        message: at(0).message,
    };
    assert!(difference_of("", &zeros, &[none], &[]).is_some());
}

/// K8 sets aside exactly one round-trip error at offset 520, in the named file only.
#[test]
fn the_k8_set_aside_is_narrow() {
    let k8 = |offset: usize| KitFinding {
        row: (
            "round-trip".into(),
            "error".into(),
            Some(offset),
            "r".into(),
        ),
        message: String::new(),
    };
    let zeros = vec![0u8; 8];
    assert_eq!(difference_of(K8_FILE, &zeros, &[k8(520)], &[]), None);
    assert!(difference_of(K8_FILE, &zeros, &[k8(520), k8(520)], &[]).is_some());
    assert!(difference_of(K8_FILE, &zeros, &[k8(521)], &[]).is_some());
    assert!(difference_of("other.dat", &zeros, &[k8(520)], &[]).is_some());
}
