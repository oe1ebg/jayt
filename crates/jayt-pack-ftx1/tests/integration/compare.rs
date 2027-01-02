//! Integration tier (SPEC R22, R25): the old codec path (`jayt-core`) against the kit path (`rigpack-codec` with both
//! packs) for generated edits and for the conversions, over every byte file of `conformance/files` and
//! `conformance/check`.
//!
//! For each case jayt edits (or converts) the document of a file. The result is imported with the original file as the
//! template, once through the old codec and once through the kit. Each case compares the bytes, the notes and the check
//! findings of the built file. When both paths refuse, the kind, the region and the offset of the refusal must be equal;
//! a refusal text that differs is counted per pair of texts and pinned. A refusal by one path only is a difference.
//!
//! The cases are generated in a fixed order (files by name, lists by name, entries and keys in document order), with no
//! random seed. The kinds of case and their counts are pinned.
//!
//! Two sets (owner decision of 2027-01-01, SPEC R3 and R8). The integration tier runs a **bounded set**, because every
//! case imports and checks a whole file on both paths and the full set runs for hours. The bounds: every 16th slot for
//! a delete (`DELETE_STEP`), at most 4 values of an enum (`ENUM_CAP`), every 3rd leaf of the settings (`SETTINGS_STEP`),
//! and at most 160 cases per file, 40 for a file of more than 100,000 bytes, split in equal shares over the kinds of
//! case, so that no kind is starved. All counts, also those of the cases left out, are pinned. The test asserts that
//! each kind that applies to a file has a case for that file, and that each kind occurs for both radios.
//!
//! The **full set** is a separate run: `JAYT_COMPARE_FULL=1` switches off every bound (each slot, each editable key of
//! each entry, each enum value, each settings leaf, no budget). It works through the files in parallel, prints one line
//! per finished file, goes on after a difference and fails at the end with the total. It does not check the pinned
//! counts; every comparison stays as strict. `JAYT_COMPARE_FILE=<part of a file name>` limits a run to the matching
//! files (no conversions, no pinned counts). No check of `tools/ci.sh` sets these variables.
//!
//! * delete: every 16th slot of each list that allows a delete, and the last one.
//! * change to min, change to max: each key of the first entry of each list that has a range in the spec, to both ends.
//! * change to enum value: each key of the first entry of each list that has an enum in the spec, to each value of the enum
//!   (the first and the last two of an enum with more than 4).
//! * create: a channel in the first free slot.
//! * settings set: each leaf of the settings to another value. A leaf that no field of the pack declares is not
//!   compared; it is counted under `EDIT-settings-set-gap-undeclared` (F-key settings, issue 103).
//! * convert: each of the `cross_*` cases of `conformance/normalisation`, into the file of the other radio.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use jayt_pack_ft3185::ft3185_spec;
use jayt_pack_ftx1::ftx1_spec;
use rigpack_codec::{ImportOptions, Parsed};
use serde_json::{json, Value};

use super::ops::{both, normalisation_cases, setting_leaves, table_key, text_values, KIT};
use super::{byte_files, conformance};

/// The kind, region and offset of a refusal, and its text.
#[derive(Debug, PartialEq, Eq, Clone)]
struct Refusal {
    kind: &'static str,
    region: Option<String>,
    offset: Option<usize>,
    text: String,
}

fn core_refusal(e: &jayt_core::Error) -> Refusal {
    use jayt_core::Error as E;
    let (kind, location) = match e {
        E::Parse { location, .. } => ("parse", Some(location)),
        E::UnknownFormat(_) => ("unknown-format", None),
        E::Spec(_) => ("spec", None),
        E::Document(_) => ("document", None),
        E::Unsupported(_) => ("unsupported", None),
        E::TemplateRequired(_) => ("template-required", None),
        E::MissingCountry(_) => ("missing-country", None),
        E::Request(_) => ("request", None),
        E::Json(_) => ("json", None),
    };
    Refusal {
        kind,
        region: location.map(|l| l.region.clone()),
        offset: location.map(|l| l.offset),
        text: e.to_string(),
    }
}

fn kit_refusal(e: &rigpack_codec::Error) -> Refusal {
    use rigpack_codec::Error as E;
    let (kind, location) = match e {
        E::Parse { location, .. } => ("parse", Some(location)),
        E::UnknownFormat(_) => ("unknown-format", None),
        E::Spec(_) => ("spec", None),
        E::Document(_) => ("document", None),
        E::FieldType(_) => ("field-type", None),
        E::Unsupported(_) => ("unsupported", None),
        E::Request(_) => ("request", None),
        E::Json(_) => ("json", None),
    };
    Refusal {
        kind,
        region: location.map(|l| l.region.clone()),
        offset: location.map(|l| l.offset),
        text: e.to_string(),
    }
}

/// `(code, severity, offset, region)` of a finding, for the equality of the findings of a built file (the rule and the
/// path of a finding are written in the style of each path and are not compared, as in the check test of `main.rs`).
type Row = (String, String, Option<usize>, String);

fn core_rows(bytes: &[u8]) -> Result<Vec<Row>, String> {
    jayt_core::check_report(bytes)
        .map(|r| {
            r.findings
                .into_iter()
                .map(|f| {
                    (
                        f.code,
                        format!("{:?}", f.severity).to_lowercase(),
                        f.offset,
                        f.region,
                    )
                })
                .collect()
        })
        .map_err(|e| e.to_string())
}

fn kit_rows(bytes: &[u8]) -> Result<Vec<Row>, String> {
    KIT.check(bytes)
        .map(|r| {
            r.findings
                .into_iter()
                .map(|f| {
                    (
                        f.code,
                        format!("{:?}", f.severity).to_lowercase(),
                        f.offset,
                        f.region,
                    )
                })
                .collect()
        })
        .map_err(|e| e.to_string())
}

/// What the run counts: cases per kind, the leaves that are not compared, and the refusal texts that differ.
struct Counts {
    /// The full set: no bound of any kind.
    full: bool,
    /// The radio of the current file, the cases per kind of the current file, the kinds that applied to it, and the
    /// cases that one kind may have in it.
    radio: String,
    used: BTreeMap<&'static str, usize>,
    applies: BTreeSet<&'static str>,
    kind_limit: Option<usize>,
    /// The kinds that were compared, per radio.
    radio_kinds: BTreeSet<(String, &'static str)>,
    /// Cases per kind (each is compared).
    cases: BTreeMap<&'static str, usize>,
    /// Cases whose both paths built a file.
    built: usize,
    /// Cases that both paths refuse with the same kind, region and offset.
    both_refuse: usize,
    /// Edits that jayt's document edit refused (not a case).
    edit_refused: usize,
    /// Settings leaves that no field declares (not compared).
    undeclared: usize,
    /// Pairs of refusal texts that differ, counted.
    texts: BTreeMap<(String, String), usize>,
    /// The differences found, each names its case.
    failures: Vec<String>,
    /// The cases that the budget of a file left out.
    left_out: usize,
}

impl Counts {
    fn new(full: bool) -> Self {
        Counts {
            full,
            radio: String::new(),
            used: BTreeMap::new(),
            applies: BTreeSet::new(),
            kind_limit: None,
            radio_kinds: BTreeSet::new(),
            cases: BTreeMap::new(),
            built: 0,
            both_refuse: 0,
            edit_refused: 0,
            undeclared: 0,
            texts: BTreeMap::new(),
            failures: Vec::new(),
            left_out: 0,
        }
    }

    /// Start a file: its radio and the share of each kind of case in its budget.
    fn begin_file(&mut self, radio: &str, len: usize) {
        self.radio = radio.to_owned();
        self.used.clear();
        self.applies.clear();
        self.kind_limit = if self.full {
            None
        } else {
            Some(
                if len > LARGE_FILE {
                    LARGE_BUDGET
                } else {
                    BUDGET
                } / FILE_KINDS,
            )
        };
    }

    /// Add the counts of another run.
    fn merge(&mut self, o: Counts) {
        for (k, n) in o.cases {
            *self.cases.entry(k).or_default() += n;
        }
        self.built += o.built;
        self.both_refuse += o.both_refuse;
        self.edit_refused += o.edit_refused;
        self.undeclared += o.undeclared;
        for (k, n) in o.texts {
            *self.texts.entry(k).or_default() += n;
        }
        self.failures.extend(o.failures);
        self.left_out += o.left_out;
        self.radio_kinds.extend(o.radio_kinds);
    }

    /// After a file: each kind that applied to it has a case.
    fn end_file(&mut self, name: &str) {
        for kind in &self.applies {
            if !self.used.contains_key(kind) {
                self.failures
                    .push(format!("{name}: the kind `{kind}` applies and has no case"));
            }
        }
    }

    /// Compare the two imports of one case.
    #[allow(clippy::too_many_arguments)]
    fn compare(
        &mut self,
        kind: &'static str,
        case: &str,
        pack_format: &str,
        template: &[u8],
        doc: &Value,
        conversion_notes: &[String],
        country: Option<i64>,
    ) {
        self.applies.insert(kind);
        let used = self.used.get(kind).copied().unwrap_or(0);
        // each kind has a share of at least one case, so a kind that applies always has a case
        if kind != "convert" && self.kind_limit.is_some_and(|l| used >= l) {
            self.left_out += 1;
            return;
        }
        self.used.insert(kind, used + 1);
        self.radio_kinds.insert((self.radio.clone(), kind));
        *self.cases.entry(kind).or_default() += 1;
        let core = jayt_core::import_with_notes(
            doc,
            jayt_core::ImportOptions {
                to: Some(pack_format.to_owned()),
                template: Some(template.to_vec()),
                country: country.map(|c| c as u32),
                region: None,
            },
        );
        let mut given = rigpack_codec::PackOptions::new();
        if let (Some(c), true) = (country, pack_format.starts_with("ftx1")) {
            given.insert("country".into(), format!("c{c}"));
        }
        let kit = KIT.import_with_notes(
            doc,
            &ImportOptions {
                to: Some(pack_format.to_owned()),
                template: Some(template.to_vec()),
                options: given,
                ..ImportOptions::default()
            },
        );
        match (kit, core) {
            (Ok((kit_bytes, kit_notes)), Ok((core_bytes, old_notes))) => {
                self.built += 1;
                let mut kit_texts: Vec<String> = conversion_notes.to_vec();
                kit_texts.extend(kit_notes.into_iter().map(|n| n.text));
                let mut core_texts: Vec<String> = conversion_notes.to_vec();
                core_texts.extend(old_notes);
                if kit_bytes != core_bytes {
                    let first = kit_bytes.iter().zip(&core_bytes).position(|(a, b)| a != b);
                    self.failures.push(format!(
                        "{kind} {case}: bytes differ (first at {first:?}, lengths {} and {})",
                        kit_bytes.len(),
                        core_bytes.len()
                    ));
                }
                if kit_texts != core_texts {
                    self.failures.push(format!(
                        "{kind} {case}: notes differ: kit {kit_texts:?}, jayt {core_texts:?}"
                    ));
                }
                let (k, c) = (kit_rows(&kit_bytes), core_rows(&core_bytes));
                if k != c {
                    self.failures.push(format!(
                        "{kind} {case}: check findings differ: kit {k:?}, jayt {c:?}"
                    ));
                }
            }
            (Err(k), Err(c)) => {
                let (k, c) = (kit_refusal(&k), core_refusal(&c));
                if (k.kind, &k.region, k.offset) != (c.kind, &c.region, c.offset) {
                    self.failures.push(format!(
                        "{kind} {case}: the refusals differ: kit {k:?}, jayt {c:?}"
                    ));
                    return;
                }
                self.both_refuse += 1;
                if k.text != c.text {
                    *self.texts.entry((k.text, c.text)).or_default() += 1;
                }
            }
            (Ok(_), Err(c)) => self.failures.push(format!(
                "{kind} {case}: only the kit builds, jayt refuses: {c}"
            )),
            (Err(k), Ok(_)) => self.failures.push(format!(
                "{kind} {case}: only jayt builds, the kit refuses: {k}"
            )),
        }
    }
}

/// The spec of the pack of a radio.
fn spec_of(radio: &str) -> &'static rigpack_spec::Spec {
    if radio == "FTX-1" {
        ftx1_spec()
    } else {
        ft3185_spec()
    }
}

/// The names of the values of the enum `key`.
fn enum_names(spec: &rigpack_spec::Spec, key: &str) -> Vec<String> {
    spec.dictionary("enums.json")
        .ok()
        .and_then(|d| d["enums"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter(|e| e["key"] == key)
        .flat_map(|e| e["values"].as_array().cloned().unwrap_or_default())
        .filter_map(|v| v["name"].as_str().map(str::to_owned))
        .collect()
}

/// The ends of the range of a field, as document values.
fn range_ends(field: &rigpack_spec::Field) -> Vec<(&'static str, Value)> {
    let Some(r) = field.range.as_ref() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (kind, key) in [("change-to-min", "min"), ("change-to-max", "max")] {
        if let Some(v) = r.get(key) {
            out.push((kind, v.clone()));
        }
    }
    out
}

/// The keys of an entry that the edit may change: the scalar members, without the address and the derived values.
fn editable_keys(entry: &Value) -> Vec<String> {
    const LOCKED: [&str; 8] = [
        "slot",
        "number",
        "index",
        "used",
        "tx_hz",
        "tx_derived_by",
        "unknown_hex",
        "band",
    ];
    entry
        .as_object()
        .map(|m| {
            m.iter()
                .filter(|(k, v)| !LOCKED.contains(&k.as_str()) && !v.is_object() && !v.is_array())
                .map(|(k, _)| k.clone())
                .collect()
        })
        .unwrap_or_default()
}

/// An enum with more values than this gives its first and its last `ENUM_CAP / 2` values, so that a case costs the import of
/// a whole file a bounded number of times.
const ENUM_CAP: usize = 4;

/// Of the entries of a list every `DELETE_STEP`-th (from the first) and the last are deleted, one case each.
const DELETE_STEP: usize = 16;

/// Every `SETTINGS_STEP`-th leaf of the settings is set.
const SETTINGS_STEP: usize = 3;

/// A file of more than `LARGE_FILE` bytes gets at most `LARGE_BUDGET` cases, any other file `BUDGET`, in equal shares per
/// kind of case: the cost of a case is the import and the check of the whole file on both paths.
const LARGE_FILE: usize = 100_000;
const LARGE_BUDGET: usize = 40;
const BUDGET: usize = 160;
/// The kinds of case of a file (every kind but `convert`): each has an equal share of the budget of a file.
const FILE_KINDS: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Delete,
    Ends,
    Create,
    Settings,
    Enums,
}

/// The cases of one file.
fn file_cases(counts: &mut Counts, name: &str, bytes: &[u8]) {
    let Some((kit, core)) = both(bytes) else {
        return;
    };
    let Ok(doc) = core.export(jayt_core::ExportOptions {
        mode: jayt_core::ExportMode::Lossless,
        country: None,
    }) else {
        return;
    };
    let format = kit.detected().format.clone();
    let radio = doc["radio"].as_str().unwrap_or_default().to_owned();
    let spec = spec_of(&radio);
    let Ok(lists) = jayt_core::edit::lists(&radio) else {
        return;
    };
    counts.begin_file(&radio, bytes.len());
    let full = counts.full;
    let (delete_step, settings_step) = if full {
        (1, 1)
    } else {
        (DELETE_STEP, SETTINGS_STEP)
    };
    for phase in [
        Phase::Delete,
        Phase::Ends,
        Phase::Create,
        Phase::Settings,
        Phase::Enums,
    ] {
        for list in &lists {
            if matches!(phase, Phase::Settings) {
                break;
            }
            let Some(entries) = doc
                .pointer(&format!("/{}", list.name.replace('.', "/")))
                .and_then(Value::as_array)
            else {
                continue;
            };
            // delete each slot
            if list.delete && phase == Phase::Delete {
                for (i, e) in entries.iter().enumerate() {
                    // every DELETE_STEP-th slot and the last one: the cost of a case is the import and the check of a whole file
                    if i % delete_step != 0 && i + 1 != entries.len() {
                        continue;
                    }
                    let Some(slot) = e["slot"].as_i64() else {
                        continue;
                    };
                    let mut changed = doc.clone();
                    match jayt_core::edit::channels_delete(&mut changed, &list.name, &[slot]) {
                        Ok(_) => counts.compare(
                            "delete",
                            &format!("{name} {} slot {slot}", list.name),
                            &format,
                            bytes,
                            &changed,
                            &[],
                            None,
                        ),
                        Err(_) => counts.edit_refused += 1,
                    }
                }
            }
            // change the keys of the first entry of the list to the ends of their range and to each enum value
            if !matches!(phase, Phase::Ends | Phase::Enums)
                && !(phase == Phase::Create && list.create)
            {
                continue;
            }
            let Some(first) = entries.first() else {
                continue;
            };
            if first["slot"]
                .as_i64()
                .or_else(|| first["index"].as_i64())
                .is_none()
            {
                continue;
            }
            let table = table_key(&radio, &list.name);
            let record = spec.dictionary("fields.json").ok().and_then(|d| {
                d["tables"]
                    .as_array()
                    .and_then(|t| t.iter().find(|t| t["key"] == table.as_str()).cloned())
            });
            let Some(record) = record.and_then(|t| t["record"].as_str().map(str::to_owned)) else {
                continue;
            };
            // the bounded set edits the first entry of a list, the full set each entry
            let targets: Vec<&Value> = if full {
                entries.iter().collect()
            } else {
                vec![first]
            };
            let keyed: Vec<(i64, String)> = if matches!(phase, Phase::Ends | Phase::Enums) {
                targets
                    .into_iter()
                    .filter_map(|t| {
                        let s = t["slot"].as_i64().or_else(|| t["index"].as_i64())?;
                        Some(editable_keys(t).into_iter().map(move |k| (s, k)))
                    })
                    .flatten()
                    .collect()
            } else {
                Vec::new()
            };
            for (slot, key) in keyed {
                let Some(field) = spec
                    .fields
                    .iter()
                    .find(|f| f.record == record && f.doc_key.as_deref() == Some(key.as_str()))
                else {
                    continue;
                };
                let mut values: Vec<(&'static str, Value)> = if phase == Phase::Ends {
                    range_ends(field)
                } else {
                    Vec::new()
                };
                if let (Some(e), Phase::Enums) = (&field.enum_key, phase) {
                    let names = enum_names(spec, e);
                    // an enum of more than ENUM_CAP values (the tone and the code lists) gives its first and its last values
                    let picked: Vec<&String> = if full || names.len() <= ENUM_CAP {
                        names.iter().collect()
                    } else {
                        let half = ENUM_CAP / 2;
                        names[..half]
                            .iter()
                            .chain(&names[names.len() - half..])
                            .collect()
                    };
                    values.extend(picked.into_iter().map(|n| ("change-to-enum", json!(n))));
                }
                for (kind, value) in values {
                    let kind: &'static str = match kind {
                        "change-to-min" => "change to min",
                        "change-to-max" => "change to max",
                        _ => "change to enum value",
                    };
                    let mut changed = doc.clone();
                    let fields = json!({ key.as_str(): value });
                    match jayt_core::edit::channels_set(
                        &mut changed,
                        &list.name,
                        slot,
                        fields.as_object().unwrap(),
                    ) {
                        Ok(_) => counts.compare(
                            kind,
                            &format!("{name} {} slot {slot} {key}={value}", list.name),
                            &format,
                            bytes,
                            &changed,
                            &[],
                            None,
                        ),
                        Err(_) => counts.edit_refused += 1,
                    }
                }
            }
            // create a channel in the first free slot
            if list.create && phase == Phase::Create {
                let used: Vec<i64> = entries.iter().filter_map(|e| e["slot"].as_i64()).collect();
                let Some(start) = used.iter().min().copied() else {
                    continue;
                };
                let Some(free) = (start..start + 2000).find(|s| !used.contains(s)) else {
                    continue;
                };
                let mut changed = doc.clone();
                let fields = json!({"freq_hz": 146_520_000});
                match jayt_core::edit::channels_set(
                    &mut changed,
                    &list.name,
                    free,
                    fields.as_object().unwrap(),
                ) {
                    Ok(_) => counts.compare(
                        "create",
                        &format!("{name} {} slot {free}", list.name),
                        &format,
                        bytes,
                        &changed,
                        &[],
                        None,
                    ),
                    Err(_) => counts.edit_refused += 1,
                }
            }
        }
        if phase == Phase::Settings {
            settings_cases(
                counts,
                name,
                bytes,
                &doc,
                &format,
                &radio,
                spec,
                settings_step,
            );
        }
    }
    counts.end_file(name);
}

/// The cases that set each leaf of the settings to another value (every `step`-th leaf).
#[allow(clippy::too_many_arguments)]
fn settings_cases(
    counts: &mut Counts,
    name: &str,
    bytes: &[u8],
    doc: &Value,
    format: &str,
    radio: &str,
    spec: &rigpack_spec::Spec,
    step: usize,
) {
    let Some(settings) = doc.get("settings").filter(|s| s.is_object()) else {
        return;
    };
    let mut leaves = Vec::new();
    setting_leaves(settings, "", &mut leaves);
    let declared_keys: Vec<String> = spec
        .fields
        .iter()
        .filter_map(|f| f.doc_key.clone())
        .collect();
    for (n, (path, current)) in leaves.into_iter().enumerate() {
        if n % step != 0 {
            continue;
        }
        let candidates: Vec<Value> = match current {
            Value::Bool(b) => vec![json!(!b)],
            Value::Number(n) => n
                .as_i64()
                .map(|n| vec![json!(n + 1), json!(n - 1)])
                .unwrap_or_default(),
            Value::String(s) => text_values()
                .get(&(radio.to_owned(), path.clone()))
                .map(|all| all.iter().filter(|x| *x != s).map(|x| json!(x)).collect())
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let mut applied = None;
        for value in candidates {
            let mut changed = doc.clone();
            if jayt_core::edit::settings_set(&mut changed, &path, &value).is_ok() {
                applied = Some((changed, value));
                break;
            }
        }
        let Some((changed, value)) = applied else {
            counts.edit_refused += 1;
            continue;
        };
        if !declared_keys.contains(&format!("settings.{path}")) {
            counts.undeclared += 1;
            continue;
        }
        counts.compare(
            "settings set",
            &format!("{name} settings.{path}={value}"),
            format,
            bytes,
            &changed,
            &[],
            None,
        );
    }
}

/// The file of the corpus that serves as the template for a conversion to `radio`.
fn template_for(radio: &str) -> (String, Vec<u8>) {
    let want = if radio == "FTX-1" {
        "files/synthetic_ftx1_image_basic.bin"
    } else {
        "files/synthetic_ft3185_image_basic.bin"
    };
    byte_files("files")
        .into_iter()
        .find(|(n, _)| n == want)
        .unwrap_or_else(|| panic!("the template file {want} is missing"))
}

/// The conversions: each `cross_*` case into the file of the other radio.
fn conversion_cases(counts: &mut Counts) -> usize {
    let mut n = 0;
    for (case_name, case) in normalisation_cases()
        .into_iter()
        .filter(|(n, _)| n.starts_with("cross_"))
    {
        let rule = case["rule"].as_str().unwrap();
        let (from, to) = if rule == "cross_ft3185_to_ftx1" {
            ("FT-3185", "FTX-1")
        } else {
            ("FTX-1", "FT-3185")
        };
        counts.radio = to.to_owned();
        let (file, bytes) = template_for(to);
        let Some((kit, core)) = both(&bytes) else {
            panic!("{file}: a path does not parse the template");
        };
        let template_doc = (to == "FT-3185").then(|| {
            core.export(jayt_core::ExportOptions {
                mode: jayt_core::ExportMode::Plain,
                country: None,
            })
            .unwrap()
        });
        let mut doc = case["document"].clone();
        doc["radio"] = json!(from);
        let converted = jayt_core::convert::convert(&doc, to, template_doc.as_ref())
            .unwrap_or_else(|e| panic!("{case_name}: {e}"));
        let format = kit.detected().format.clone();
        counts.compare(
            "convert",
            &format!("{case_name} into {file}"),
            &format,
            &bytes,
            &converted.fragment,
            &converted.notes,
            None,
        );
        n += 1;
    }
    n
}

/// The counts of the run, as a line for the PR body.
fn print_counts(counts: &Counts, conversions: usize) {
    let total: usize = counts.cases.values().sum();
    println!("compare: {total} cases: {:?}", counts.cases);
    println!(
        "compare: {} built, {} refused by both, {} edits refused by jayt, {} leaves not compared (EDIT-settings-set-gap-undeclared), {} cases left out by the budget of a file, {conversions} conversions",
        counts.built, counts.both_refuse, counts.edit_refused, counts.undeclared, counts.left_out
    );
    for ((k, c), n) in &counts.texts {
        println!("compare: refusal text differs ({n}): kit `{k}`, jayt `{c}`");
    }
}

/// Pinned: the cases per kind over the corpus of `files` and `check`.
const CASES: [(&str, usize); 7] = [
    ("change to enum value", 1582),
    ("change to max", 838),
    ("change to min", 838),
    ("convert", 26),
    ("create", 101),
    ("delete", 431),
    ("settings set", 617),
];
/// Pinned: the cases that both paths built, that both refused, the edits that jayt's edit refused, the leaves that no
/// field declares, and the cases that the budget of a file left out.
const OUTCOMES: [usize; 5] = [4426, 7, 144, 43, 21477];
/// Pinned: the refusal texts that differ, per pair of texts (kit, jayt), with their counts.
const TEXTS: [(&str, &str, usize); 0] = [];

/// Run the files in parallel on the available cores (std threads). The result does not depend on the order in which the
/// files finish: each file has its own counts, and the counts are merged in the order of the file names. Each finished
/// file prints one line (name, cases, seconds) and at most 20 of its differences.
fn run_files(mut files: Vec<(String, Vec<u8>)>, full: bool) -> Counts {
    // the largest files start first, so that the run ends with small files
    files.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(String, Counts)>> = Mutex::new(Vec::new());
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(files.len().max(1));
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some((name, bytes)) = files.get(i) else {
                    break;
                };
                let start = Instant::now();
                let mut c = Counts::new(full);
                file_cases(&mut c, name, bytes);
                let cases: usize = c.cases.values().sum();
                println!(
                    "compare: {name}: {cases} cases, {:.1} s",
                    start.elapsed().as_secs_f64()
                );
                for f in c.failures.iter().take(20) {
                    println!("compare: DIFFERENCE {f}");
                }
                done.lock().unwrap().push((name.clone(), c));
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort_by(|a, b| a.0.cmp(&b.0));
    let mut total = Counts::new(full);
    for (_, c) in done {
        total.merge(c);
    }
    total
}

#[test]
fn the_kit_import_equals_the_old_import_for_generated_edits_and_conversions() {
    let full = std::env::var("JAYT_COMPARE_FULL").is_ok_and(|v| v == "1");
    let filter = std::env::var("JAYT_COMPARE_FILE")
        .ok()
        .filter(|f| !f.is_empty());
    let mut files = Vec::new();
    for folder in ["files", "check"] {
        files.extend(
            byte_files(folder)
                .into_iter()
                .filter(|(n, _)| filter.as_ref().is_none_or(|f| n.contains(f.as_str()))),
        );
    }
    let mut counts = run_files(files, full);
    let conversions = if filter.is_none() {
        conversion_cases(&mut counts)
    } else {
        0
    };
    print_counts(&counts, conversions);
    assert!(
        counts.failures.is_empty(),
        "{} differences in total (each file prints its first 20 as it finishes); the first 20 in the order of the file names:\n{}",
        counts.failures.len(),
        counts
            .failures
            .iter()
            .take(20)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    if full || filter.is_some() {
        // the full set and a part of the files have no pinned counts
        return;
    }
    // each kind occurs for both radios
    for radio in ["FTX-1", "FT-3185"] {
        for (kind, _) in CASES {
            assert!(
                counts.radio_kinds.contains(&(radio.to_owned(), kind)),
                "no case of the kind `{kind}` for {radio}"
            );
        }
    }
    let total: usize = counts.cases.values().sum();
    assert!(total >= 1_000, "{total} cases");
    assert_eq!(conversions, 26);
    let got: Vec<(&str, usize)> = counts.cases.iter().map(|(k, v)| (*k, *v)).collect();
    assert_eq!(got, CASES.to_vec());
    assert_eq!(
        [
            counts.built,
            counts.both_refuse,
            counts.edit_refused,
            counts.undeclared,
            counts.left_out
        ],
        OUTCOMES
    );
    let texts: Vec<(&str, &str, usize)> = counts
        .texts
        .iter()
        .map(|((k, c), n)| (k.as_str(), c.as_str(), *n))
        .collect();
    assert_eq!(texts, TEXTS.to_vec());
}

/// Two runs give the same cases in the same order: the generator has no random seed and reads the corpus by name.
#[test]
fn the_cases_are_generated_in_a_fixed_order() {
    let names = |c: &mut Counts| {
        let mut out = Vec::new();
        for (name, bytes) in byte_files("files").into_iter().take(12) {
            let before = c.cases.values().sum::<usize>();
            file_cases(c, &name, &bytes);
            out.push((name, c.cases.values().sum::<usize>() - before));
        }
        out
    };
    let a = names(&mut Counts::new(false));
    let b = names(&mut Counts::new(false));
    assert_eq!(a, b);
    assert!(conformance().join("files").is_dir());
    let _: Option<Parsed> = None;
}
