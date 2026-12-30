//! Builds without a template (SPEC R9, rule `template_free` of the normalisation data).
//!
//! A document that lacks the container facts of its format (a plain export, a converted fragment, a hand-written
//! channel list) is merged into a *default template*: a file of the target format that this module makes from the
//! spec alone. The constants of the containers come from the rule, the HOME defaults from rule `cross_home` (the table
//! the conversion uses, too) and the entry defaults from `ftx1_defaults` of rule `cross_ft3185_to_ftx1`. The builders
//! then merge the document into that template exactly as into a real one (rule `import_merge`), so the keys a document
//! has are never replaced.
//!
//! Which formats may be built this way, and how each range is filled, is data (the statements of the rule); this
//! module evaluates it and reports every defaulted range as a note. The RT and MENU files are refused with the text of
//! the rule. Writes to a radio never use these defaults (docs/SAFETY.md).

use rigpack_codec::format::walker::{get_path, get_path_mut, set_path};
use rigpack_codec::{Error, Result};
use serde_json::{Map, Value};

use crate::normalise::params;
use crate::{adms, image, sd};

/// The default template of a build and the notes that say what it defaulted.
#[derive(Debug, Clone)]
pub(crate) struct Defaulted {
    pub template: Vec<u8>,
    /// The document with the keys its channel entries lack filled in (`None`: nothing to fill).
    pub document: Option<Value>,
    pub notes: Vec<String>,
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
pub(crate) fn complete_entries(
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
        if let Some(Value::Array(entries)) = get_path_mut(&mut out, list) {
            for e in entries {
                if fill_missing(e, defaults, &["freq_hz", "slot", "number"]) {
                    n += 1;
                }
            }
        }
    }
    Ok((if n > 0 { Some(out) } else { None }, n))
}

/// The note of statement `id` of a format entry of the rule.
pub(crate) fn statement_note(f: &Value, id: &str) -> Option<String> {
    f["statements"]
        .as_array()?
        .iter()
        .find(|s| s["id"] == id)
        .and_then(|s| s["note"].as_str())
        .map(str::to_owned)
}

/// The key of the rule's `formats` for building `to` from `doc`.
fn format_key(to: &str, doc: &Value) -> Result<Option<String>> {
    let formats = &params("template_free")?["formats"];
    let key = if to == sd::FORMAT {
        match sd::doc_kind(doc) {
            Some(kind) => format!("ftx1_sd_{kind}"),
            None => return Ok(None),
        }
    } else {
        to.to_owned()
    };
    Ok(formats.get(&key).map(|_| key))
}

/// The default template for building `to` from `doc` without a template, with the notes. `Ok(None)`: the document is
/// complete (it carries the container facts of its format), or `to` is not a format the rule knows; the builder runs as
/// before. A format that cannot be built from defaults is a document error with the text of the rule.
pub(crate) fn template_free(to: &str, doc: &Value) -> Result<Option<Defaulted>> {
    let Some(key) = format_key(to, doc)? else {
        return Ok(None);
    };
    let f = &params("template_free")?["formats"][key.as_str()];
    let complete = f["complete_when"]
        .as_str()
        .is_some_and(|p| get_path(doc, p).is_some());
    if complete {
        return Ok(None);
    }
    if f["allowed"] != true {
        let why = f["refusal"]
            .as_str()
            .ok_or_else(|| bad(format!("{key} is refused without a text")))?;
        return Err(Error::Document(why.to_owned()));
    }
    if let Some(l) = doc.get("layout").and_then(Value::as_str) {
        let layouts = f["layouts"].as_array();
        if layouts.is_some_and(|a| !a.iter().any(|x| x == l)) {
            return Err(Error::Document(format!(
                "a file of layout {l} cannot be built from defaults (only layout {} is known well enough); name a template (--template)",
                f["layouts"][0].as_str().unwrap_or("new")
            )));
        }
    }
    ftx1(to, f, doc).map(Some)
}

/// The FTX-1 HOME entry a band gets when nothing names its frequency: the entry defaults with the frequency and mode of
/// the band's default (rule `cross_home`).
fn home_default(rp: &Value, h: &Value, d: &Value) -> Result<Value> {
    let mut e: Map<String, Value> = rp["ftx1_defaults"].as_object().cloned().unwrap_or_default();
    e.insert("name".into(), Value::String(String::new()));
    e.insert("freq_hz".into(), d["freq_hz"].clone());
    e.insert("mode".into(), d["mode"].clone());
    for k in h["omit_keys"].as_array().into_iter().flatten() {
        if let Some(k) = k.as_str() {
            e.remove(k);
        }
    }
    e.insert("band".into(), d["band"].clone());
    e.insert("index".into(), d["index"].clone());
    Ok(Value::Object(e))
}

/// The five FTX-1 HOME entries of the defaults of rule `cross_home`, in index order.
fn home_defaults() -> Result<Vec<Value>> {
    let rp = params("cross_ft3185_to_ftx1")?;
    let h = &params("cross_home")?["ft3185_to_ftx1"];
    h["defaults"]
        .as_array()
        .ok_or_else(|| bad("cross_home has no defaults"))?
        .iter()
        .map(|d| home_default(rp, h, d))
        .collect()
}

fn ftx1(to: &str, f: &Value, doc: &Value) -> Result<Defaulted> {
    let home = home_defaults()?;
    let mut d = Map::new();
    d.insert("radio".into(), "FTX-1".into());
    d.insert("layout".into(), "new".into());
    // the bands the document does not list
    let listed: Vec<i64> = doc
        .get("home")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| e.get("index").and_then(Value::as_i64))
        .collect();
    let missing: Vec<String> = home
        .iter()
        .filter(|h| !listed.contains(&h["index"].as_i64().unwrap_or(-1)))
        .filter_map(|h| h["band"].as_str().map(str::to_owned))
        .collect();
    d.insert("home".into(), Value::Array(home));
    let image = image::encode(&Value::Object(d.clone()), None)?;
    let template = if to == adms::FORMAT {
        let defaults = f["document_defaults"]
            .as_object()
            .ok_or_else(|| bad("ftx1_adms has no document_defaults"))?;
        for (path, v) in defaults {
            set_path(&mut d, path, v.clone());
        }
        adms::build_file(&Value::Object(d), &image)?
    } else {
        image
    };
    let mut notes = Vec::new();
    if to == adms::FORMAT {
        for id in ["container", "comments"] {
            notes.extend(statement_note(f, id));
        }
    }
    if !missing.is_empty() {
        let n = statement_note(f, "home_bands").unwrap_or_default();
        notes.push(format!("{n}: {}", missing.join(", ")));
    }
    for id in ["blank_slots", "image_blocks", "pad_and_header"] {
        notes.extend(statement_note(f, id));
    }
    let (document, filled) = complete_entries(
        doc,
        &["channels", "pms", "home"],
        "cross_ft3185_to_ftx1",
        "ftx1_defaults",
    )?;
    if filled > 0 {
        notes.extend(statement_note(f, "entry_keys").map(|n| format!("{n} ({filled} entries)")));
    }
    Ok(Defaulted {
        template,
        document,
        notes,
    })
}
