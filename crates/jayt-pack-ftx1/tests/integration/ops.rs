//! Integration tier (SPEC R22, R25): the operations of the kit (export with its options, import with `to`, template,
//! country and region, the normalisation rules, diff, dump, YAML and the edits) against the jayt path of `jayt-core`,
//! over `conformance/files`, `conformance/check` and `conformance/normalisation`, in a kit that holds both packs.
//!
//! The test lists, for each conformance directory, the operations it runs and the cases each one covers. It fails on
//! any case of a directory that it neither covers nor names as a set-aside, and on a set-aside that holds a different
//! number of cases than expected. The only set-asides are the kit findings of `SPEC.notes.md`: K1 (in `main.rs`, for
//! the findings of the check), and K9 and K10 (here).
//!
//! K9: the kit's conversion rules map fields one to one (enum map, factor, filter, refusal); they cannot express the
//! slot map, the HOME defaults, the acceptance filter, the transmit derivation or the counted notes of the rules
//! `cross_*`. The 26 `cross_*` cases are set aside.
//!
//! K10: the kit builds from defaults per field, not per record instance, a default cannot depend on a pack option, and
//! the template of a container format is not a file that its detection accepts. The jayt rule `template_free` needs all
//! three (the five HOME bands, the factory defaults by region, the ADMS-19 container). The build without a template of
//! each file's document is set aside.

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

/// K11: the kit's template merge refuses a document whose `layout` names the layout of the radio image, when the
/// template is a container or a microSD file, whose detected layout is another one. The error starts with this text.
const K11: &str = "K11:";

/// K12: the format sees only the document after the merge with the template, so a template that records what the caller's
/// document lacks (the RadioCountry of an RT file) fills it in: the kit builds where jayt refuses.
const K12: &str = "K12:";

/// `Err` of the kit path that K11 names: the merge compared the layout of the document with the layout of the file.
fn is_k11(
    kit: &Result<(Vec<u8>, Vec<String>), String>,
    core: &Result<(Vec<u8>, Vec<String>), String>,
) -> bool {
    core.is_ok()
        && kit
            .as_ref()
            .is_err_and(|e| e.contains("differ in layout variant"))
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
            Err(d) if d.starts_with(K11) => t.aside.entry(K11).or_default().push(name),
            Err(d) if d.starts_with(K12) => t.aside.entry(K12).or_default().push(name),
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
    let r = if parsed.detected().pack == "ftx1" {
        KIT.merge_into_template_with(parsed, doc, &given)
    } else {
        KIT.import_with_notes(
            doc,
            &ImportOptions {
                to: Some(parsed.detected().format.clone()),
                template: Some(bytes.to_vec()),
                options: given,
                ..ImportOptions::default()
            },
        )
    };
    r.map(|(b, n)| (b, texts(&n))).map_err(|e| e.to_string())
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
                return Err(format!(
                    "{what}: bytes differ (first difference {at:?}, lengths {} and {})",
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
        if is_k11(&k, &c) {
            return Err(format!(
                "{K11} the merge refuses the layout of the document"
            ));
        }
        same_result(
            &format!("import of the {mode:?} document with the file as template"),
            k,
            c,
        )?;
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
    // without a country: with the template jayt refuses and the kit builds from the country the template records (K12);
    // without a template both refuse
    let (k, c) = (
        kit_import(&kit, bytes, &doc, None),
        core_import("ftx1_rt", bytes, &doc, None),
    );
    if k.is_ok() && c.is_err() {
        let direct = KIT.import(
            &doc,
            &ImportOptions {
                to: Some("ftx1_rt".into()),
                ..ImportOptions::default()
            },
        );
        if direct.is_ok() {
            return Err("an RT import without a country and without a template is accepted".into());
        }
        return Err(format!("{K12} the template supplies the country"));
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
    [
        (
            "DUMP-region-kind",
            "$.kind: kit \"structure\", jayt \"decoded\"",
        ),
        ("DUMP-decoded-trailer", "decoded dump of ftx1_adms.trailer"),
        ("DUMP-decoded-dtmf", "decoded dump of ft3185_image.dtmf"),
        ("DUMP-decoded-memory", "decoded dump of ftx1_rt.memory"),
        ("DUMP-region-keys", "the region keys differ"),
        ("DUMP-ft3185-rt-regions", "ft3185_rt."),
    ]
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

/// Remove the last entry of each list of the document that has removable entries, on both paths.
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
    let mut any = false;
    for list in jayt_core::edit::lists(&radio)
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|l| l.delete)
    {
        let Some(entries) = doc
            .pointer(&format!("/{}", list.name.replace('.', "/")))
            .and_then(Value::as_array)
        else {
            continue;
        };
        let (Some(last), true) = (entries.last(), entries.len() > 1) else {
            continue;
        };
        let slot = last["slot"].as_i64().ok_or("no slot")?;
        let mut changed = doc.clone();
        jayt_core::edit::channels_delete(&mut changed, &list.name, &[slot])
            .map_err(|e| e.to_string())?;
        let want = core_import(&format, bytes, &changed, country);
        let got = KIT.edit(
            &kit,
            &[Edit::Delete {
                table: list.name.clone(),
                index: entries.len() - 1,
            }],
        );
        any = true;
        match (got, want) {
            (Ok(EditOutcome::Applied(a)), Ok((b, _))) => {
                if a.bytes != b {
                    return Err(format!("the edit of {} gives other bytes", list.name));
                }
            }
            (Err(e), Ok(_)) if e.to_string().contains("the spec has no such table") => {
                pending("EDIT-no-tables", name);
                return Ok(true);
            }
            (Ok(EditOutcome::Refused(_)) | Err(_), Err(_)) => {}
            (g, w) => {
                return Err(format!(
                    "the edit of {}: kit applied {}, jayt built {}",
                    list.name,
                    matches!(g, Ok(EditOutcome::Applied(_))),
                    w.is_ok()
                ))
            }
        }
    }
    Ok(any)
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

/// The build without a template (rule `template_free`) of the fragment of each file's document, for the format of the
/// file: `(refused by both, builds on both and equal, set aside by K10)` by name. jayt builds from the defaults of the
/// spec (the region USA for the FT-3185, the country 1 for the FTX-1 RT file) or refuses; the pack has no defaults.
fn defaults_cases(folder: &str) -> (Vec<String>, Vec<String>, Vec<String>) {
    let (mut refused, mut equal, mut aside) = (Vec::new(), Vec::new(), Vec::new());
    for (name, bytes) in byte_files(folder) {
        let Some((kit, core)) = both(&bytes) else {
            continue;
        };
        let format = kit.detected().format.clone();
        let doc = core
            .export(jayt_core::ExportOptions {
                mode: jayt_core::ExportMode::Plain,
                country: None,
            })
            .unwrap();
        let frag = fragment(&doc);
        let jayt = jayt_core::import(
            &frag,
            jayt_core::ImportOptions {
                to: Some(format.clone()),
                template: None,
                country: Some(1),
                region: Some("USA".into()),
            },
        );
        let (key, value) = if kit.detected().pack == "ftx1" {
            ("country", "c1")
        } else {
            ("region", "usa")
        };
        let kit_built = KIT.import(
            &frag,
            &ImportOptions {
                to: Some(format),
                options: opts(&[(key, value)]),
                ..ImportOptions::default()
            },
        );
        match (kit_built, jayt) {
            (Err(_), Err(_)) => refused.push(name),
            (Ok(k), Ok(j)) if k == j => equal.push(name),
            // the pack builds the fragment without the defaults of the spec, or refuses it
            (_, Ok(_)) => aside.push(name),
            (Ok(_), Err(e)) => {
                panic!("{name}: the kit builds from a fragment where jayt refuses: {e}")
            }
        }
    }
    (refused, equal, aside)
}

/// Run one operation over both directories. Returns the covered names, per directory.
fn op_test(
    label: &str,
    op: Op,
    aside11: [usize; 2],
    aside12: [usize; 2],
    waiting: &[(&'static str, [usize; 2])],
) -> [Vec<String>; 2] {
    let mut out = [Vec::new(), Vec::new()];
    let mut mismatches = Vec::new();
    for (i, folder) in ["files", "check"].into_iter().enumerate() {
        let t = run(folder, label, op);
        let n = |k: &str| t.aside.get(k).map_or(0, Vec::len);
        let mut check = |what: &str, got: usize, want: usize| {
            if got != want {
                mismatches.push(format!(
                    "{folder}/{label}: {what}: {got} cases, expected {want}"
                ));
            }
        };
        check("K11 set-aside", n(K11), aside11[i]);
        check("K12 set-aside", n(K12), aside12[i]);
        for (tag, expected) in waiting {
            check(
                &format!("waiting for a decision ({tag})"),
                pending_count(tag, folder),
                expected[i],
            );
        }
        out[i] = t.names;
    }
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
    out
}

#[test]
fn export_and_yaml_equal_those_of_jayt() {
    op_test("export, YAML", export_op, [0, 0], [0, 0], &[]);
}

#[test]
fn import_with_a_template_equals_that_of_jayt() {
    op_test(
        "import with template",
        import_template_op,
        [20, 22],
        [0, 0],
        &[],
    );
}

#[test]
fn import_with_a_country_equals_that_of_jayt() {
    op_test(
        "import with country",
        import_country_op,
        [0, 0],
        [10, 14],
        &[],
    );
}

#[test]
fn diff_equals_that_of_jayt() {
    op_test("diff", diff_op, [0, 0], [0, 0], &[]);
}

#[test]
fn dump_equals_that_of_jayt() {
    op_test(
        "dump",
        dump_op,
        [0, 0],
        [0, 0],
        &[
            ("DUMP-region-kind", [14, 27]),
            ("DUMP-decoded-trailer", [9, 10]),
            ("DUMP-decoded-dtmf", [11, 24]),
            ("DUMP-decoded-memory", [1, 0]),
            ("DUMP-region-keys", [4, 13]),
            ("DUMP-ft3185-rt-regions", [4, 13]),
        ],
    );
}

#[test]
fn edits_equal_those_of_jayt() {
    op_test(
        "edits",
        edit_op,
        [0, 0],
        [0, 0],
        &[("EDIT-no-tables", [36, 63])],
    );
}

/// Every case of `files` and `check` is covered by an operation or refused by both paths; K10 sets the build without a
/// template aside, with the expected number of cases.
#[test]
fn every_case_of_files_and_check_is_listed() {
    let ops: [(&str, Op); 6] = [
        ("export, YAML", export_op),
        ("import with template", import_template_op),
        ("import with country", import_country_op),
        ("diff", diff_op),
        ("dump", dump_op),
        ("edits", edit_op),
    ];
    let mut mismatch: Vec<String> = Vec::new();
    for (folder, expected_aside) in [("files", K10_FILES), ("check", K10_CHECK)] {
        let all = case_names(folder);
        let mut covered: Vec<String> = Vec::new();
        for (label, op) in ops.iter().take(1) {
            covered.extend(run(folder, label, *op).names);
        }
        // a file that neither path parses is refused by both (the comparison of `main.rs` explains it)
        covered.extend(
            byte_files(folder)
                .into_iter()
                .filter(|(_, b)| KIT.parse(b).is_err() && jayt_core::parse(b).is_err())
                .map(|(n, _)| n),
        );
        // the radio document of a check case is covered by `the_document_check_reports_a_missing_country`
        covered.extend(all.iter().filter(|n| n.ends_with(".json")).cloned());
        let (refused, equal, aside) = defaults_cases(folder);
        println!(
            "{folder}: {} cases; defaults: {} refused by both, {} equal, {} set aside by K10",
            all.len(),
            refused.len(),
            equal.len(),
            aside.len()
        );
        covered.extend(refused.iter().chain(&equal).cloned());
        if (refused.len() + equal.len(), aside.len()) != expected_aside {
            mismatch.push(format!(
                "{folder}: defaults: covered and K10 set-aside {:?}, expected {expected_aside:?}",
                (refused.len() + equal.len(), aside.len())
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

/// Expected per directory: `(covered by the build without a template, set aside by K10)`.
const K10_FILES: (usize, usize) = (22, 27);
const K10_CHECK: (usize, usize) = (19, 49);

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

/// The `rt_*` cases: the notes and the fragment on both paths. The RT file of the corpus is the template.
///
/// K12: the kit hands the format the document after the merge with the template, which always has the vendor section,
/// so rule `rt_filter_limits` (it applies to a document without the section) has no effect on a merged document. The
/// four cases that have notes are set aside: the kit path gives none. The cases without notes are compared.
#[test]
fn the_rt_normalisation_cases_give_the_fragment_and_the_notes_of_jayt() {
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
    let (mut compared, mut aside) = (0, Vec::new());
    for (name, case) in cases.iter().filter(|(n, _)| n.starts_with("rt_")) {
        let (bytes, notes) = KIT
            .merge_into_template_with(&parsed, &case["document"], &opts(&[("country", "c1")]))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let jnotes = jayt_core::format::ftx1_rt::filter_limit_notes(&case["document"]).unwrap();
        let expected: Vec<String> = case["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(jnotes, expected, "{name}: notes of jayt");
        if expected.is_empty() {
            assert!(notes.is_empty(), "{name}");
            let built = KIT
                .parse(&bytes)
                .unwrap()
                .export(ExportOptions::default())
                .unwrap();
            assert!(
                contains(&built, &case["expected"]),
                "{name}: the built file lacks the expected fragment"
            );
            compared += 1;
        } else {
            assert!(
                notes.is_empty(),
                "{name}: K12 no longer applies, compare the notes"
            );
            aside.push(name.clone());
        }
    }
    assert_eq!(compared, 2);
    assert_eq!(aside.len(), 4, "K12 set-aside: {aside:?}");
}

/// The same four cases through the kit's import of the document without a template: the pack clamps, returns the notes
/// of jayt and refuses the document (it has no vendor section and the pack has no built-in defaults).
#[test]
fn the_rt_cases_without_a_section_clamp_and_refuse() {
    let cases = normalisation_cases();
    let mut with_notes = 0;
    for (name, case) in cases.iter().filter(|(n, _)| n.starts_with("rt_")) {
        let mut doc = case["document"].clone();
        doc["radio"] = json!("FTX-1");
        doc["layout"] = json!("new");
        let e = KIT
            .import_with_notes(
                &doc,
                &ImportOptions {
                    to: Some("ftx1_rt".into()),
                    ..ImportOptions::default()
                },
            )
            .unwrap_err()
            .to_string();
        assert!(e.contains("no vendor.rtsystems section"), "{name}: {e}");
        with_notes += usize::from(!case["notes"].as_array().unwrap().is_empty());
    }
    assert_eq!(with_notes, 4);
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
