//! Builds without a template (SPEC R9, rule `template_free` of the normalisation data).
//!
//! A document that lacks the container facts of its format (a plain export, a converted fragment, a hand-written
//! channel list) is merged into a *default template*: a file of the target format that this module makes from the
//! spec alone. The factory defaults of the settings come from the settings dictionary (`default`,
//! `default_by_region`, `default_doc`), the fillers of the undecoded ranges from the rule, the HOME defaults from the
//! rule and the entry defaults from `ft3185_defaults` of rule `cross_ftx1_to_ft3185`. The builders then merge the
//! document into that template exactly as into a real one (rule `import_merge`), so the keys a document has are never
//! replaced.
//!
//! The defaults that depend on the region need the option `region`; without it the build is refused, a default is never
//! chosen silently. Every defaulted setting or range is reported as a note. Writes to a radio never use these defaults
//! (docs/SAFETY.md).

use serde_json::{json, Map, Value};

use crate::error::{Error, Result};
use crate::format::ft3185_image as image;
use crate::format::ft3185_rt as rt;
use crate::format::walker;
use crate::menu;
use crate::spec::spec;

/// The default template of a build and the notes that say what it defaulted.
#[derive(Debug, Clone)]
pub(crate) struct Defaulted {
    pub template: Vec<u8>,
    /// The document with the keys its entries lack filled in (`None`: nothing to fill).
    pub document: Option<Value>,
    pub notes: Vec<String>,
}

fn params(rule: &str) -> Result<&'static Value> {
    spec()?
        .normalisation_rule(rule)
        .and_then(|r| r.get("params"))
        .ok_or_else(|| Error::Spec(format!("normalisation.json: no rule {rule}")))
}

fn bad(m: impl Into<String>) -> Error {
    Error::Spec(format!("template_free: {}", m.into()))
}

/// Fill the keys of `entry` that `defaults` has and the entry lacks (nested objects key by key); `skip` names top-level
/// keys that are never filled. Returns whether anything was added.
fn fill_missing(entry: &mut Value, defaults: &Value, skip: &[&str]) -> bool {
    let (Value::Object(e), Value::Object(d)) = (entry, defaults) else {
        return false;
    };
    let mut added = false;
    for (k, dv) in d {
        if skip.contains(&k.as_str()) {
            continue;
        }
        match e.get_mut(k) {
            None => {
                e.insert(k.clone(), dv.clone());
                added = true;
            }
            Some(ev) if ev.is_object() && dv.is_object() => added |= fill_missing(ev, dv, &[]),
            Some(_) => {}
        }
    }
    added
}

/// `doc` with the keys its entries of `lists` lack taken from the entry defaults `field` of the conversion rule `rule`:
/// the same defaults that complete a converted channel. The number of entries completed is returned.
fn complete_entries(
    doc: &Value,
    lists: &[&str],
    rule: &str,
    field: &str,
) -> Result<(Option<Value>, usize)> {
    let defaults = Some(&params(rule)?[field])
        .filter(|d| d.is_object())
        .ok_or_else(|| bad(format!("rule {rule} has no {field}")))?;
    let mut out = doc.clone();
    let mut n = 0;
    for list in lists {
        if let Some(Value::Array(entries)) =
            rigpack_codec::format::walker::get_path_mut(&mut out, list)
        {
            for e in entries {
                if fill_missing(e, defaults, &["freq_hz", "slot", "number"]) {
                    n += 1;
                }
            }
        }
    }
    Ok((if n > 0 { Some(out) } else { None }, n))
}

/// The regions the defaults distinguish (the values of the option `region` but `none`).
fn regions() -> Result<Vec<String>> {
    Ok(params("template_free")?["regions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect())
}

/// The canonical name of the region `name` (case does not matter), or a request error that lists the regions.
fn region_name(name: &str) -> Result<String> {
    let all = regions()?;
    all.iter()
        .find(|r| r.eq_ignore_ascii_case(name))
        .cloned()
        .ok_or_else(|| {
            Error::Request(format!(
                "unknown region {name:?}; the regions are {}",
                all.join(", ")
            ))
        })
}

fn statement_note(f: &Value, id: &str) -> Option<String> {
    f["statements"]
        .as_array()?
        .iter()
        .find(|s| s["id"] == id)
        .and_then(|s| s["note"].as_str())
        .map(str::to_owned)
}

/// The default template for building `to` from `doc` without a template, with the notes. `region` is the value of the
/// option `region` (`none` or a name of the rule, in any case). `Ok(None)`: the document is complete, or `to` is not a
/// format the rule knows. A build that needs the region and has none is a document error.
pub(crate) fn template_free(
    to: &str,
    doc: &Value,
    region: Option<&str>,
) -> Result<Option<Defaulted>> {
    let region = region
        .filter(|r| *r != "none")
        .map(region_name)
        .transpose()?;
    let formats = &params("template_free")?["formats"];
    let Some(f) = formats.get(to) else {
        return Ok(None);
    };
    let complete = f["complete_when"]
        .as_str()
        .is_some_and(|p| walker::get_path(doc, p).is_some());
    if complete {
        return Ok(None);
    }
    if f["allowed"] != true {
        let why = f["refusal"]
            .as_str()
            .ok_or_else(|| bad(format!("{to} is refused without a text")))?;
        return Err(Error::Document(why.to_owned()));
    }
    ft3185(to, f, doc, region.as_deref()).map(Some)
}

/// The value of the menu item `it` as a document value: its `default_doc`, else the text of `default`.
fn default_value(it: &Value) -> Option<Value> {
    if let Some(v) = it.get("default_doc") {
        return Some(v.clone());
    }
    let text = it.get("default")?.as_str()?;
    if text.is_empty() {
        return None;
    }
    match it["value"]["type"].as_str() {
        Some("int") => text.parse::<i64>().ok().map(Value::from),
        _ => Some(Value::from(text)),
    }
}

/// What the defaults did for the settings of a document.
#[derive(Default)]
struct SettingsReport {
    /// Items the document lacks and the default template sets.
    defaulted: Vec<String>,
    /// Items the document lacks and no default exists for (zero bytes).
    zero: Vec<String>,
    /// Items the document lacks whose default depends on the region.
    needs_region: Vec<String>,
}

/// The `settings` of the default template and the report on the items `doc` lacks.
fn settings(
    doc: &Value,
    region: Option<&str>,
    out: &mut Map<String, Value>,
) -> Result<SettingsReport> {
    let menu = menu::dictionary()?;
    let mut rep = SettingsReport::default();
    let items = ["items", "other_items"]
        .iter()
        .flat_map(|k| menu[k].as_array().into_iter().flatten());
    for it in items {
        if it["kind"] != "value" {
            continue;
        }
        let (Some(dk), Some(name)) = (it["doc_key"].as_str(), it["key"].as_str()) else {
            continue;
        };
        if !dk.starts_with("settings.") {
            continue;
        }
        let in_doc = walker::get_path(doc, dk).is_some();
        let value = match it.get("default_by_region").and_then(Value::as_object) {
            Some(by_region) => match region {
                Some(r) => by_region.get(r).and_then(Value::as_str).map(|t| {
                    if it["value"]["type"] == "int" {
                        t.parse::<i64>().map_or(Value::from(t), Value::from)
                    } else {
                        Value::from(t)
                    }
                }),
                None => {
                    if !in_doc {
                        rep.needs_region.push(name.to_owned());
                    }
                    None
                }
            },
            None => default_value(it),
        };
        match value {
            Some(v) => {
                walker::set_path(out, dk.strip_prefix("settings.").unwrap_or(dk), v);
                if !in_doc {
                    rep.defaulted.push(name.to_owned());
                }
            }
            None => {
                if !in_doc && (it.get("default_by_region").is_none() || region.is_some()) {
                    rep.zero.push(name.to_owned());
                }
            }
        }
    }
    Ok(rep)
}

/// The undecoded ranges the rule fills with a constant, as `unknown_hex` pieces of the default image.
fn fillers(f: &Value) -> Result<Vec<Value>> {
    let mut pieces = Vec::new();
    let fillers = f["fillers"]
        .as_object()
        .ok_or_else(|| bad("ft3185_image has no fillers"))?;
    for (key, hex) in fillers {
        let r = spec()?
            .undecoded
            .iter()
            .find(|u| &u.key == key)
            .ok_or_else(|| bad(format!("filler of unknown range {key}")))?;
        let (Some(offset), Some(size)) = (r.offset, r.size) else {
            return Err(bad(format!("range {key} has no offset")));
        };
        pieces.push(json!({"name": key, "offset": offset, "length": size, "unknown_hex": hex}));
    }
    Ok(pieces)
}

fn home(f: &Value, region: &str) -> Result<Value> {
    let h = &f["home"];
    let mut e = params("cross_ftx1_to_ft3185")?["ft3185_defaults"]
        .as_object()
        .cloned()
        .ok_or_else(|| bad("cross_ftx1_to_ft3185 has no ft3185_defaults"))?;
    let freq = h["freq_hz"][region]
        .as_i64()
        .ok_or_else(|| bad(format!("no HOME frequency for {region}")))?;
    e.insert("index".into(), h["index"].clone());
    e.insert("used".into(), h["used"].clone());
    e.insert("scan_skip".into(), h["scan_skip"].clone());
    e.insert("mode".into(), h["mode"].clone());
    e.insert("freq_hz".into(), freq.into());
    e.insert("name".into(), "".into());
    Ok(Value::Object(e))
}

fn ft3185(to: &str, f: &Value, doc: &Value, region: Option<&str>) -> Result<Defaulted> {
    // the statements of an ft3185 format may refer to the image format's
    let img_key = f["same_as"].as_str().unwrap_or("ft3185_image");
    let fi = &params("template_free")?["formats"][img_key];
    let mut settings_map = Map::new();
    let rep = settings(doc, region, &mut settings_map)?;
    let home_missing = doc
        .get("home")
        .and_then(Value::as_array)
        .is_none_or(|h| h.is_empty());
    if region.is_none() && (!rep.needs_region.is_empty() || home_missing) {
        let mut what = rep.needs_region.clone();
        if home_missing {
            what.push("the HOME frequency".into());
        }
        let text = params("template_free")?["region_needed"]
            .as_str()
            .unwrap_or_default();
        return Err(Error::Document(format!(
            "{text} This build needs the region of the radio (option region {}): the factory defaults of {} depend on it and no default is chosen silently",
            regions()?
                .iter()
                .map(|r| r.to_ascii_lowercase())
                .collect::<Vec<_>>()
                .join("|"),
            what.join(", ")
        )));
    }
    let mut d = Map::new();
    d.insert("radio".into(), "FT-3185".into());
    d.insert(
        "model_code".into(),
        crate::detect::model_code(spec()?)?.into(),
    );
    d.insert("settings".into(), Value::Object(settings_map));
    if let Some(r) = region {
        d.insert("home".into(), Value::Array(vec![home(fi, r)?]));
    }
    d.insert("unknown_hex".into(), Value::Array(fillers(fi)?));
    let defaults = Value::Object(d);
    let img = image::encode(&defaults, None, false)?;
    let template = if to == "ft3185_rt" {
        let blank = rt::blank_file(&img, f)?;
        rt::import(&defaults, Some(&blank))?
    } else {
        img
    };

    let mut notes = Vec::new();
    let note_text = |key: &str, default: &str| -> Result<String> {
        Ok(params("template_free")?["notes"][key]
            .as_str()
            .unwrap_or(default)
            .to_owned())
    };
    if let Some(r) = region {
        if !rep.defaulted.is_empty() || home_missing {
            notes.push(
                note_text("region", "region-dependent defaults taken for {region}")?
                    .replace("{region}", r),
            );
        }
    }
    if !rep.defaulted.is_empty() {
        notes.push(
            note_text("settings", "settings defaulted: {items}")?
                .replace("{items}", &rep.defaulted.join(", ")),
        );
    }
    if !rep.zero.is_empty() {
        notes.push(
            note_text(
                "zero_settings",
                "settings without a default are zero: {items}",
            )?
            .replace("{items}", &rep.zero.join(", ")),
        );
    }
    if home_missing {
        notes.extend(statement_note(fi, "home"));
    }
    if doc.get("unknown_hex").is_none() {
        notes.extend(statement_note(fi, "unknown_fillers"));
        notes.extend(statement_note(fi, "zero_ranges"));
    }
    notes.extend(statement_note(fi, "blank_slots"));
    if ["vfo", "pmg", "special.wx"]
        .iter()
        .any(|k| walker::get_path(doc, k).is_none())
    {
        notes.extend(statement_note(fi, "unlisted_blocks"));
    }
    // the statements of the format itself (the clone stream, the RT container); the image format's were given above
    if to != img_key {
        for s in f["statements"].as_array().into_iter().flatten() {
            notes.extend(s["note"].as_str().map(str::to_owned));
        }
    }
    let (document, filled) = complete_entries(
        doc,
        &["channels", "pms", "home"],
        "cross_ftx1_to_ft3185",
        "ft3185_defaults",
    )?;
    if filled > 0 {
        notes.extend(statement_note(fi, "entry_keys").map(|n| format!("{n} ({filled} entries)")));
    }
    Ok(Defaulted {
        template,
        document,
        notes,
    })
}
