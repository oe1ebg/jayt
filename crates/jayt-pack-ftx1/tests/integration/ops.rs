//! Integration tier (SPEC R22, R25): the operations of the kit (export with its options, import with `to`, template,
//! country and region, the normalisation rules, diff, dump, YAML and the edits) against the jayt path of `jayt-core`,
//! over `conformance/files`, `conformance/check` and `conformance/normalisation`, in a kit that holds both packs.
//!
//! The test lists, for each conformance directory, the operations it runs and the cases each one covers. It fails on
//! number of cases than expected. The only set-asides are the kit findings of `SPEC.notes.md` (K1 in `main.rs`, for the
//! findings of the check; K9, K13, K15 and K16 here), the dump difference `DUMP-decoded-trailer` (the kit decodes the
//! trailer of an ADMS-19 file, jayt refuses), and the counted differences of the edits and of the RT import without a
//! template (below). The dump of the regions, the region keys and the decoded text equals jayt's, with no set-aside.
//!
//! Edits (the tables of the spec name the lists): delete of the first and the last entry of every list, change of an
//! entry, add of an entry, set of a setting. The fixed-size lists refuse a delete (`EDIT-delete-refused`, counted per
//! list and file); the kit's file equals jayt's except where it is counted: `EDIT-*-import-normalises` (jayt's import
//! writes the records of an RT file in their canonical form, the kit's edit keeps the stored bytes), `EDIT-*-no-template`
//! (the kit builds without the file as template, so an emptied slot is blank: kit finding K16), `EDIT-add-needs-value`
//! (kit finding K15) and `EDIT-settings-set-K13`.
//!
//! RT import without a template: `IMPORT-rt-refused-OD-2026-12-30` and `IMPORT-rt-note-OD-2026-12-30` count the
//! differences from jayt that the owner decided on 2026-12-30.
//!
//! K9: the kit's conversion rules map fields one to one (enum map, factor, filter, refusal); they cannot express the
//! slot map, the HOME defaults, the acceptance filter, the transmit derivation or the counted notes of the rules
//! `cross_*`. The 26 `cross_*` cases are set aside.
//!
//! K13: the kit's `settings_set` looks up the bare setting name, while the dictionary keys are `settings.<name>`, so it
//! answers "unknown setting" for every pack setting. The cases that set a setting are set aside under
//! `EDIT-settings-set-K13`.
//!
//! The import, the template merge and the build from defaults run in the packs and are compared with jayt, bytes and
//! notes, without a set-aside.

use std::collections::BTreeMap;

use jayt_pack_ft3185::FT3185;
use jayt_pack_ftx1::{ftx1_spec, FTX1};
use rigpack_codec::diff::DiffOptions;
use rigpack_codec::dump;
use rigpack_codec::{
    Edit, EditOutcome, ExportMode, ExportOptions, ImportOptions, Kit, Note, PackOptions, Parsed,
};
use serde_json::{json, Value};

use super::{byte_files, conformance, json_difference};

static KIT: Kit = Kit::new(&[&FTX1, &FT3185]);

/// The cases of a directory that a test neither covers nor sets aside.
pub(crate) fn unlisted(all: &[String], covered: &[String], set_aside: &[String]) -> Vec<String> {
    all.iter()
        .filter(|c| !covered.contains(c) && !set_aside.contains(c))
        .cloned()
        .collect()
}

fn opts(pairs: &[(&str, &str)]) -> PackOptions {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn texts(notes: &[Note]) -> Vec<String> {
    notes.iter().map(|n| n.text.clone()).collect()
}

/// The country numbers of the table of the pack.
fn countries() -> Vec<i64> {
    ftx1_spec()
        .dictionary("countries.json")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["number"].as_i64())
        .collect()
}

/// A file that both paths parse: the kit's and the jayt path's parse.
fn both(bytes: &[u8]) -> Option<(Parsed, jayt_core::Parsed)> {
    Some((KIT.parse(bytes).ok()?, jayt_core::parse(bytes).ok()?))
}

/// `(code, severity, rule, offset, region, path)` of a finding.
type FindingRow = (
    String,
    String,
    String,
    Option<usize>,
    String,
    Option<String>,
);

#[derive(Default, Debug, PartialEq, Eq)]
struct Tally {
    covered: usize,
    /// Both paths refuse, or jayt refuses the input of the operation.
    refused: usize,
    /// The names of the covered cases.
    names: Vec<String>,
    /// The names of the cases set aside, by the finding.
    aside: BTreeMap<&'static str, Vec<String>>,
}

type Op = fn(&str, &[u8]) -> Result<bool, String>;

/// Differences that wait for an owner decision (round 1 of the change records them in `SPEC.notes.md`): not kit
/// findings, and not accepted. Each is named by a tag and counted per case; a test asserts the exact numbers, so a
/// difference that goes away or a new one fails.
static PENDING: std::sync::Mutex<Vec<(&'static str, String)>> = std::sync::Mutex::new(Vec::new());

fn pending(tag: &'static str, case: &str) {
    PENDING.lock().unwrap().push((tag, case.to_owned()));
}

/// The number of pending cases of `tag` in `folder`.
fn pending_count(tag: &str, folder: &str) -> usize {
    PENDING
        .lock()
        .unwrap()
        .iter()
        .filter(|(t, n)| *t == tag && n.starts_with(&format!("{folder}/")))
        .count()
}

/// Run `op` over every byte file of `folder`. A difference fails the test. `Ok(true)` covers the case, `Ok(false)`
/// means both paths refuse the input.
fn run(folder: &str, label: &str, op: Op) -> Tally {
    let mut t = Tally::default();
    let mut failures = Vec::new();
    for (name, bytes) in byte_files(folder) {
        match op(&name, &bytes) {
            Ok(true) => {
                t.covered += 1;
                t.names.push(name);
            }
            Ok(false) => t.refused += 1,
            Err(d) => failures.push(format!("{name}: {d}")),
        }
    }
    assert!(failures.is_empty(), "{label}:\n{}", failures.join("\n"));
    println!(
        "{folder}/{label}: {} covered, {} not applicable",
        t.covered, t.refused
    );
    t
}

// ---------------------------------------------------------------------------------------------------- export, YAML

fn export_op(_: &str, bytes: &[u8]) -> Result<bool, String> {
    let Some((kit, core)) = both(bytes) else {
        return Ok(false);
    };
    let ftx1 = kit.detected().pack == "ftx1";
    let numbers: Vec<Option<i64>> = if ftx1 {
        std::iter::once(None)
            .chain(countries().into_iter().map(Some))
            .collect()
    } else {
        vec![None]
    };
    for country in numbers {
        for (mode, core_mode) in [
            (ExportMode::Plain, jayt_core::ExportMode::Plain),
            (ExportMode::Lossless, jayt_core::ExportMode::Lossless),
        ] {
            let given =
                country.map_or_else(PackOptions::new, |c| opts(&[("country", &format!("c{c}"))]));
            let k = KIT
                .export(&kit, ExportOptions { mode }, &given)
                .map_err(|e| e.to_string())?;
            let c = core
                .export(jayt_core::ExportOptions {
                    mode: core_mode,
                    country,
                })
                .map_err(|e| e.to_string())?;
            if k != c {
                return Err(format!(
                    "{mode:?} export with country {country:?} differs at {}",
                    json_difference("$", &k, &c).unwrap_or_default()
                ));
            }
            if rigpack_codec::yaml::document_to_yaml(&k) != jayt_core::yaml::document_to_yaml(&c) {
                return Err(format!(
                    "the YAML of the {mode:?} export with country {country:?} differs"
                ));
            }
        }
    }
    Ok(true)
}

// ---------------------------------------------------------------------------------------------------- import

/// The country that an RT import names (any number of the table works: the document records one).
const RT_COUNTRY: i64 = 1;

/// The bytes and the note texts of the kit path for an import of `doc` into the format of `parsed` with the bytes of
/// the file as the template.
fn kit_import(
    parsed: &Parsed,
    bytes: &[u8],
    doc: &Value,
    country: Option<i64>,
) -> Result<(Vec<u8>, Vec<String>), String> {
    let mut given = PackOptions::new();
    if let (Some(c), "ftx1") = (country, parsed.detected().pack.as_str()) {
        given.insert("country".into(), format!("c{c}"));
    }
    KIT.import_with_notes(
        doc,
        &ImportOptions {
            to: Some(parsed.detected().format.clone()),
            template: Some(bytes.to_vec()),
            options: given,
            ..ImportOptions::default()
        },
    )
    .map(|(b, n)| (b, texts(&n)))
    .map_err(|e| e.to_string())
}

fn core_import(
    format: &str,
    bytes: &[u8],
    doc: &Value,
    country: Option<i64>,
) -> Result<(Vec<u8>, Vec<String>), String> {
    jayt_core::import_with_notes(
        doc,
        jayt_core::ImportOptions {
            to: Some(format.to_owned()),
            template: Some(bytes.to_vec()),
            country: country.map(|c| c as u32),
            region: None,
        },
    )
    .map_err(|e| e.to_string())
}

fn same_result(
    what: &str,
    k: Result<(Vec<u8>, Vec<String>), String>,
    c: Result<(Vec<u8>, Vec<String>), String>,
) -> Result<bool, String> {
    match (k, c) {
        (Ok(k), Ok(c)) => {
            if k.0 != c.0 {
                let at = k.0.iter().zip(&c.0).position(|(a, b)| a != b);
                let values = at.map(|i| (k.0[i], c.0[i]));
                let many: Vec<usize> =
                    k.0.iter()
                        .zip(&c.0)
                        .enumerate()
                        .filter(|(_, (a, b))| a != b)
                        .map(|(i, _)| i)
                        .take(12)
                        .collect();
                eprintln!("{what}: differing offsets (first 12): {many:?}");
                return Err(format!(
                    "{what}: bytes differ (first difference {at:?}, kit and jayt {values:?}, lengths {} and {})",
                    k.0.len(),
                    c.0.len()
                ));
            }
            if k.1 != c.1 {
                return Err(format!(
                    "{what}: notes differ: kit {:?}, jayt {:?}",
                    k.1, c.1
                ));
            }
            Ok(true)
        }
        (Err(_), Err(_)) => Ok(false),
        (k, c) => Err(format!(
            "{what}: kit {:?}, jayt {:?}",
            k.map(|x| x.0.len()),
            c.map(|x| x.0.len())
        )),
    }
}

/// Import of the plain and the lossless document into the file as a template, with and without a country.
fn import_template_op(_: &str, bytes: &[u8]) -> Result<bool, String> {
    let Some((kit, core)) = both(bytes) else {
        return Ok(false);
    };
    let format = kit.detected().format.clone();
    let country = (format == "ftx1_rt").then_some(RT_COUNTRY);
    for mode in [
        jayt_core::ExportMode::Plain,
        jayt_core::ExportMode::Lossless,
    ] {
        let doc = core
            .export(jayt_core::ExportOptions {
                mode,
                country: None,
            })
            .map_err(|e| e.to_string())?;
        let (k, c) = (
            kit_import(&kit, bytes, &doc, country),
            core_import(&format, bytes, &doc, country),
        );
        same_result(
            &format!("import of the {mode:?} document with the file as template"),
            k,
            c,
        )?;
        // a document that lacks the first entry, the last entry or all but one of a list: the entries it lacks keep
        // the bytes of the template, never a "listed twice" or "has no entry" refusal that jayt does not give
        for list in ["channels", "home"] {
            let Some(n) = doc.get(list).and_then(Value::as_array).map(Vec::len) else {
                continue;
            };
            if n < 2 {
                continue;
            }
            for (what, which) in [("first removed", 0), ("last removed", 1), ("only one", 2)] {
                let mut changed = doc.clone();
                if let Some(entries) = changed.get_mut(list).and_then(Value::as_array_mut) {
                    match which {
                        0 => drop(entries.remove(0)),
                        1 => drop(entries.pop()),
                        _ => entries.truncate(1),
                    }
                }
                same_result(
                    &format!(
                        "import of the {mode:?} document, {list} {what}, with the file as template"
                    ),
                    kit_import(&kit, bytes, &changed, country),
                    core_import(&format, bytes, &changed, country),
                )?;
            }
        }
    }
    Ok(true)
}

/// The RT import with each country, and without one.
fn import_country_op(_: &str, bytes: &[u8]) -> Result<bool, String> {
    let Some((kit, core)) = both(bytes) else {
        return Ok(false);
    };
    if kit.detected().format != "ftx1_rt" {
        return Ok(false);
    }
    let mut doc = core
        .export(jayt_core::ExportOptions {
            mode: jayt_core::ExportMode::Lossless,
            country: None,
        })
        .map_err(|e| e.to_string())?;
    doc["vendor"]["rtsystems"]["conversion"]
        .as_object_mut()
        .map(|c| c.remove("radio_country"));
    for c in countries() {
        same_result(
            &format!("RT import with country {c}"),
            kit_import(&kit, bytes, &doc, Some(c)),
            core_import("ftx1_rt", bytes, &doc, Some(c)),
        )?;
    }
    // without a country both refuse: the country of the template does not count
    let (k, c) = (
        kit_import(&kit, bytes, &doc, None),
        core_import("ftx1_rt", bytes, &doc, None),
    );
    if k.is_ok() != c.is_ok() {
        return Err("an RT import without a country is not refused by both paths".into());
    }
    same_result("RT import without a country", k, c)?;
    Ok(true)
}

// ---------------------------------------------------------------------------------------------------- diff and dump

fn edited(doc: &Value) -> Option<Value> {
    let mut d = doc.clone();
    let f = d.pointer_mut("/channels/0/freq_hz")?;
    *f = json!(f.as_i64()? + 5_000);
    Some(d)
}

fn diff_op(_: &str, bytes: &[u8]) -> Result<bool, String> {
    let Some((kit, core)) = both(bytes) else {
        return Ok(false);
    };
    let kd = KIT
        .diff(&kit, &kit, &DiffOptions::default())
        .map_err(|e| e.to_string())?;
    let cd = jayt_core::diff::diff(&core, &core).map_err(|e| e.to_string())?;
    if kd.differs() || cd.differs() {
        return Err("the diff of a file with itself is not empty".into());
    }
    let format = kit.detected().format.clone();
    let doc = core
        .export(jayt_core::ExportOptions {
            mode: jayt_core::ExportMode::Lossless,
            country: None,
        })
        .map_err(|e| e.to_string())?;
    let country = (format == "ftx1_rt").then_some(RT_COUNTRY);
    let Some(changed) = edited(&doc) else {
        return Ok(true);
    };
    let Ok((new_bytes, _)) = core_import(&format, bytes, &changed, country) else {
        return Ok(true);
    };
    let (Some((knew, cnew)), true) = (both(&new_bytes), new_bytes != bytes) else {
        return Ok(true);
    };
    let k = KIT
        .diff(&kit, &knew, &DiffOptions::default())
        .map_err(|e| e.to_string())?;
    let c = jayt_core::diff::diff(&core, &cnew).map_err(|e| e.to_string())?;
    let (kj, mut cj) = (
        k.to_json(),
        serde_json::to_value(&c).map_err(|e| e.to_string())?,
    );
    cj["differs"] = Value::Bool(c.differs());
    if kj != cj {
        return Err(format!(
            "the diff after an edit differs at {}",
            json_difference("$", &kj, &cj).unwrap_or_default()
        ));
    }
    Ok(true)
}

/// The tag of a difference of the dump that waits for a decision, or `None` for a difference that fails the test.
fn dump_tag(d: &str) -> Option<&'static str> {
    [("DUMP-decoded-trailer", "decoded dump of ftx1_adms.trailer")]
        .into_iter()
        .find(|(_, p)| d.contains(p))
        .map(|(t, _)| t)
}

fn dump_op(name: &str, bytes: &[u8]) -> Result<bool, String> {
    let Some((kit, core)) = both(bytes) else {
        return Ok(false);
    };
    let pack = KIT.pack(&kit.detected().pack).ok_or("no pack")?;
    let views = KIT.views(&kit).map_err(|e| e.to_string())?;
    let keys = dump::region_keys(pack.spec(), &views);
    let core_keys = jayt_core::dump::region_keys(&core).map_err(|e| e.to_string())?;
    let mut found: Vec<String> = Vec::new();
    if keys != core_keys {
        found.push(format!(
            "the region keys differ: kit {} regions, jayt {}",
            keys.len(),
            core_keys.len()
        ));
    }
    for key in keys.iter().filter(|k| core_keys.contains(k)) {
        let k = dump::find_region(pack.spec(), &views, key).map(|d| dump::dump_json(&d));
        let c = jayt_core::dump::find_region(&core, key).map(|d| jayt_core::dump::dump_json(&d));
        match (k, c) {
            (Ok(k), Ok(c)) if k == c => {}
            (Ok(k), Ok(c)) => found.push(format!(
                "dump of {key} differs at {}",
                json_difference("$", &k, &c).unwrap_or_default()
            )),
            (Err(_), Err(_)) => {}
            (k, c) => found.push(format!(
                "dump of {key}: kit {:?}, jayt {:?}",
                k.is_ok(),
                c.is_ok()
            )),
        }
        let k = dump::decoded(&pack.codec(), &views, key);
        let c = jayt_core::dump::decoded(&core, key);
        match (k, c) {
            (Ok(k), Ok(c)) if k == c => {}
            (Ok(k), Ok(c)) => found.push(format!(
                "decoded dump of {key} differs at {}",
                json_difference("$", &k, &c).unwrap_or_default()
            )),
            (Err(_), Err(_)) => {}
            (k, c) => found.push(format!(
                "decoded dump of {key}: kit {:?}, jayt {:?}",
                k.is_ok(),
                c.is_ok()
            )),
        }
    }
    let mut tags: Vec<&'static str> = Vec::new();
    let mut failures = Vec::new();
    for d in &found {
        match dump_tag(d) {
            Some(t) if !tags.contains(&t) => tags.push(t),
            Some(_) => {}
            None => failures.push(d.clone()),
        }
    }
    if !failures.is_empty() {
        return Err(failures.join("; "));
    }
    for t in tags {
        pending(t, name);
    }
    Ok(true)
}

// ---------------------------------------------------------------------------------------------------- edits

/// Where two byte strings differ, for a message.
fn byte_difference(a: &[u8], b: &[u8]) -> String {
    let n = a.iter().zip(b).filter(|(x, y)| x != y).count();
    let first = a.iter().zip(b).position(|(x, y)| x != y);
    let some: Vec<String> = a
        .iter()
        .zip(b)
        .enumerate()
        .filter(|(_, (x, y))| x != y)
        .take(16)
        .map(|(i, (x, y))| format!("{i}:{x:02x}/{y:02x}"))
        .collect();
    format!(
        "{} and {} bytes, {n} differ, the first at {first:?} {some:?}",
        a.len(),
        b.len()
    )
}

/// The key of the table of a list of the document in the spec of the pack of the radio.
fn table_key(radio: &str, list: &str) -> String {
    let pack = if radio == "FTX-1" { "ftx1" } else { "ft3185" };
    format!("{pack}.{list}")
}

/// Delete the first and the last entry of every list that has a table, on both paths. A list that jayt does not allow
/// to delete from (the fixed-size lists) must be refused by the kit, and no bytes are written. The test goes on after a
/// refusal; the refused lists are counted under `EDIT-delete-refused` (one per list and file).
fn edit_op(name: &str, bytes: &[u8]) -> Result<bool, String> {
    let Some((kit, core)) = both(bytes) else {
        return Ok(false);
    };
    let format = kit.detected().format.clone();
    let doc = core
        .export(jayt_core::ExportOptions {
            mode: jayt_core::ExportMode::Lossless,
            country: None,
        })
        .map_err(|e| e.to_string())?;
    let radio = doc["radio"].as_str().unwrap_or_default().to_owned();
    let country = (format == "ftx1_rt").then_some(RT_COUNTRY);
    let base = Base::new(&format, bytes, &doc, country);
    let mut any = false;
    let mut failures = Vec::new();
    for list in jayt_core::edit::lists(&radio).map_err(|e| e.to_string())? {
        let Some(entries) = doc
            .pointer(&format!("/{}", list.name.replace('.', "/")))
            .and_then(Value::as_array)
            .filter(|e| !e.is_empty())
        else {
            continue;
        };
        let mut refused = false;
        let mut indexes = vec![0, entries.len() - 1];
        indexes.dedup();
        for index in indexes {
            let want = if list.delete {
                let slot = entries[index]["slot"].as_i64().ok_or("no slot")?;
                let mut changed = doc.clone();
                jayt_core::edit::channels_delete(&mut changed, &list.name, &[slot])
                    .map_err(|e| e.to_string())
                    .and_then(|_| core_import(&format, bytes, &changed, country))
            } else {
                Err("fixed size".to_owned())
            };
            let got = KIT.edit(
                &kit,
                &[Edit::Delete {
                    table: table_key(&radio, &list.name),
                    index,
                }],
            );
            any = true;
            match (got, want) {
                (Ok(EditOutcome::Applied(a)), Ok((b, _))) => {
                    if let Err(e) = bytes_or_tag(&a.bytes, &b, name, &base, "delete") {
                        failures.push(format!("the delete of entry {index} of {}: {e}", list.name));
                    }
                }
                (Ok(EditOutcome::Refused(f)), Err(_)) if !list.delete => {
                    if f.is_empty() {
                        failures.push(format!("the refusal for {} has no finding", list.name));
                    }
                    refused = true;
                }
                (g, w) => failures.push(format!(
                    "the delete of entry {index} of {}: kit applied {}, jayt built {}",
                    list.name,
                    matches!(g, Ok(EditOutcome::Applied(_))),
                    w.is_ok()
                )),
            }
        }
        if refused {
            pending("EDIT-delete-refused", name);
        }
    }
    if failures.is_empty() {
        Ok(any)
    } else {
        Err(failures.join("; "))
    }
}

/// The document of a file as both paths edit it: the lossless export of jayt.
fn edit_base(bytes: &[u8]) -> Option<(Parsed, Value, String, Option<i64>)> {
    let (kit, core) = both(bytes)?;
    let doc = core
        .export(jayt_core::ExportOptions {
            mode: jayt_core::ExportMode::Lossless,
            country: None,
        })
        .ok()?;
    let format = kit.detected().format.clone();
    let country = (format == "ftx1_rt").then_some(RT_COUNTRY);
    Some((kit, doc, format, country))
}

/// The bytes of an edit that the kit applied, or the text of its refusal or error.
type KitResult = Result<Vec<u8>, String>;

fn kit_bytes(r: rigpack_codec::Result<rigpack_codec::edit_api::Outcome>) -> KitResult {
    let o = r.map_err(|e| e.to_string())?;
    o.bytes.ok_or_else(|| {
        format!(
            "refused: {}",
            o.findings
                .iter()
                .map(|f| f.message.as_str())
                .collect::<Vec<_>>()
                .join("; ")
        )
    })
}

/// The lossless document of a file, as jayt exports it.
fn lossless(bytes: &[u8]) -> Option<Value> {
    jayt_core::parse(bytes)
        .ok()?
        .export(jayt_core::ExportOptions {
            mode: jayt_core::ExportMode::Lossless,
            country: None,
        })
        .ok()
}

/// What the comparison of an edit needs to know of the file.
struct Base {
    /// See [`canon_offsets`].
    canon: Vec<usize>,
}

impl Base {
    fn new(format: &str, bytes: &[u8], doc: &Value, country: Option<i64>) -> Base {
        Base {
            canon: canon_offsets(format, bytes, doc, country),
        }
    }
}

/// A document without its `source` (the digest of the file it was read from) and without the records of the slots that
/// are not in use (`unused_*` members under `vendor`): the stale bytes of an emptied slot.
fn without_source(mut doc: Value) -> Value {
    fn strip(v: &mut Value) {
        match v {
            Value::Object(m) => {
                m.retain(|k, _| !k.starts_with("unused"));
                m.values_mut().for_each(strip);
            }
            Value::Array(a) => a.iter_mut().for_each(strip),
            _ => {}
        }
    }
    if let Some(m) = doc.as_object_mut() {
        m.remove("source");
    }
    if let Some(v) = doc.get_mut("vendor") {
        strip(v);
    }
    doc
}

/// The offsets at which jayt's own import of the unchanged document differs from the file: jayt's import writes the
/// records of an RT file in their canonical form (the transmit frequency and the offset follow the rules of the
/// import), while the kit's edit keeps the stored record bytes.
fn canon_offsets(format: &str, bytes: &[u8], doc: &Value, country: Option<i64>) -> Vec<usize> {
    match core_import(format, bytes, doc, country) {
        Ok((same, _)) if same.len() == bytes.len() => same
            .iter()
            .zip(bytes)
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(i, _)| i)
            .collect(),
        _ => Vec::new(),
    }
}

/// The tag of a known difference, per kind of edit (the tests of the kinds run side by side and count apart).
fn tag_of(op: &str, normalises: bool) -> &'static str {
    match (op, normalises) {
        ("delete", true) => "EDIT-delete-import-normalises",
        ("delete", false) => "EDIT-delete-no-template",
        ("change", true) => "EDIT-change-import-normalises",
        ("change", false) => "EDIT-change-no-template",
        ("add", true) => "EDIT-add-import-normalises",
        ("add", false) => "EDIT-add-no-template",
        ("setting", true) => "EDIT-setting-import-normalises",
        _ => "EDIT-setting-no-template",
    }
}

/// Compare the bytes of the kit's edit with those of jayt's build. Two differences are known and counted:
///
/// - `EDIT-import-normalises`: the two differ only at the offsets of `canon` (see [`canon_offsets`]);
/// - `EDIT-no-template`: the kit builds an edited file without the file as template, so a slot that an edit empties
///   is blank in the kit's file and keeps its record bytes in jayt's (the template); the documents of the two files are
///   equal apart from their `source` and the records of unused slots.
///
/// Any other difference is an error.
fn bytes_or_tag(kit: &[u8], core: &[u8], name: &str, base: &Base, op: &str) -> Result<(), String> {
    if kit == core {
        return Ok(());
    }
    if kit.len() == core.len() {
        let mut patched = kit.to_vec();
        for &o in &base.canon {
            patched[o] = core[o];
        }
        if patched == core {
            pending(tag_of(op, true), name);
            return Ok(());
        }
        if let (Some(a), Some(b)) = (lossless(&patched), lossless(core)) {
            if without_source(a) == without_source(b) {
                pending(tag_of(op, false), name);
                return Ok(());
            }
        }
    }
    Err(format!("other bytes ({})", byte_difference(kit, core)))
}

/// What the kit's edit and the build of jayt gave for one edit. `known` lists the kit findings: the exact text of the
/// kit's error for each tag. A refusal or error of the kit for an edit that jayt builds is set aside only under the tag
/// whose text it is; any other difference fails.
fn compare_edit(
    what: &str,
    kit: KitResult,
    want: Result<(Vec<u8>, Vec<String>), String>,
    known: &[(&'static str, String)],
    name: &str,
    base: &Base,
    op: &str,
) -> Result<(), String> {
    match (kit, want) {
        (Ok(got), Ok((b, _))) => {
            bytes_or_tag(&got, &b, name, base, op).map_err(|e| format!("{what}: {e}"))
        }
        (Err(_), Err(_)) => Ok(()),
        (Err(text), Ok(_)) => match known.iter().find(|(_, t)| *t == text) {
            Some((tag, _)) => {
                pending(tag, name);
                Ok(())
            }
            None => Err(format!("{what}: the kit gave `{text}`, jayt built")),
        },
        (Ok(_), Err(_)) => Err(format!("{what}: the kit applies an edit that jayt refuses")),
    }
}

/// Change one entry: the frequency of the first entry of the first list that has one.
fn edit_change_op(name: &str, bytes: &[u8]) -> Result<bool, String> {
    let Some((kit, doc, format, country)) = edit_base(bytes) else {
        return Ok(false);
    };
    let radio = doc["radio"].as_str().unwrap_or_default().to_owned();
    let base = Base::new(&format, bytes, &doc, country);
    let mut any = false;
    let mut failures = Vec::new();
    for list in jayt_core::edit::lists(&radio).map_err(|e| e.to_string())? {
        let Some(first) = doc
            .pointer(&format!("/{}", list.name.replace('.', "/")))
            .and_then(Value::as_array)
            .and_then(|a| a.first())
        else {
            continue;
        };
        let (Some(slot), Some(freq)) = (
            first["slot"].as_i64().or_else(|| first["index"].as_i64()),
            first["freq_hz"].as_i64(),
        ) else {
            continue;
        };
        let fields = json!({"freq_hz": freq + 5_000});
        let mut changed = doc.clone();
        let want = jayt_core::edit::channels_set(
            &mut changed,
            &list.name,
            slot,
            fields.as_object().unwrap(),
        )
        .map_err(|e| e.to_string())
        .and_then(|_| core_import(&format, bytes, &changed, country));
        let key = table_key(&radio, &list.name);
        let got = rigpack_codec::edit_api::channels_set(&KIT, &kit, &key, 0, &fields)
            .map(|r| r.outcome)
            .pipe_kit();
        any = true;
        if let Err(e) = compare_edit(
            &format!("the change of an entry of {}", list.name),
            got,
            want,
            &[],
            name,
            &base,
            "change",
        ) {
            failures.push(e);
        }
    }
    if failures.is_empty() {
        Ok(any)
    } else {
        Err(failures.join("; "))
    }
}

/// Add one entry: the frequency names it, every other value is the default of the dictionary, in the first free slot of
/// the list `channels`.
fn edit_add_op(name: &str, bytes: &[u8]) -> Result<bool, String> {
    let Some((kit, doc, format, country)) = edit_base(bytes) else {
        return Ok(false);
    };
    let radio = doc["radio"].as_str().unwrap_or_default().to_owned();
    let base = Base::new(&format, bytes, &doc, country);
    let Some(entries) = doc.get("channels").and_then(Value::as_array) else {
        return Ok(false);
    };
    let used: Vec<i64> = entries.iter().filter_map(|e| e["slot"].as_i64()).collect();
    let Some(first) = used.iter().min().copied() else {
        return Ok(false);
    };
    let Some(slot) = (first..first + 2000).find(|s| !used.contains(s)) else {
        return Ok(false);
    };
    let key = table_key(&radio, "channels");
    // first with the frequency only: the kit wants a value for the field `tag`, which the dictionary gives no default
    // (jayt's import fills the defaults of the conversion rules), so the case is set aside under its tag; then with a
    // tag, which both paths must build alike
    let missing = if radio == "FTX-1" { "tag" } else { "reference" };
    let given = if radio == "FTX-1" {
        json!({"freq_hz": 146_520_000, "tag": "NEW"})
    } else {
        json!({"freq_hz": 146_520_000, "reference": 0})
    };
    // a list of position identity names the place of an entry by its position, not by its slot
    let place = used.iter().filter(|s| **s < slot).count() as i64;
    for (fields, known) in [
        (
            json!({"freq_hz": 146_520_000}),
            vec![(
                "EDIT-add-needs-value",
                format!("{missing}: the entry needs a value"),
            )],
        ),
        // the kit names one missing field at a time (K15): the FT-3185 then wants `auto_step`
        (
            given,
            vec![(
                "EDIT-add-needs-second-value",
                "auto_step: the entry needs a value".to_owned(),
            )],
        ),
    ] {
        let mut changed = doc.clone();
        let want = jayt_core::edit::channels_set(
            &mut changed,
            "channels",
            slot,
            fields.as_object().unwrap(),
        )
        .map_err(|e| e.to_string())
        .and_then(|_| core_import(&format, bytes, &changed, country));
        let got = rigpack_codec::edit_api::channels_add(&KIT, &kit, &key, &fields, Some(place))
            .map(|r| r.outcome)
            .pipe_kit();
        // a pair where both paths refuse the add is counted, never passed silently
        if got.is_err() && want.is_err() {
            pending("EDIT-add-both-refuse", name);
            continue;
        }
        compare_edit("the added entry", got, want, &known, name, &base, "add")?;
    }
    Ok(true)
}

/// Set one setting: the first setting of the document that jayt accepts with a value that differs from the current one
/// (a flag flipped, a number one up or one down).
fn edit_setting_op(name: &str, bytes: &[u8]) -> Result<bool, String> {
    let Some((kit, doc, format, country)) = edit_base(bytes) else {
        return Ok(false);
    };
    let base = Base::new(&format, bytes, &doc, country);
    let Some(settings) = doc.get("settings").and_then(Value::as_object) else {
        return Ok(false);
    };
    for (key, current) in settings {
        let candidates = match current {
            Value::Bool(b) => vec![json!(!b)],
            Value::Number(n) => n
                .as_i64()
                .map(|n| vec![json!(n + 1), json!(n - 1)])
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        for value in candidates {
            let mut changed = doc.clone();
            let want = jayt_core::edit::settings_set(&mut changed, key, &value)
                .map_err(|e| e.to_string())
                .and_then(|_| core_import(&format, bytes, &changed, country));
            if want.is_err() {
                continue;
            }
            let got = rigpack_codec::edit_api::settings_set(&KIT, &kit, key, &value)
                .map(|r| r.outcome)
                .pipe_kit();
            let k13 = format!("unknown setting {key:?}");
            compare_edit(
                "the set setting",
                got,
                want,
                &[("EDIT-settings-set-K13", k13)],
                name,
                &base,
                "setting",
            )?;
            return Ok(true);
        }
    }
    Ok(false)
}

/// `Result<Outcome>` to [`KitResult`], as a method for the chains above.
trait PipeKit {
    fn pipe_kit(self) -> KitResult;
}

impl PipeKit for rigpack_codec::Result<rigpack_codec::edit_api::Outcome> {
    fn pipe_kit(self) -> KitResult {
        kit_bytes(self)
    }
}

#[test]
fn the_other_edit_kinds_equal_those_of_jayt() {
    op_test(
        "edit: change",
        edit_change_op,
        &[
            ("EDIT-change-import-normalises", [71, 153]),
            ("EDIT-change-no-template", [0, 0]),
        ],
    );
    op_test(
        "edit: add",
        edit_add_op,
        &[
            ("EDIT-add-needs-value", [38, 63]),
            ("EDIT-add-both-refuse", [28, 31]),
            ("EDIT-add-needs-second-value", [10, 32]),
            ("EDIT-add-import-normalises", [0, 0]),
            ("EDIT-add-no-template", [0, 0]),
        ],
    );
    op_test(
        "edit: set a setting",
        edit_setting_op,
        &[
            ("EDIT-settings-set-K13", [1, 0]),
            ("EDIT-setting-import-normalises", [0, 0]),
            ("EDIT-setting-no-template", [0, 0]),
        ],
    );
}

/// The fixed-size lists and their sizes (HOME of the FTX-1 has five entries, which its schema does not state).
const FIXED_SIZES: [(&str, usize); 10] = [
    ("ftx1.home", 5),
    ("ftx1.band_stack.vfo_a", 45),
    ("ftx1.band_stack.vfo_b", 45),
    ("ftx1.vfo", 2),
    ("ftx1.qmb", 10),
    ("ftx1.pmg", 5),
    ("ft3185.special.wx", 10),
    ("ft3185.home", 1),
    ("ft3185.vfo", 1),
    ("ft3185.pmg.channels", 5),
];

/// Every list with an entry address has a table in the spec of its pack, and a fixed-size list has `min_live` equal to
/// its size (so the kit refuses a delete from it: `edits_equal_those_of_jayt` deletes from every list).
#[test]
fn every_list_has_a_table_and_a_fixed_size_list_has_its_size_as_min_live() {
    for (radio, spec) in [
        ("FTX-1", ftx1_spec()),
        ("FT-3185", jayt_pack_ft3185::ft3185_spec()),
    ] {
        let lists = jayt_core::edit::lists(radio).unwrap();
        assert!(!lists.is_empty(), "{radio}");
        for list in lists {
            let key = table_key(radio, &list.name);
            let table = spec
                .table(&key)
                .unwrap_or_else(|| panic!("{radio}: no table {key}"));
            assert_eq!(table.path, list.name, "{key}");
            // the size that the document schema states, where it states one
            if let Some(n) = list.fixed_size {
                assert_eq!(table.min_live, Some(n), "{key}");
            }
            let size = FIXED_SIZES.iter().find(|(k, _)| *k == key).map(|(_, n)| *n);
            assert_eq!(table.min_live, size, "{key}");
        }
        let tables = spec.tables.len();
        assert_eq!(
            tables,
            jayt_core::edit::lists(radio).unwrap().len(),
            "{radio}: a table for no list"
        );
    }
}

// ---------------------------------------------------------------------------------------------------- RT without a template

/// The fixed-size sections of an RT document: the name the pack's message uses and the lists.
const SECTIONS: [(&str, &[&str]); 5] = [
    ("HOME", &["home"]),
    ("PMG", &["pmg"]),
    ("QMB", &["qmb"]),
    ("VFO", &["vfo"]),
    ("band stack", &["band_stack.vfo_a", "band_stack.vfo_b"]),
];

fn list_at<'a>(doc: &'a mut Value, path: &str) -> &'a mut Value {
    path.split('.').fold(doc, |v, k| &mut v[k])
}

/// An RT import without a template: the bytes and the note texts, or the error.
fn import_no_template(
    doc: &Value,
    format: &str,
    kit: bool,
) -> Result<(Vec<u8>, Vec<String>), String> {
    if kit {
        KIT.import_with_notes(
            doc,
            &ImportOptions {
                to: Some(format.to_owned()),
                ..ImportOptions::default()
            },
        )
        .map(|(b, n)| (b, texts(&n)))
        .map_err(|e| e.to_string())
    } else {
        jayt_core::import_with_notes(
            doc,
            jayt_core::ImportOptions {
                to: Some(format.to_owned()),
                ..jayt_core::ImportOptions::default()
            },
        )
        .map_err(|e| e.to_string())
    }
}

/// An RT document without a template, complete and with entries or sections left out, on both paths. A complete
/// document builds alike. A document that lacks HOME in part or whole, or a whole section, is refused by the pack and
/// the message names it, while jayt builds it: counted under `IMPORT-rt-refused-OD-2026-12-30`. A document that lacks
/// some entries of a section builds alike, and the pack gives one note more, which names the section: counted under
/// `IMPORT-rt-note-OD-2026-12-30`. Both are the owner's decision of 2026-12-30.
fn import_sections_op(name: &str, bytes: &[u8]) -> Result<bool, String> {
    let Some((_, doc, format, _)) = edit_base(bytes) else {
        return Ok(false);
    };
    if format != "ftx1_rt" {
        return Ok(false);
    }
    let same = |what: &str, d: &Value| -> Result<(), String> {
        match (
            import_no_template(d, &format, true),
            import_no_template(d, &format, false),
        ) {
            (Ok((a, an)), Ok((b, bn))) if a == b && an == bn => Ok(()),
            (Err(_), Err(_)) => Ok(()),
            _ => Err(format!("{what}: the paths differ")),
        }
    };
    same("the complete document", &doc)?;
    let mut failures = Vec::new();
    for (section, paths) in SECTIONS {
        for path in paths {
            // the whole list left out, emptied, and (HOME only) one entry short
            let mut whole = Vec::new();
            let mut gone = doc.clone();
            let (parent, key) = path.rsplit_once('.').unwrap_or(("", path));
            let holder = if parent.is_empty() {
                &mut gone
            } else {
                list_at(&mut gone, parent)
            };
            holder.as_object_mut().unwrap().remove(key);
            whole.push(("left out", gone));
            let mut empty = doc.clone();
            *list_at(&mut empty, path) = json!([]);
            whole.push(("emptied", empty));
            if section == "HOME" {
                let mut short = doc.clone();
                list_at(&mut short, path).as_array_mut().unwrap().pop();
                whole.push(("one short", short));
            }
            for (how, d) in whole {
                let kit = import_no_template(&d, &format, true);
                match kit {
                    Err(e) if e.contains(section) => {
                        if import_no_template(&d, &format, false).is_ok() {
                            pending("IMPORT-rt-refused-OD-2026-12-30", name);
                        }
                    }
                    other => failures.push(format!(
                        "{section} {path} {how}: the pack gave {:?}",
                        other.map(|(b, _)| b.len())
                    )),
                }
            }
            // an entry short in a section other than HOME: the same bytes, one note more
            if section != "HOME" {
                let mut part = doc.clone();
                let list = list_at(&mut part, path).as_array_mut().unwrap();
                if list.len() > 1 {
                    list.remove(1);
                    match (
                        import_no_template(&part, &format, true),
                        import_no_template(&part, &format, false),
                    ) {
                        (Ok((a, an)), Ok((b, bn)))
                            if a == b
                                && an.len() == bn.len() + 1
                                && an[..bn.len()] == bn[..]
                                && an[bn.len()].starts_with(&format!("{section}: ")) =>
                        {
                            pending("IMPORT-rt-note-OD-2026-12-30", name);
                        }
                        (a, b) => failures.push(format!(
                            "{section} {path}: a missing entry gave {:?} and {:?}",
                            a.map(|x| x.1),
                            b.map(|x| x.1)
                        )),
                    }
                }
            }
        }
    }
    if failures.is_empty() {
        Ok(true)
    } else {
        Err(failures.join("; "))
    }
}

#[test]
fn an_rt_import_without_a_template_follows_the_owner_decision_of_2026_12_30() {
    op_test(
        "import without a template",
        import_sections_op,
        &[
            ("IMPORT-rt-refused-OD-2026-12-30", [130, 182]),
            ("IMPORT-rt-note-OD-2026-12-30", [50, 70]),
        ],
    );
}

// ---------------------------------------------------------------------------------------------------- the directories

fn case_names(folder: &str) -> Vec<String> {
    let mut v: Vec<String> = byte_files(folder).into_iter().map(|(n, _)| n).collect();
    if folder == "check" {
        // the radio documents of the check cases: a `.json` that has a `.findings.json` and no byte file
        let dir = conformance().join(folder);
        for e in std::fs::read_dir(&dir).unwrap().flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let stem = n.strip_suffix(".findings.json");
            if let Some(stem) = stem {
                if dir.join(format!("{stem}.json")).exists() {
                    v.push(format!("{folder}/{stem}.json"));
                }
            }
        }
    }
    v.sort();
    v
}

/// The fragment of a document that a conversion or a hand-written list gives: the channel lists only.
fn fragment(doc: &Value) -> Value {
    let mut f = serde_json::Map::new();
    for k in ["radio", "layout", "channels", "pms", "home"] {
        if let Some(v) = doc.get(k) {
            f.insert(k.to_owned(), v.clone());
        }
    }
    Value::Object(f)
}

/// The build without a template (rule `template_free`): bytes and notes of the kit path and of the jayt path. `Ok(None)`:
/// both refuse; `Ok(Some(()))`: both build, with equal bytes and notes; a difference is an error.
fn defaults_compare(
    name: &str,
    doc: &Value,
    format: &str,
    pack: &str,
    region: Option<&str>,
) -> Result<Option<()>, String> {
    let jayt = jayt_core::import_with_notes(
        doc,
        jayt_core::ImportOptions {
            to: Some(format.to_owned()),
            template: None,
            country: Some(1),
            region: region.map(str::to_owned),
        },
    );
    let mut given = PackOptions::new();
    if pack == "ftx1" {
        given.insert("country".into(), "c1".into());
    } else if let Some(r) = region {
        given.insert("region".into(), r.to_ascii_lowercase());
    }
    let kit = KIT.import_with_notes(
        doc,
        &ImportOptions {
            to: Some(format.to_owned()),
            options: given,
            ..ImportOptions::default()
        },
    );
    match (kit, jayt) {
        (Err(_), Err(_)) => Ok(None),
        (Ok((kb, kn)), Ok((jb, jn))) => {
            if kb != jb {
                let at = kb.iter().zip(&jb).position(|(a, b)| a != b);
                return Err(format!(
                    "{name}: bytes differ (first difference {at:?}, lengths {} and {})",
                    kb.len(),
                    jb.len()
                ));
            }
            if texts(&kn) != jn {
                return Err(format!(
                    "{name}: notes differ: kit {:?}, jayt {jn:?}",
                    texts(&kn)
                ));
            }
            Ok(Some(()))
        }
        (Ok(k), Err(e)) => Err(format!(
            "{name}: the kit builds ({} bytes) where jayt refuses: {e}",
            k.0.len()
        )),
        (Err(e), Ok(_)) => Err(format!("{name}: the kit refuses where jayt builds: {e}")),
    }
}

/// The build without a template of the fragment of each file's document, for the format of the file, with the region
/// USA and the country 1: `(refused by both, builds on both and equal)` by name.
fn defaults_cases(folder: &str) -> (Vec<String>, Vec<String>) {
    let (mut refused, mut equal) = (Vec::new(), Vec::new());
    for (name, bytes) in byte_files(folder) {
        let Some((kit, core)) = both(&bytes) else {
            continue;
        };
        let doc = core
            .export(jayt_core::ExportOptions {
                mode: jayt_core::ExportMode::Plain,
                country: None,
            })
            .unwrap();
        let frag = fragment(&doc);
        let (format, pack) = (kit.detected().format.clone(), kit.detected().pack.clone());
        match defaults_compare(&name, &frag, &format, &pack, Some("USA"))
            .unwrap_or_else(|e| panic!("{e}"))
        {
            None => refused.push(name),
            Some(()) => equal.push(name),
        }
    }
    (refused, equal)
}

/// The documents that the build without a template adds to the corpus: the fragment without HOME (the five defaults of
/// the FTX-1, the region default of the FT-3185), the region Europe, and the FT-3185 fragment without a region. Returns
/// `(refused by both, equal)` over both directories.
fn extra_defaults_cases() -> (usize, usize) {
    let (mut refused, mut equal) = (0, 0);
    let mut count = |r: Result<Option<()>, String>| match r.unwrap_or_else(|e| panic!("{e}")) {
        None => refused += 1,
        Some(()) => equal += 1,
    };
    for folder in ["files", "check"] {
        for (name, bytes) in byte_files(folder) {
            let Some((kit, core)) = both(&bytes) else {
                continue;
            };
            let doc = core
                .export(jayt_core::ExportOptions {
                    mode: jayt_core::ExportMode::Plain,
                    country: None,
                })
                .unwrap();
            let (format, pack) = (kit.detected().format.clone(), kit.detected().pack.clone());
            let mut no_home = fragment(&doc);
            no_home.as_object_mut().unwrap().remove("home");
            count(defaults_compare(
                &format!("{name} without home"),
                &no_home,
                &format,
                &pack,
                Some("USA"),
            ));
            if pack == "ft3185" {
                let frag = fragment(&doc);
                count(defaults_compare(
                    &format!("{name} Europe"),
                    &frag,
                    &format,
                    &pack,
                    Some("Europe"),
                ));
                count(defaults_compare(
                    &format!("{name} no region"),
                    &frag,
                    &format,
                    &pack,
                    None,
                ));
            }
        }
    }
    (refused, equal)
}

/// Run one operation over both directories. Returns the covered names, per directory.
fn op_test(label: &str, op: Op, waiting: &[(&'static str, [usize; 2])]) -> [Vec<String>; 2] {
    let mut out = [Vec::new(), Vec::new()];
    let mut mismatches = Vec::new();
    for (i, folder) in ["files", "check"].into_iter().enumerate() {
        let t = run(folder, label, op);
        for (tag, expected) in waiting {
            let got = pending_count(tag, folder);
            if got != expected[i] {
                mismatches.push(format!(
                    "{folder}/{label}: {tag}: {got} cases, expected {}",
                    expected[i]
                ));
            }
        }
        out[i] = t.names;
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    out
}

#[test]
fn export_and_yaml_equal_those_of_jayt() {
    op_test("export, YAML", export_op, &[]);
}

#[test]
fn import_with_a_template_equals_that_of_jayt() {
    op_test("import with template", import_template_op, &[]);
}

#[test]
fn import_with_a_country_equals_that_of_jayt() {
    op_test("import with country", import_country_op, &[]);
}

#[test]
fn diff_equals_that_of_jayt() {
    op_test("diff", diff_op, &[]);
}

#[test]
fn dump_equals_that_of_jayt() {
    op_test("dump", dump_op, &[("DUMP-decoded-trailer", [9, 10])]);
}

#[test]
fn edits_equal_those_of_jayt() {
    op_test(
        "edits",
        edit_op,
        &[
            ("EDIT-delete-refused", [141, 241]),
            ("EDIT-delete-import-normalises", [48, 112]),
            ("EDIT-delete-no-template", [26, 115]),
        ],
    );
}

/// Every case of `files` and `check` is covered by an operation or refused by both paths. The build without a template
/// is compared for every case: refused by both, or equal in bytes and notes, with no case set aside.
#[test]
fn every_case_of_files_and_check_is_listed() {
    let mut mismatch: Vec<String> = Vec::new();
    for (folder, expected) in [("files", DEFAULTS_FILES), ("check", DEFAULTS_CHECK)] {
        let all = case_names(folder);
        let mut covered: Vec<String> = Vec::new();
        covered.extend(run(folder, "export, YAML", export_op).names);
        // a file that neither path parses is refused by both (the comparison of `main.rs` explains it)
        covered.extend(
            byte_files(folder)
                .into_iter()
                .filter(|(_, b)| KIT.parse(b).is_err() && jayt_core::parse(b).is_err())
                .map(|(n, _)| n),
        );
        // the radio document of a check case is covered by `the_document_check_reports_a_missing_country`
        covered.extend(all.iter().filter(|n| n.ends_with(".json")).cloned());
        let (refused, equal) = defaults_cases(folder);
        println!(
            "{folder}: {} cases; defaults: {} refused by both, {} equal",
            all.len(),
            refused.len(),
            equal.len()
        );
        covered.extend(refused.iter().chain(&equal).cloned());
        if (refused.len(), equal.len()) != expected {
            mismatch.push(format!(
                "{folder}: defaults: (refused by both, equal) {:?}, expected {expected:?}",
                (refused.len(), equal.len())
            ));
        }
        let missed = unlisted(&all, &covered, &[]);
        assert_eq!(
            missed,
            Vec::<String>::new(),
            "{folder}: cases that no operation covers"
        );
    }
    assert!(mismatch.is_empty(), "{}", mismatch.join("\n"));
}

/// Expected per directory: `(refused by both, builds on both and equal)`; no case is set aside.
const DEFAULTS_FILES: (usize, usize) = (15, 34);
const DEFAULTS_CHECK: (usize, usize) = (19, 49);

/// The documents without HOME, the region Europe and the FT-3185 document without a region: `(refused by both, equal)`.
#[test]
fn the_added_defaults_documents_are_listed_with_exact_counts() {
    assert_eq!(extra_defaults_cases(), (EXTRA_REFUSED, EXTRA_EQUAL));
}

const EXTRA_REFUSED: usize = 78;
const EXTRA_EQUAL: usize = 127;

/// The coverage step names a case that nothing covers.
#[test]
fn the_coverage_step_fails_on_an_unlisted_case() {
    let all: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
    let covered = vec!["a".to_owned()];
    let aside = vec!["b".to_owned()];
    assert_eq!(unlisted(&all, &covered, &aside), vec!["c".to_owned()]);
    assert!(unlisted(&all, &all, &[]).is_empty());
}

/// The options of the packs: their values are the tables of the spec, a request names the option it refuses, and the
/// kit passes its own validation.
#[test]
fn the_pack_options_are_the_tables_of_the_spec() {
    KIT.validate().unwrap();
    let ftx1 = KIT.pack_options("ftx1").unwrap();
    assert_eq!(ftx1.len(), 1);
    assert_eq!(ftx1[0].name, "country");
    let mut want: Vec<String> = vec!["none".into()];
    want.extend(countries().iter().map(|c| format!("c{c}")));
    assert_eq!(
        ftx1[0]
            .values
            .iter()
            .map(|s| (*s).to_owned())
            .collect::<Vec<_>>(),
        want
    );
    let ft = KIT.pack_options("ft3185").unwrap();
    assert_eq!(ft.len(), 1);
    assert_eq!(ft[0].name, "region");
    assert_eq!(ft[0].values, ["none", "usa", "asia", "europe"]);
    // an unknown value is a request error that names the option
    let (name, bytes) = byte_files("files")
        .into_iter()
        .find(|(n, _)| n.contains("adms_basic"))
        .unwrap();
    let parsed = KIT.parse(&bytes).unwrap();
    let e = KIT
        .export(
            &parsed,
            ExportOptions::default(),
            &opts(&[("country", "c999")]),
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("country"), "{name}: {e}");
    let e = KIT
        .export(
            &parsed,
            ExportOptions::default(),
            &opts(&[("region", "usa")]),
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("region"), "{e}");
    let ft_file = byte_files("files")
        .into_iter()
        .find(|(n, _)| n.contains("ft3185_rt_basic"))
        .unwrap()
        .1;
    let ft_parsed = KIT.parse(&ft_file).unwrap();
    let e = KIT
        .export(
            &ft_parsed,
            ExportOptions::default(),
            &opts(&[("region", "mars")]),
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("region") && e.contains("mars"), "{e}");
    // an import of the FT-3185 with a known region and a template is the same as without a region
    let doc = ft_parsed.export(ExportOptions::default()).unwrap();
    let go = |region: &str| {
        KIT.import(
            &doc,
            &ImportOptions {
                to: Some("ft3185_rt".into()),
                template: Some(ft_file.clone()),
                options: opts(&[("region", region)]),
                ..ImportOptions::default()
            },
        )
        .unwrap()
    };
    assert_eq!(go("usa"), go("none"));
}

// ---------------------------------------------------------------------------------------------------- normalisation

fn normalisation_cases() -> BTreeMap<String, Value> {
    let dir = conformance().join("normalisation");
    std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".json"))
        .map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let v: Value =
                serde_json::from_str(&std::fs::read_to_string(e.path()).unwrap()).unwrap();
            (name, v)
        })
        .collect()
}

/// Is `want` (a fragment of a document) inside `got`? Lists of objects are matched by their `slot`.
fn contains(got: &Value, want: &Value) -> bool {
    match (got, want) {
        (Value::Object(g), Value::Object(w)) => w
            .iter()
            .all(|(k, v)| g.get(k).is_some_and(|x| contains(x, v))),
        (Value::Array(g), Value::Array(w)) => w.iter().all(|e| {
            let slot = e.get("slot");
            g.iter()
                .any(|x| (slot.is_none() || x.get("slot") == slot) && contains(x, e))
        }),
        _ => got == want,
    }
}

/// Lay `over` on `base`: objects key by key, lists entry by entry (by position), anything else replaced.
fn overlay(base: &mut Value, over: &Value) {
    match (base, over) {
        (Value::Object(b), Value::Object(o)) => {
            for (k, v) in o {
                match b.get_mut(k) {
                    Some(slot) => overlay(slot, v),
                    None => {
                        b.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (Value::Array(b), Value::Array(o)) => {
            for (i, v) in o.iter().enumerate() {
                match b.get_mut(i) {
                    Some(slot) => overlay(slot, v),
                    None => b.push(v.clone()),
                }
            }
        }
        (slot, v) => *slot = v.clone(),
    }
}

/// The `rt_*` cases: the bytes, the notes and the fragment on both paths. The RT file of the corpus is the template and
/// the RadioCountry is named by the option, as the document has no `vendor.rtsystems` section.
#[test]
fn the_rt_normalisation_cases_give_the_bytes_and_the_notes_of_jayt() {
    let cases = normalisation_cases();
    let (_, template) = byte_files("files")
        .into_iter()
        .find(|(n, b)| {
            n.contains("ftx1_rt")
                && jayt_core::check_report(b)
                    .ok()
                    .and_then(|r| r.format)
                    .as_deref()
                    == Some("ftx1_rt")
        })
        .unwrap();
    let parsed = KIT.parse(&template).unwrap();
    // the plain document of the template file without its `vendor` section; the fragment of the case goes over it
    let mut plain = jayt_core::parse(&template)
        .unwrap()
        .export(jayt_core::ExportOptions {
            mode: jayt_core::ExportMode::Plain,
            country: None,
        })
        .unwrap();
    plain.as_object_mut().unwrap().remove("vendor");
    let (mut compared, mut with_notes) = (0, 0);
    for (name, case) in cases.iter().filter(|(n, _)| n.starts_with("rt_")) {
        // the entries of a case name slot 0; they go over the first entries of the file, which keep their own slots
        let mut fragment = case["document"].clone();
        for list in ["channels", "home"] {
            for e in fragment
                .get_mut(list)
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                e.as_object_mut().map(|m| m.remove("slot"));
            }
        }
        let mut document = plain.clone();
        overlay(&mut document, &fragment);
        let kit = kit_import(&parsed, &template, &document, Some(1));
        let core = core_import("ftx1_rt", &template, &document, Some(1));
        same_result(name, kit.clone(), core.clone()).unwrap_or_else(|e| panic!("{e}"));
        let (bytes, notes) = kit.unwrap_or_else(|e| panic!("{name}: {e}"));
        let expected: Vec<String> = case["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(notes, expected, "{name}: notes");
        assert_eq!(core.unwrap().1, expected, "{name}: notes of jayt");
        // the fragment of the built file, where its document can be read at all (on both paths)
        let built = KIT
            .parse(&bytes)
            .and_then(|p| p.export(ExportOptions::default()));
        let jayt_built = jayt_core::parse(&bytes)
            .and_then(|p| {
                p.export(jayt_core::ExportOptions {
                    mode: jayt_core::ExportMode::Plain,
                    country: None,
                })
            })
            .is_ok();
        match built {
            Ok(b) => assert!(
                contains(&b, &case["expected"]),
                "{name}: the built file lacks the expected fragment"
            ),
            Err(e) => assert!(
                !jayt_built,
                "{name}: the kit cannot read what jayt reads: {e}"
            ),
        }
        compared += 1;
        with_notes += usize::from(!expected.is_empty());
    }
    assert_eq!((compared, with_notes), (6, 4));
}

/// The same cases without a template: the rule says why an RT file cannot be built from defaults, with the option
/// `country` or without it (then the country is the first thing the import asks for).
#[test]
fn the_rt_cases_without_a_template_are_refused_with_the_text_of_the_rule() {
    let cases = normalisation_cases();
    let want = ftx1_spec().normalisation_rule("template_free").unwrap()["params"]["formats"]
        ["ftx1_rt"]["refusal"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut n = 0;
    for (name, case) in cases.iter().filter(|(n, _)| n.starts_with("rt_")) {
        let mut doc = case["document"].clone();
        doc["radio"] = json!("FTX-1");
        doc["layout"] = json!("new");
        let go = |options: PackOptions| {
            KIT.import_with_notes(
                &doc,
                &ImportOptions {
                    to: Some("ftx1_rt".into()),
                    options,
                    ..ImportOptions::default()
                },
            )
            .unwrap_err()
        };
        let e = go(opts(&[("country", "c1")]));
        assert!(
            matches!(&e, rigpack_codec::Error::Document(m) if *m == want),
            "{name}: {e}"
        );
        let e = go(PackOptions::new()).to_string();
        assert!(e.contains("missing-country"), "{name}: {e}");
        n += 1;
    }
    assert_eq!(n, 6);
}

/// K9: the 26 `cross_*` cases are set aside; every case of the directory is either an `rt_*` case or one of them.
#[test]
fn every_normalisation_case_is_covered_or_set_aside_by_k9() {
    let all: Vec<String> = normalisation_cases().into_keys().collect();
    let covered: Vec<String> = all
        .iter()
        .filter(|n| n.starts_with("rt_"))
        .cloned()
        .collect();
    let aside: Vec<String> = all
        .iter()
        .filter(|n| n.starts_with("cross_"))
        .cloned()
        .collect();
    assert_eq!(unlisted(&all, &covered, &aside), Vec::<String>::new());
    assert_eq!((covered.len(), aside.len()), (6, 26));
}

/// REQ-5: the kit's check of a radio document gives the findings of the case, and none for the plain RT documents.
#[test]
fn the_document_check_reports_a_missing_country() {
    let dir = conformance().join("check");
    let doc = std::fs::read(dir.join("ftx1_rt_country_missing.json")).unwrap();
    let want: Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join("ftx1_rt_country_missing.findings.json")).unwrap(),
    )
    .unwrap();
    let kit = KIT.check(&doc).unwrap();
    let core = jayt_core::check_report(&doc).unwrap();
    let rows = |f: &[rigpack_codec::Finding]| -> Vec<FindingRow> {
        f.iter()
            .map(|f| {
                (
                    f.code.clone(),
                    format!("{:?}", f.severity).to_lowercase(),
                    f.rule.clone(),
                    f.offset,
                    f.region.clone(),
                    f.path.clone(),
                )
            })
            .collect()
    };
    let want_rows: Vec<_> = want["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            (
                f["code"].as_str().unwrap().to_owned(),
                f["severity"].as_str().unwrap().to_owned(),
                f["rule"].as_str().unwrap().to_owned(),
                f["offset"].as_u64().map(|n| n as usize),
                f["region"].as_str().unwrap().to_owned(),
                f["path"].as_str().map(str::to_owned),
            )
        })
        .collect();
    assert_eq!(rows(&kit.findings), want_rows);
    let core_rows: Vec<_> = core
        .findings
        .iter()
        .map(|f| {
            (
                f.code.clone(),
                format!("{:?}", f.severity).to_lowercase(),
                f.rule.clone(),
                f.offset,
                f.region.clone(),
                f.path.clone(),
            )
        })
        .collect();
    assert_eq!(rows(&kit.findings), core_rows);
    // a plain document of each RT file records its country (with the default country of the pack)
    for (name, bytes) in byte_files("files") {
        let Some((kit_parsed, _)) = both(&bytes) else {
            continue;
        };
        if kit_parsed.detected().format != "ftx1_rt" {
            continue;
        }
        let plain = kit_parsed
            .export(ExportOptions {
                mode: ExportMode::Lossless,
            })
            .unwrap();
        let text = serde_json::to_vec(&plain).unwrap();
        let report = KIT.check(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(
            report.findings.iter().all(|f| f.code != "missing-country"),
            "{name}"
        );
    }
}
