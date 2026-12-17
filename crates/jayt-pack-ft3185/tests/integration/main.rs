//! Integration tier (SPEC R22): the kit path through the FT-3185 pack against the jayt path of `jayt-core`.
//!
//! Every byte file in `conformance/files` and `conformance/check` is read. The format comes from
//! `jayt_core::check_report`. For each file of an FT-3185 format the plain document, the lossless document, the info
//! facts, the rebuilt bytes (parse then build; lossless export then import) and the check findings of the kit path equal
//! those of the jayt path. A file that one path parses and the other refuses is a difference. A file of an FT-3185
//! format that the pack does not have fails the test; FTX-1 files are ignored. A test fails when a folder holds fewer
//! files of a format than it did when the test was written, and when such a file is not compared.
//!
//! The findings are compared strictly, apart from the three kit findings of `SPEC.notes.md` (R26). Only this test sets
//! them aside, and only where jayt lacks them, in a bare image, in an RT document and the image it embeds, and in the image inside a clone stream. An image
//! byte has its place in the file from the [`ImageMap`] of the file: the same offset, a shift, or the frame that carries
//! it.
//!
//! * K1: a `value` finding for a stored 0 in a field whose range starts above 0.
//! * K2: a `known-undecoded` finding at the byte of the undecoded range [`K2_RANGE`].
//! * K3: a `value` finding (range or enum) at element 2 or later of a field with `count` of 2 or more, when both paths
//!   have a `value` finding at an earlier element of the same field in the same record.

use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;

use jayt_pack_ft3185::{ft3185_spec, FT3185};
use rigpack_codec::check::accounting::{account, spec_regions, Mount};
use rigpack_codec::{Ctx, ExportMode, ExportOptions, ImportOptions, Kit, Pack};
use rigpack_spec::{Field, Spec};
use serde_json::Value;

static KIT: Kit = Kit::new(&[&FT3185]);

use wire::START;

const IMAGE: &str = "ft3185_image";
const RT: &str = "ft3185_rt";
const WIRE: &str = "ft3185_wire";

/// The undecoded range of K2: the bits of a byte that a derived field covers.
const K2_RANGE: &str = "ft3185_image.backup_byte_59_byte_59_other";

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

/// Whether a file that jayt places in `format` is compared: every FT-3185 format is, and one that the pack does not
/// have is an error.
fn compared(name: &str, format: Option<&str>) -> Result<bool, String> {
    let Some(format) = format.filter(|f| f.starts_with("ft3185_")) else {
        return Ok(false);
    };
    if FT3185.formats().iter().any(|f| f.key() == format) {
        Ok(true)
    } else {
        Err(format!("{name}: the pack has no format {format}"))
    }
}

/// The FT-3185 files of a folder.
fn pack_files(folder: &str) -> Vec<(String, String, Vec<u8>)> {
    let mut files = Vec::new();
    for (name, bytes) in byte_files(folder) {
        let format = format_of(&bytes);
        if compared(&name, format.as_deref()).unwrap_or_else(|e| panic!("{e}")) {
            files.push((format.expect("a compared file has a format"), name, bytes));
        }
    }
    let count = |f: &str| files.iter().filter(|x| x.0 == f).count();
    println!(
        "{folder}: {} ft3185_image, {} ft3185_rt and {} ft3185_wire files compared",
        count(IMAGE),
        count(RT),
        count(WIRE)
    );
    let floors = if folder == "files" {
        [(IMAGE, 7), (RT, 4), (WIRE, 1)]
    } else {
        [(IMAGE, 13), (RT, 15), (WIRE, 17)]
    };
    for (format, floor) in floors {
        assert!(count(format) >= floor, "{folder}: {format} files missing");
    }
    files
}

#[test]
fn a_file_of_a_format_that_the_pack_does_not_have_fails_the_selection() {
    assert!(compared("a", Some("ft3185_demo")).is_err());
    for format in [IMAGE, RT, WIRE] {
        assert_eq!(compared("a", Some(format)), Ok(true));
    }
    for format in [Some("ftx1_rt"), None] {
        assert_eq!(compared("a", format), Ok(false));
    }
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

/// A finding of the kit path: the compared row, and the message that tells which field a `value` finding names.
struct KitFinding {
    row: Row,
    message: String,
}

/// Where the image bytes of a file are.
enum ImageMap {
    /// A bare image: the same offset.
    Bare,
    /// An RT document: the image starts at this offset.
    Document(usize),
    /// A clone stream: `(image offset, length, file offset)` of the data of each frame.
    Stream(Vec<(usize, usize, usize)>),
}

impl ImageMap {
    fn of(bytes: &[u8]) -> ImageMap {
        let spec = ft3185_spec();
        let is_rt = spec
            .format(RT)
            .is_some_and(|f| f.layouts.iter().any(|l| l.size == bytes.len()));
        if is_rt {
            return ImageMap::Document(spec.region("ft3185_rt.image").expect("the image").offset);
        }
        // a bare image starts with the model code, a stream with its start frame
        if bytes.first() != Some(&START[0]) {
            return ImageMap::Bare;
        }
        // the frames that supply the image: inside it and over no earlier one
        let size = spec.format(IMAGE).expect("the image").layouts[0].size;
        let mut runs: Vec<(usize, usize, usize)> = Vec::new();
        let mut at = START.len();
        while let Some([0x54, l, high, low]) = bytes.get(at..at + 4) {
            let (Some(n), addr) = (
                usize::from(*l).checked_sub(3),
                usize::from(*high) << 8 | usize::from(*low),
            ) else {
                break;
            };
            if at + usize::from(*l) + 2 > bytes.len() {
                break;
            }
            if addr + n <= size && runs.iter().all(|r| addr + n <= r.0 || r.0 + r.1 <= addr) {
                runs.push((addr, n, at + 4));
            }
            at += usize::from(*l) + 2;
        }
        ImageMap::Stream(runs)
    }

    /// The place in the file of the image byte at `local`, `None` when the file does not carry it.
    fn file_offset(&self, local: usize) -> Option<usize> {
        match self {
            ImageMap::Bare => Some(local),
            ImageMap::Document(base) => Some(base + local),
            ImageMap::Stream(runs) => runs
                .iter()
                .find(|r| (r.0..r.0 + r.1).contains(&local))
                .map(|r| r.2 + local - r.0),
        }
    }

    /// The image offset of the file byte at `file`, `None` when it is no image byte.
    fn local(&self, file: usize) -> Option<usize> {
        match self {
            ImageMap::Bare => Some(file),
            ImageMap::Document(base) => file.checked_sub(*base),
            ImageMap::Stream(runs) => runs
                .iter()
                .find(|r| (r.2..r.2 + r.1).contains(&file))
                .map(|r| r.0 + file - r.2),
        }
    }
}

/// The offset in the image of the byte of [`K2_RANGE`], from the spec.
fn k2_offset() -> usize {
    let spec = ft3185_spec();
    let range = spec
        .undecoded
        .iter()
        .find(|u| u.key == K2_RANGE)
        .expect("the undecoded range of K2");
    let field = spec
        .field(range.field.as_deref().expect("a range placed by field"))
        .expect("the field of the range");
    let region = spec
        .regions
        .iter()
        .find(|r| r.format == IMAGE && r.record.as_deref() == Some(field.record.as_str()))
        .expect("the region of the record");
    region.offset + field.offset
}

/// K1: a `value` finding for a stored 0 in a field whose range starts above 0.
fn is_k1(bytes: &[u8], f: &KitFinding) -> bool {
    let (code, _, Some(offset), _) = &f.row else {
        return false;
    };
    let Some(key) = f.message.strip_suffix(": 0 is outside its range") else {
        return false;
    };
    let Some(field) = ft3185_spec().field(key) else {
        return false;
    };
    let above_zero = field
        .range
        .as_ref()
        .and_then(|r| r.get("min"))
        .and_then(Value::as_f64)
        .is_some_and(|min| min > 0.0);
    let each = (field.size / field.count.unwrap_or(1).max(1)).max(1);
    let map = ImageMap::of(bytes);
    let zero = |at: Option<usize>| at.and_then(|at| bytes.get(at)) == Some(&0);
    // in an RT document a record of the document itself lies outside the image
    // in a stream the byte is an element of the named field in the image: a frame header or another byte is not
    if matches!(map, ImageMap::Stream(_)) && !map.local(*offset).is_some_and(|l| in_field(field, l))
    {
        return false;
    }
    let stored_zero = match map.local(*offset) {
        Some(local) => (0..each).all(|i| zero(map.file_offset(local + i))),
        None => matches!(map, ImageMap::Document(_)) && (0..each).all(|i| zero(Some(offset + i))),
    };
    code == "value" && above_zero && stored_zero
}

/// Whether the image byte at `local` starts an element of `field` in a region of the image.
fn in_field(field: &Field, local: usize) -> bool {
    let spec = ft3185_spec();
    let count = field.count.unwrap_or(1).max(1);
    let each = field.size / count;
    spec.regions
        .iter()
        .filter(|r| r.format == IMAGE && r.record.as_deref() == Some(field.record.as_str()))
        .any(|r| {
            let size = spec.record(&field.record).map_or(0, |x| x.size);
            (0..r.count.unwrap_or(1))
                .any(|i| (0..count).any(|k| r.offset + i * size + field.offset + k * each == local))
        })
}

/// K2: a `known-undecoded` finding at the byte of [`K2_RANGE`].
fn is_k2(bytes: &[u8], f: &KitFinding) -> bool {
    let at = ImageMap::of(bytes).file_offset(k2_offset());
    f.row.0 == "known-undecoded" && at.is_some() && f.row.2 == at
}

/// Whether the message of a `value` finding of the kit is about `field`. A range message names the field; an enum
/// message names the enum only, so the caller also matches the offset.
fn names_field(f: &KitFinding, field: &Field) -> bool {
    let range = f.message.strip_prefix(&format!("{}: ", field.key));
    range.is_some_and(|m| m.ends_with(" is outside its range"))
        || field.enum_key.as_ref().is_some_and(|e| {
            f.message.starts_with("code ") && f.message.ends_with(&format!(" is not in enum {e}"))
        })
}

/// K3: a `value` finding at element 2 or later of an array field, when both paths have a `value` finding at an earlier
/// element of that field in the same record.
fn is_k3(spec: &Spec, map: &ImageMap, f: &KitFinding, kit: &[KitFinding], core: &[Row]) -> bool {
    let ("value", Some(offset)) = (f.row.0.as_str(), f.row.2) else {
        return false;
    };
    // whether both paths report the element at `at` of `field`
    let both = |field: &Field, at: usize| {
        kit.iter()
            .any(|e| e.row.0 == "value" && e.row.2 == Some(at) && names_field(e, field))
            && core.iter().any(|c| c.0 == "value" && c.2 == Some(at))
    };
    spec.regions.iter().any(|region| {
        // a region of the image lies where the map says; a record of an RT document at its file offset
        let place = |local: usize| match (region.format.as_str(), map) {
            (IMAGE, _) => map.file_offset(local),
            (RT, ImageMap::Document(_)) => Some(local),
            (RT, _) => None,
            _ => Some(local),
        };
        let Some(record) = region.record.as_deref().and_then(|r| spec.record(r)) else {
            return false;
        };
        (0..region.count.unwrap_or(1)).any(|i| {
            let start = region.offset + i * record.size;
            spec.record_fields(&record.key).into_iter().any(|field| {
                let count = field.count.unwrap_or(1);
                if count < 2 || !names_field(f, field) {
                    return false;
                }
                let each = field.size / count;
                let first = start + field.offset;
                (1..count).any(|k| {
                    place(first + k * each) == Some(offset)
                        && (0..k).any(|j| place(first + j * each).is_some_and(|at| both(field, at)))
                })
            })
        })
    })
}

/// The difference between the findings of the two paths, `None` when they are equal in order once the K1, K2 and K3
/// findings that jayt lacks are set aside. A finding of jayt that the kit lacks is always a difference.
fn difference_of(spec: &Spec, bytes: &[u8], kit: &[KitFinding], core: &[Row]) -> Option<String> {
    let mut spare = core.to_vec();
    let map = ImageMap::of(bytes);
    let k: Vec<&Row> = kit
        .iter()
        .filter(|f| match spare.iter().position(|x| *x == f.row) {
            Some(i) => {
                spare.remove(i);
                true
            }
            None => !(is_k1(bytes, f) || is_k2(bytes, f) || is_k3(spec, &map, f, kit, core)),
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

fn findings_difference(_name: &str, bytes: &[u8]) -> Option<String> {
    let core = jayt_core::check_report(bytes);
    let kit = KIT.check(bytes);
    let (kit, core) = match (kit, core) {
        (Ok(k), Ok(c)) => (k, c),
        (Err(_), Err(_)) => return None,
        (Ok(_), Err(e)) => return Some(format!("the kit checks, jayt refuses: {e}")),
        (Err(e), Ok(_)) => return Some(format!("jayt checks, the kit refuses: {e}")),
    };
    difference_of(
        ft3185_spec(),
        bytes,
        &kit_findings(&kit.findings),
        &core_rows(&core.findings),
    )
}

fn run(folder: &str, difference: fn(&str, &[u8]) -> Option<String>) {
    let files = pack_files(folder);
    let mut compared = 0;
    let mut failures = Vec::new();
    for (_, name, bytes) in &files {
        if let Some(d) = difference(name, bytes) {
            failures.push(format!("{name}: {d}"));
        }
        compared += 1;
    }
    assert_eq!(compared, files.len(), "{folder}: a file was not compared");
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn every_file_gives_the_documents_info_and_bytes_of_the_core() {
    run("files", compare_file);
    run("check", compare_file);
}

#[test]
fn every_file_gives_the_findings_of_the_core() {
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
    assert_eq!(keys, [IMAGE, RT, WIRE]);
}

/// A blank synthetic image with the model code.
fn blank_image() -> Vec<u8> {
    let mut b = vec![0u8; ft3185_spec().format(IMAGE).unwrap().layouts[0].size];
    b[..6].copy_from_slice(b"AH087N");
    b
}

/// The offsets of the findings with `code`, of the kit path and of the jayt path.
fn offsets_of(bytes: &[u8], code: &str) -> (Vec<usize>, Vec<usize>) {
    let kit = KIT.check(bytes).unwrap().findings;
    let core = jayt_core::check_report(bytes).unwrap().findings;
    (
        kit.iter()
            .filter(|f| f.code == code)
            .filter_map(|f| f.offset)
            .collect(),
        core.iter()
            .filter(|f| f.code == code)
            .filter_map(|f| f.offset)
            .collect(),
    )
}

/// The offset in the image of the first element of `ft3185.set_mode.pag_cdr`.
fn pag_cdr_offset() -> usize {
    let spec = ft3185_spec();
    let field = spec.field("ft3185.set_mode.pag_cdr").unwrap();
    let region = spec
        .regions
        .iter()
        .find(|r| r.key == "ft3185_image.set_mode")
        .unwrap();
    region.offset + field.offset
}

#[test]
fn only_the_kit_reports_k1() {
    let at = pag_cdr_offset();
    let mut bytes = blank_image();
    bytes[at..at + 2].copy_from_slice(&[0x00, 0x33]);
    let (kit, core) = offsets_of(&bytes, "value");
    assert!(kit.contains(&at) && kit.contains(&(at + 1)), "{kit:?}");
    assert!(!core.contains(&at) && core.contains(&(at + 1)), "{core:?}");
    assert_eq!(findings_difference("k1", &bytes), None);
}

#[test]
fn only_the_kit_reports_k2() {
    let at = k2_offset();
    assert_eq!(at, 59);
    let mut bytes = blank_image();
    bytes[at] = 0x04;
    let (kit, core) = offsets_of(&bytes, "known-undecoded");
    assert!(kit.contains(&at), "{kit:?}");
    assert!(!core.contains(&at), "{core:?}");
    assert_eq!(findings_difference("k2", &bytes), None);
}

#[test]
fn the_set_aside_step_takes_out_k1_and_k2_and_nothing_else() {
    let at = pag_cdr_offset();
    let mut bytes = blank_image();
    bytes[at + 1] = 0x33;
    let row = |code: &str, offset: usize| -> Row {
        (code.into(), "error".into(), Some(offset), "region".into())
    };
    let found = |code: &str, offset: usize, message: &str| KitFinding {
        row: row(code, offset),
        message: message.into(),
    };
    let zero = "ft3185.set_mode.pag_cdr: 0 is outside its range";
    let k1 = || found("value", at, zero);
    let k2 = || found("known-undecoded", k2_offset(), "content");

    let spec = ft3185_spec();
    assert_eq!(difference_of(spec, &bytes, &[k1(), k2()], &[]), None);
    // a finding of both paths stays and is compared
    assert_eq!(
        difference_of(
            spec,
            &bytes,
            &[k1(), found("value", 7, "x")],
            &[row("value", 7)]
        ),
        None
    );
    let differs =
        |kit: &[KitFinding], core: &[Row]| difference_of(spec, &bytes, kit, core).is_some();
    // `known-undecoded` at another byte
    assert!(differs(
        &[found("known-undecoded", k2_offset() + 1, "content")],
        &[]
    ));
    // `value` for a value other than 0, also where the message claims a 0 that is not stored
    let other = "ft3185.set_mode.pag_cdr: 51 is outside its range";
    assert!(differs(&[found("value", at + 1, other)], &[]));
    assert!(differs(&[found("value", at + 1, zero)], &[]));
    // a finding of jayt that the kit lacks, whatever its code
    for code in ["value", "known-undecoded"] {
        assert!(differs(&[], &[row(code, at)]));
    }
}

#[test]
fn only_the_kit_reports_k3_in_a_range_array() {
    let at = pag_cdr_offset();
    let mut bytes = blank_image();
    bytes[at..at + 2].copy_from_slice(&[0x33, 0x33]);
    let (kit, core) = offsets_of(&bytes, "value");
    assert!(kit.contains(&at) && kit.contains(&(at + 1)), "{kit:?}");
    assert!(core.contains(&at) && !core.contains(&(at + 1)), "{core:?}");
    assert_eq!(findings_difference("k3", &bytes), None);
}

/// A synthetic spec with two records, each with an enum array and a range array of two elements. No field of the
/// FT-3185 image is an array with an enum, so K3 of an enum array is shown with this spec.
fn toy_spec() -> &'static Spec {
    static SPEC: OnceLock<Spec> = OnceLock::new();
    SPEC.get_or_init(|| Spec::new(TOY_FILES).expect("the synthetic spec"))
}

const TOY_FILES: &[(&str, &str)] = &[
    (
        "fields.json",
        r#"{
            "schema_version": "1.1.0",
            "spec_version": "0.0.1",
            "formats": [{"key": "toy", "name": "Toy", "radio": "FT-3185", "doc": "Synthetic.",
                "evidence": "C", "source": ["vendor-file"], "layouts": [{"name": "image", "size": 8}]}],
            "records": [{"key": "toy.rec", "name": "Record", "size": 4, "doc": "Synthetic.",
                "evidence": "C", "source": ["vendor-file"]}],
            "regions": [{"key": "toy.recs", "name": "Records", "format": "toy", "layouts": ["image"],
                "offset": 0, "size": 8, "count": 2, "record": "toy.rec", "kind": "decoded",
                "doc": "Synthetic.", "evidence": "C", "source": ["vendor-file"]}],
            "fields": [
                {"key": "toy.rec.codes", "record": "toy.rec", "offset": 0, "size": 2, "count": 2,
                    "type": "u8", "enum": "toy.code", "kind": "decoded", "doc_key": "codes",
                    "doc": "Synthetic.", "evidence": "C", "source": ["vendor-file"]},
                {"key": "toy.rec.levels", "record": "toy.rec", "offset": 2, "size": 2, "count": 2,
                    "type": "u8", "range": {"min": 1, "max": 50}, "kind": "decoded",
                    "doc_key": "levels", "doc": "Synthetic.", "evidence": "C",
                    "source": ["vendor-file"]}
            ]
        }"#,
    ),
    (
        "enums.json",
        r#"{
            "schema_version": "1.0.0",
            "spec_version": "0.0.1",
            "enums": [{"key": "toy.code", "name": "Code", "doc": "Synthetic.", "evidence": "C",
                "source": ["vendor-file"], "values": [{"value": 1, "name": "one", "evidence": "C"}]}]
        }"#,
    ),
    (
        "version.json",
        r#"{"schema_version": "1.0.0", "spec_version": "0.0.1", "date": "2026-01-01",
            "radios": ["FT-3185"]}"#,
    ),
];

/// The findings of the kit's byte accounting over `bytes` with the synthetic spec.
fn toy_findings(bytes: &[u8]) -> Vec<KitFinding> {
    let spec = toy_spec();
    let ctx = Ctx {
        spec,
        codec: FT3185.codec(),
        bytes,
        detected: None,
        document: None,
        format: None,
    };
    let mount = Mount {
        format: "toy",
        layout: "image",
        base: 0,
    };
    kit_findings(&account(&ctx, &mount, &spec_regions(spec, &mount)))
}

/// The findings at `offsets` as the rows of the jayt path.
fn rows_at(kit: &[KitFinding], offsets: &[usize]) -> Vec<Row> {
    kit.iter()
        .map(|f| f.row.clone())
        .filter(|r| r.2.is_some_and(|o| offsets.contains(&o)))
        .collect()
}

#[test]
fn k3_in_an_enum_array_is_set_aside() {
    let bytes = [9, 9, 1, 1, 1, 1, 1, 1];
    let kit = toy_findings(&bytes);
    let at: Vec<_> = kit.iter().map(|f| (f.row.0.as_str(), f.row.2)).collect();
    assert_eq!(at, [("value", Some(0)), ("value", Some(1))]);
    let core = rows_at(&kit, &[0]);
    assert_eq!(difference_of(toy_spec(), &bytes, &kit, &core), None);
}

#[test]
fn k3_sets_aside_a_later_element_of_the_same_field_and_record_only() {
    // every element of both fields of both records is bad
    let bytes = [9, 9, 51, 51, 9, 9, 51, 51];
    let all = toy_findings(&bytes);
    assert_eq!(all.len(), 8, "one finding per bad element");
    let at = |offset: usize| {
        let f = all.iter().find(|f| f.row.2 == Some(offset)).unwrap();
        KitFinding {
            row: f.row.clone(),
            message: f.message.clone(),
        }
    };
    let differs = |kit: &[usize], core: &[usize]| {
        let kit: Vec<KitFinding> = kit.iter().map(|o| at(*o)).collect();
        difference_of(toy_spec(), &bytes, &kit, &rows_at(&all, core)).is_some()
    };
    // the first element of each field in each record is what jayt reports
    assert_eq!(
        difference_of(toy_spec(), &bytes, &all, &rows_at(&all, &[0, 2, 4, 6])),
        None
    );
    for (first, later) in [(0, 1), (2, 3)] {
        assert!(!differs(&[first, later], &[first]));
        // jayt has no finding for an earlier element
        assert!(differs(&[first, later], &[]));
        assert!(differs(&[later], &[]));
        // the kit has none for an earlier element
        assert!(differs(&[later], &[first]));
        // the same field of another record
        assert!(differs(&[first, later + 4], &[first]));
    }
    // another field of the same record
    assert!(differs(&[0, 3], &[0]));
    assert!(differs(&[2, 5], &[2]));
    // a later element with another code
    let mut other = at(1);
    other.row.0 = "structure".into();
    assert!(difference_of(toy_spec(), &bytes, &[at(0), other], &rows_at(&all, &[0])).is_some());
    // a finding of jayt that the kit lacks
    assert!(differs(&[0], &[0, 1]));
}

mod rt;
mod wire;
