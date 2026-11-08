//! Builds without a template (SPEC R9, rule `template_free` of `spec/dictionary/normalisation.json`).
//!
//! A document that lacks the container facts of its format (a plain export, a converted fragment, a hand-written
//! channel list) is merged into a *default template*: a file of the target format that this module makes from the
//! spec alone. The factory defaults of the settings come from the menu dictionaries (`default`, `default_by_region`,
//! `default_doc`), the constants of the containers and the fillers of the undecoded ranges from the rule, the FTX-1
//! HOME defaults from rule `cross_home` (the table the conversion uses, too). The builders then merge the document
//! into that template exactly as into a real one (rule `import_merge`), so the keys a document has are never replaced.
//!
//! Which formats may be built this way, and how each range is filled, is data (the statements of the rule); this
//! module evaluates it and reports every defaulted setting or range as a note. The FTX-1 RT and MENU files are
//! refused with the rule's text. Writes to a radio never use these defaults (docs/SAFETY.md).

use serde_json::{json, Map, Value};

use crate::error::{Error, Result};
use crate::format::{ft3185_image, ft3185_rt, ftx1_adms, ftx1_image, ftx1_sd, walker};
use crate::spec::spec;

/// The default template of a build and the notes that say what it defaulted.
#[derive(Debug, Clone)]
pub struct Defaulted {
    pub template: Vec<u8>,
    /// The document with the keys its channel entries lack filled in (`None`: nothing to fill).
    pub document: Option<Value>,
    pub notes: Vec<String>,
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

/// `doc` with the keys its entries of `lists` lack taken from the entry defaults of the conversion rule `rule` (field
/// `field`): the same defaults that complete a converted channel. The number of entries completed is returned.
fn complete_entries(
    doc: &Value,
    lists: &[&str],
    rule: &str,
    field: &str,
) -> Result<(Option<Value>, usize)> {
    let defaults = spec()?
        .normalisation_rule(rule)
        .map(|r| &r["params"][field])
        .filter(|d| d.is_object())
        .ok_or_else(|| bad(format!("rule {rule} has no {field}")))?;
    let mut out = doc.clone();
    let mut n = 0;
    for list in lists {
        if let Some(Value::Array(entries)) = walker::get_path_mut(&mut out, list) {
            for e in entries {
                if fill_missing(e, defaults, &["freq_hz", "slot", "number"]) {
                    n += 1;
                }
            }
        }
    }
    Ok((if n > 0 { Some(out) } else { None }, n))
}

fn params() -> Result<&'static Value> {
    spec()?
        .normalisation_rule("template_free")
        .and_then(|r| r.get("params"))
        .ok_or_else(|| Error::Spec("normalisation.json: no rule template_free".into()))
}

fn bad(m: impl Into<String>) -> Error {
    Error::Spec(format!("template_free: {}", m.into()))
}

/// The regions the defaults distinguish (`--region`).
pub fn regions() -> Result<Vec<String>> {
    Ok(params()?["regions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect())
}

/// The canonical name of the region `name` (case does not matter), or a request error that lists the regions.
pub fn region_name(name: &str) -> Result<String> {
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

/// The key of the rule's `formats` for building `to` from `doc`.
fn format_key(to: &str, doc: &Value) -> Result<Option<String>> {
    let formats = &params()?["formats"];
    let key = if to == "ftx1_sd" {
        match ftx1_sd::doc_kind(doc) {
            Some(kind) => format!("ftx1_sd_{kind}"),
            None => return Ok(None),
        }
    } else {
        to.to_owned()
    };
    Ok(formats.get(&key).map(|_| key))
}

fn statement_note(f: &Value, id: &str) -> Option<String> {
    f["statements"]
        .as_array()?
        .iter()
        .find(|s| s["id"] == id)
        .and_then(|s| s["note"].as_str())
        .map(str::to_owned)
}

/// The default template for building `to` from `doc` without a template, with the notes. `Ok(None)`: the document is
/// complete (it carries the container facts of its format), or `to` is not a format the rule knows; the builder runs
/// as before. `TemplateRequired` carries the rule's reason for a format that cannot be built from defaults.
pub fn template_free(to: &str, doc: &Value, region: Option<&str>) -> Result<Option<Defaulted>> {
    let region = region.map(region_name).transpose()?;
    let Some(key) = format_key(to, doc)? else {
        return Ok(None);
    };
    let f = &params()?["formats"][key.as_str()];
    let complete = f["complete_when"]
        .as_str()
        .is_some_and(|p| walker::get_path(doc, p).is_some());
    if complete {
        return Ok(None);
    }
    if f["allowed"] != true {
        let why = f["refusal"]
            .as_str()
            .ok_or_else(|| bad(format!("{key} is refused without a text")))?;
        return Err(Error::TemplateRequired(why.to_owned()));
    }
    if let Some(l) = doc.get("layout").and_then(Value::as_str) {
        let layouts = f["layouts"].as_array();
        if layouts.is_some_and(|a| !a.iter().any(|x| x == l)) {
            return Err(Error::TemplateRequired(format!(
                "a file of layout {l} cannot be built from defaults (only layout {} is known well enough); name a template (--template)",
                f["layouts"][0].as_str().unwrap_or("new")
            )));
        }
    }
    match to {
        "ftx1_image" | "ftx1_adms" | "ftx1_sd" => ftx1(to, f, doc).map(Some),
        _ => ft3185(to, f, doc, region.as_deref()).map(Some),
    }
}

// ---------------------------------------------------------------------------------------------------------- FTX-1

fn ftx1(to: &str, f: &Value, doc: &Value) -> Result<Defaulted> {
    let home = crate::convert::ftx1_home_defaults()?;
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
    let image = ftx1_image::encode(&Value::Object(d.clone()), None)?;
    let template = if to == "ftx1_adms" {
        let defaults = f["document_defaults"]
            .as_object()
            .ok_or_else(|| bad("ftx1_adms has no document_defaults"))?;
        for (path, v) in defaults {
            walker::set_path(&mut d, path, v.clone());
        }
        ftx1_adms::build_file(&Value::Object(d), &image)?
    } else {
        image
    };
    let mut notes = Vec::new();
    for id in ["container", "comments"] {
        if to == "ftx1_adms" {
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

// ------------------------------------------------------------------------------------------------------- FT-3185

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
fn ft3185_settings(
    doc: &Value,
    region: Option<&str>,
    out: &mut Map<String, Value>,
) -> Result<SettingsReport> {
    let menu = &spec()?.menu_ft3185;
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
fn ft3185_fillers(f: &Value) -> Result<Vec<Value>> {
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

fn ft3185_home(f: &Value, region: &str) -> Result<Value> {
    let h = &f["home"];
    let rule = spec()?
        .normalisation_rule("cross_ftx1_to_ft3185")
        .ok_or_else(|| bad("no rule cross_ftx1_to_ft3185"))?;
    let mut e = rule["params"]["ft3185_defaults"]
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
    let fi = &params()?["formats"][img_key];
    let mut settings = Map::new();
    let rep = ft3185_settings(doc, region, &mut settings)?;
    let home_missing = doc
        .get("home")
        .and_then(Value::as_array)
        .is_none_or(|h| h.is_empty());
    if region.is_none() && (!rep.needs_region.is_empty() || home_missing) {
        let mut what = rep.needs_region.clone();
        if home_missing {
            what.push("the HOME frequency".into());
        }
        return Err(Error::Request(format!(
            "this build needs the region of the radio (--region {}): the factory defaults of {} depend on it and no default is chosen silently",
            regions()?.join("|"),
            what.join(", ")
        )));
    }
    let mut d = Map::new();
    d.insert("radio".into(), "FT-3185".into());
    d.insert("model_code".into(), "AH087N".into());
    d.insert("settings".into(), Value::Object(settings));
    if let Some(r) = region {
        d.insert("home".into(), Value::Array(vec![ft3185_home(fi, r)?]));
    }
    d.insert("unknown_hex".into(), Value::Array(ft3185_fillers(fi)?));
    let defaults = Value::Object(d);
    let image = ft3185_image::encode(&defaults, None, false)?;
    let template = if to == "ft3185_rt" {
        let blank = ft3185_rt::blank_file(&image, f)?;
        ft3185_rt::import(&defaults, Some(&blank))?
    } else {
        image
    };

    let mut notes = Vec::new();
    if let Some(r) = region {
        if !rep.defaulted.is_empty() || home_missing {
            notes.push(
                params()?["notes"]["region"]
                    .as_str()
                    .unwrap_or("region-dependent defaults taken for {region}")
                    .replace("{region}", r),
            );
        }
    }
    if !rep.defaulted.is_empty() {
        notes.push(
            params()?["notes"]["settings"]
                .as_str()
                .unwrap_or("settings defaulted: {items}")
                .replace("{items}", &rep.defaulted.join(", ")),
        );
    }
    if !rep.zero.is_empty() {
        notes.push(
            params()?["notes"]["zero_settings"]
                .as_str()
                .unwrap_or("settings without a default are zero: {items}")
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions_come_from_the_rule() {
        assert_eq!(regions().unwrap(), ["USA", "Asia", "Europe"]);
        assert_eq!(region_name("usa").unwrap(), "USA");
        assert!(
            matches!(region_name("Mars"), Err(Error::Request(m)) if m.contains("USA, Asia, Europe"))
        );
    }

    #[test]
    fn defaults_of_the_menu_items_are_document_values() {
        let it = json!({"default": "OFF", "value": {"type": "enum"}});
        assert_eq!(default_value(&it), Some(json!("OFF")));
        let it = json!({"default": "5", "value": {"type": "int"}});
        assert_eq!(default_value(&it), Some(json!(5)));
        let it = json!({"default": "", "value": {"type": "text_list"}});
        assert_eq!(default_value(&it), None);
        let it = json!({"default": "F1 HOME", "default_doc": {"F1": "HOME"}, "value": {"type": "function_list"}});
        assert_eq!(default_value(&it), Some(json!({"F1": "HOME"})));
    }

    #[test]
    fn a_complete_document_and_an_unknown_format_need_no_defaults() {
        let doc = json!({"vendor": {"adms19": {"container": {}}}});
        assert!(template_free("ftx1_adms", &doc, None).unwrap().is_none());
        assert!(template_free("no_such_format", &doc, None)
            .unwrap()
            .is_none());
    }

    #[test]
    fn the_formats_that_carry_the_menu_are_refused_with_the_reason() {
        for (to, doc) in [
            ("ftx1_rt", json!({"channels": []})),
            ("ftx1_sd", json!({"settings": {}})),
        ] {
            match template_free(to, &doc, None) {
                Err(Error::TemplateRequired(m)) => {
                    assert!(
                        m.contains("factory value of most of them is not documented"),
                        "{to}"
                    )
                }
                other => panic!("{to}: {other:?}"),
            }
        }
    }

    #[test]
    fn the_ft3185_needs_a_region_and_names_what_depends_on_it() {
        let doc = json!({"radio": "FT-3185", "channels": []});
        match template_free("ft3185_image", &doc, None) {
            Err(Error::Request(m)) => {
                assert!(m.contains("--region USA|Asia|Europe"));
                assert!(m.contains("tot") && m.contains("prg_p4") && m.contains("HOME"));
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(
            template_free("ft3185_image", &doc, Some("Mars")),
            Err(Error::Request(_))
        ));
    }

    #[test]
    fn only_the_new_layout_of_the_adms_file_can_be_built_from_defaults() {
        let doc = json!({"layout": "old"});
        assert!(matches!(
            template_free("ftx1_adms", &doc, None),
            Err(Error::TemplateRequired(m)) if m.contains("layout old")
        ));
    }

    #[test]
    fn the_region_decides_the_defaults() {
        let doc = json!({"radio": "FT-3185", "channels": []});
        let mut got = Vec::new();
        for r in ["USA", "Europe"] {
            let t = template_free("ft3185_image", &doc, Some(r))
                .unwrap()
                .unwrap();
            let parsed = crate::parse(&t.template).unwrap();
            let d = parsed.export(crate::ExportOptions::default()).unwrap();
            got.push((
                d["settings"]["tot"].clone(),
                d["settings"]["prg_p4"].clone(),
                d["home"][0]["freq_hz"].clone(),
            ));
            assert!(t
                .notes
                .iter()
                .any(|n| n.contains(&format!("taken for {r}"))));
        }
        assert_eq!(got[0], (json!("3MIN"), json!("WX-CH"), json!(146_520_000)));
        assert_eq!(got[1], (json!("OFF"), json!("T-CALL"), json!(144_000_000)));
    }

    #[test]
    fn every_allowed_format_builds_from_an_empty_document_and_passes_the_check() {
        for (to, doc) in [
            ("ftx1_adms", json!({"radio": "FTX-1"})),
            ("ftx1_image", json!({"radio": "FTX-1"})),
            ("ftx1_sd", json!({"radio": "FTX-1", "channels": []})),
            ("ft3185_image", json!({"radio": "FT-3185"})),
            ("ft3185_wire", json!({"radio": "FT-3185"})),
            ("ft3185_rt", json!({"radio": "FT-3185"})),
        ] {
            let (bytes, notes) = crate::import_with_notes(
                &doc,
                crate::ImportOptions {
                    to: Some(to.into()),
                    region: Some("Europe".into()),
                    ..crate::ImportOptions::default()
                },
            )
            .unwrap_or_else(|e| panic!("{to}: {e}"));
            let report = crate::check_report(&bytes).unwrap();
            assert_eq!(report.errors(), 0, "{to}: {:?}", report.findings);
            assert!(!notes.is_empty(), "{to}");
            assert_eq!(
                crate::parse(&bytes).unwrap().build().unwrap(),
                bytes,
                "{to}"
            );
        }
    }

    #[test]
    fn the_ft3185_template_holds_every_default_of_the_menu() {
        let t = template_free("ft3185_image", &json!({"radio": "FT-3185"}), Some("USA"))
            .unwrap()
            .unwrap();
        let d = crate::parse(&t.template)
            .unwrap()
            .export(crate::ExportOptions::default())
            .unwrap();
        let s = &d["settings"];
        for (k, v) in [
            ("apo", "OFF"),
            ("beep", "LOW"),
            ("dtmf", "MANUAL"),
            ("dt_dly", "450MS"),
            ("pag_cdr", "05.47"),
            ("rpt_ars", "ON"),
            ("tot", "3MIN"),
            ("wx_vol", "NOR.VOL"),
        ] {
            assert_eq!(s[k], v, "{k}");
        }
        assert_eq!(s["function_list"]["F1"], "home");
        assert_eq!(s["function_list"]["F6"], "dcs_cod");
        assert_eq!(s["function_list"]["F7"], "-");
        assert_eq!(s["other"]["dtmf_selection"], 0);
        // a setting the document names is not replaced
        let own = json!({"radio": "FT-3185", "settings": {"apo": "8.0H"}});
        let (bytes, notes) = crate::import_with_notes(
            &own,
            crate::ImportOptions {
                to: Some("ft3185_image".into()),
                region: Some("USA".into()),
                ..crate::ImportOptions::default()
            },
        )
        .unwrap();
        let d = crate::parse(&bytes)
            .unwrap()
            .export(crate::ExportOptions::default())
            .unwrap();
        assert_eq!(d["settings"]["apo"], "8.0H");
        assert_eq!(d["settings"]["beep"], "LOW");
        assert!(notes.iter().all(|n| !n.contains("apo,")), "{notes:?}");
    }

    #[test]
    fn the_ftx1_defaults_are_values_of_their_items() {
        let menu = &spec().unwrap().menu_ftx1;
        let mut n = 0;
        for list in ["items", "function_items"] {
            for it in menu[list].as_array().unwrap() {
                let (Some(text), Some(dk)) = (it["default"].as_str(), it["doc_key"].as_str())
                else {
                    continue;
                };
                let v = match it["value"]["type"].as_str() {
                    Some("int") => json!(text.parse::<i64>().unwrap()),
                    _ => json!(text),
                };
                let item = crate::menu::ftx1_item(dk).unwrap_or_else(|| panic!("{dk}"));
                assert!(item.encode(&v).is_ok(), "{dk}: {text}");
                assert!(
                    it["default_evidence"].is_null() == it["default_source"].is_null(),
                    "{dk}"
                );
                n += 1;
            }
        }
        // 19 printed by the CAT manual, 7 smart-beaconing values and 3 function items seen in files
        assert_eq!(n, 19 + 7 + 3);
        // the factory word of TUN/LIN PORT SELECT is none of the item's values: no default
        let tun = menu["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["key"] == "03-01-03")
            .unwrap();
        assert!(tun.get("default").is_none());
    }
}
