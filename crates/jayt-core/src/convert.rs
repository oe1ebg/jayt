//! Cross-radio conversion FTX-1 <-> FT-3185 on radio documents (R9, R11). It works on documents only: no format
//! module is involved. Every table (slot map, HOME defaults, tone/mode/power/offset rules, the name character set,
//! the 136-174 MHz filter, the not-carried notes) comes from the rules `cross_slot_map`, `cross_home`,
//! `cross_name_filter`, `cross_ft3185_to_ftx1`, `cross_ftx1_to_ft3185` and `cross_template` of
//! `spec/dictionary/normalisation.json`; this module only evaluates them. The rules are what the conformance cases
//! `conformance/normalisation/cross_*.json` were agreed on.
//!
//! The result of a rule is a *fragment* (`channels`, `pms`, `home`) plus the notes of the whole conversion. A
//! conversion to the FT-3185 may name a template (rule `cross_template`); [`convert`] merges the fragment into it.
//! Without one the fragment stands alone and the builder of the target file fills the rest from the defaults of rule
//! `template_free`.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::error::{Error, Result};
use crate::spec::spec;

/// A converted fragment and the notes of the conversion (each distinct text once, sorted, with ` (N entries)`).
#[derive(Debug, Clone, PartialEq)]
pub struct Conversion {
    pub fragment: Value,
    pub notes: Vec<String>,
}

/// Rule key for converting a document of radio `from` ("FTX-1" or "FT-3185").
pub fn rule_for_source(from: &str) -> Option<&'static str> {
    match from {
        "FT-3185" => Some("cross_ft3185_to_ftx1"),
        "FTX-1" => Some("cross_ftx1_to_ft3185"),
        _ => None,
    }
}

fn rule(key: &str) -> Result<&'static Value> {
    spec()?
        .normalisation_rule(key)
        .and_then(|r| r.get("params"))
        .ok_or_else(|| Error::Spec(format!("normalisation.json: no rule {key}")))
}

fn p<'a>(v: &'a Value, key: &str) -> Result<&'a Value> {
    v.get(key)
        .ok_or_else(|| Error::Spec(format!("normalisation.json: missing `{key}`")))
}

fn s<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    p(v, key)?
        .as_str()
        .ok_or_else(|| Error::Spec(format!("normalisation.json: `{key}` is not a string")))
}

fn n(v: &Value, key: &str) -> Result<i64> {
    p(v, key)?
        .as_i64()
        .ok_or_else(|| Error::Spec(format!("normalisation.json: `{key}` is not an integer")))
}

fn strings(v: &Value) -> Vec<&str> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

fn obj(v: &Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

/// Notes with the number of entries each concerns.
#[derive(Default)]
struct Notes(BTreeMap<String, usize>);

impl Notes {
    fn add(&mut self, text: impl Into<String>) {
        *self.0.entry(text.into()).or_insert(0) += 1;
    }

    /// Sorted by text; `N >= 2` entries get ` (N entries)`.
    fn render(self) -> Vec<String> {
        self.0
            .into_iter()
            .map(|(t, c)| {
                if c < 2 {
                    t
                } else {
                    format!("{t} ({c} entries)")
                }
            })
            .collect()
    }
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(x)) => x.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(t)) => !t.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

fn int_of(v: &Value, key: &str, default: i64) -> i64 {
    v.get(key).and_then(Value::as_i64).unwrap_or(default)
}

fn slot_of(entry: &Value, list: &str) -> Result<i64> {
    entry
        .get("slot")
        .and_then(Value::as_i64)
        .ok_or_else(|| Error::Document(format!("an entry of `{list}` has no integer `slot`")))
}

/// A dotted path into a document (`null` counts as absent).
fn section<'a>(doc: &'a Value, path: &str) -> Option<&'a Value> {
    let mut cur = doc;
    for part in path.split('.') {
        cur = cur.as_object()?.get(part)?;
    }
    if cur.is_null() {
        None
    } else {
        Some(cur)
    }
}

fn has_content(sec: &Value) -> bool {
    match sec.as_array() {
        Some(list) => list.iter().any(|e| {
            e.is_object() && (e.get("used") == Some(&Value::Bool(true)) || truthy(e.get("name")))
        }),
        None => true,
    }
}

fn document_notes(params: &Value, doc: &Value, notes: &mut Notes) -> Result<()> {
    for dn in p(params, "document_notes")?
        .as_array()
        .into_iter()
        .flatten()
    {
        let content = s(dn, "when")? == "content";
        for sec_path in strings(p(dn, "sections")?) {
            let hit = match section(doc, sec_path) {
                None => false,
                Some(sec) if content => has_content(sec),
                Some(sec) => {
                    !matches!(sec.as_array(), Some(a) if a.is_empty())
                        && !matches!(sec.as_object(), Some(o) if o.is_empty())
                }
            };
            if hit {
                notes.add(s(dn, "note")?.replace("{section}", sec_path));
                if content {
                    break;
                }
            }
        }
    }
    Ok(())
}

fn pms_label(slots: &Value, index: i64, side: &str) -> Result<String> {
    let pms = p(slots, "pms")?;
    let base = n(pms, &format!("{side}_pair_base"))?;
    let prefix = if index % 2 == 0 {
        s(pms, "low_prefix")?
    } else {
        s(pms, "high_prefix")?
    };
    Ok(format!("{prefix}{}", index / 2 + base))
}

fn shown(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(t)) => t.clone(),
        Some(Value::Null) | None => "None".to_owned(),
        Some(other) => other.to_string(),
    }
}

/// The tone of `src` (or the default of `e`) kept, or written as the rule's `otherwise` with the rule's note.
fn convert_tone(
    src: &Value,
    e: &mut Map<String, Value>,
    tone_rule: &Value,
    notes: &mut Notes,
) -> Result<()> {
    let tone = src.get("tone").or_else(|| e.get("tone")).cloned();
    match tone.as_ref().and_then(Value::as_str) {
        Some(t) if strings(p(tone_rule, "keep")?).contains(&t) => {
            e.insert("tone".into(), Value::String(t.to_owned()));
        }
        _ => {
            e.insert("tone".into(), p(tone_rule, "otherwise")?.clone());
            notes.add(s(tone_rule, "note")?.replace("{tone}", &shown(tone.as_ref())));
        }
    }
    Ok(())
}

/// FT-3185 entry -> FTX-1 entry (without slot, number).
fn ftx1_from_ft3185(src: &Value, rp: &Value, notes: &mut Notes) -> Result<Map<String, Value>> {
    let mut e = obj(p(rp, "ftx1_defaults")?);
    for k in strings(p(rp, "copy")?) {
        if let Some(v) = src.get(k) {
            e.insert(k.to_owned(), v.clone());
        }
    }
    let mode = p(rp, "mode")?;
    let keep = strings(p(mode, "keep")?);
    let new_mode = match src.get("mode").and_then(Value::as_str) {
        Some(m) if keep.contains(&m) => m,
        _ => s(mode, "otherwise")?,
    };
    e.insert("mode".into(), Value::String(new_mode.to_owned()));
    convert_tone(src, &mut e, p(rp, "tone")?, notes)?;

    let decode = p(rp, "decode")?;
    for c in p(decode, "checks")?.as_array().into_iter().flatten() {
        let enc = src.get(s(c, "encode_key")?);
        let dec = src.get(s(c, "decode_key")?).or(enc);
        if dec != enc {
            notes.add(s(decode, "note")?);
            break;
        }
    }
    let inv = p(rp, "dcs_invert")?;
    if truthy(src.get(s(inv, "key")?)) {
        notes.add(s(inv, "note")?);
    }
    let pw = p(rp, "power")?;
    if src.get(s(pw, "key")?).unwrap_or(p(pw, "kept")?) != p(pw, "kept")? {
        notes.add(s(pw, "note")?);
    }

    let o = p(rp, "offset")?;
    let rpt = src.get("rpt").and_then(Value::as_str).unwrap_or("SIMP");
    let off = int_of(src, "offset_hz", 0);
    let freq = int_of(src, "freq_hz", 0);
    let directions = p(o, "directions")?;
    if truthy(src.get("split")) {
        let sp = p(o, "split")?;
        e.extend(obj(p(sp, "set")?));
        e.insert(
            s(sp, "tx_into")?.to_owned(),
            Value::from(int_of(src, s(sp, "tx_key")?, 0)),
        );
    } else if directions.get(rpt).is_some() && off != 0 && off != n(o, "standard_offset_hz")? {
        let ns = p(o, "non_standard")?;
        e.extend(obj(p(ns, "set")?));
        let sign = directions[rpt].as_i64().unwrap_or(0);
        e.insert(s(ns, "tx_into")?.to_owned(), Value::from(freq + sign * off));
        notes.add(s(ns, "note")?);
    } else {
        let ow = p(o, "otherwise")?;
        let keep = strings(p(ow, "rpt_keep")?);
        let r = if keep.contains(&rpt) {
            rpt
        } else {
            s(ow, "rpt_default")?
        };
        e.insert("rpt".into(), Value::String(r.to_owned()));
    }
    Ok(e)
}

/// FTX-1 entry -> FT-3185 entry (without slot, number, index).
fn ft3185_from_ftx1(
    src: &Value,
    rp: &Value,
    nf: &Value,
    notes: &mut Notes,
) -> Result<Map<String, Value>> {
    let mut e = obj(p(rp, "ft3185_defaults")?);
    for k in strings(p(rp, "copy")?) {
        if let Some(v) = src.get(k) {
            e.insert(k.to_owned(), v.clone());
        }
    }
    // cross_name_filter: upper case, remove characters outside the set, cut to max_chars (the rule's `order`)
    let name = src.get("name").and_then(Value::as_str).unwrap_or("");
    let charset = s(nf, "charset")?;
    let max = usize::try_from(n(nf, "max_chars")?).unwrap_or(0);
    let up = if nf["upper_case"].as_bool().unwrap_or(false) {
        name.to_uppercase()
    } else {
        name.to_owned()
    };
    let new: String = up
        .chars()
        .filter(|c| charset.contains(*c))
        .take(max)
        .collect();
    if new != name {
        notes.add(s(nf, "note")?);
    }
    e.insert("show_name".into(), Value::Bool(!new.is_empty()));
    e.insert("name".into(), Value::String(new));

    let tone_rule = p(rp, "tone")?;
    convert_tone(src, &mut e, tone_rule, notes)?;
    for (dec, enc) in obj(p(tone_rule, "decode_equals_encode")?) {
        let v = e
            .get(enc.as_str().unwrap_or_default())
            .cloned()
            .unwrap_or(Value::Null);
        e.insert(dec, v);
    }

    let t = p(rp, "tx")?;
    let freq = e.get("freq_hz").and_then(Value::as_i64).unwrap_or(0);
    if truthy(src.get("split")) {
        let sp = p(t, "split")?;
        e.extend(obj(p(sp, "set")?));
        e.insert(
            s(sp, "tx_into")?.to_owned(),
            Value::from(int_of(src, "tx_freq_hz", 0)),
        );
        return Ok(e);
    }
    let directions = p(t, "directions")?;
    let tx = if truthy(src.get("tx_hz")) {
        int_of(src, "tx_hz", 0)
    } else {
        match src
            .get("rpt")
            .and_then(Value::as_str)
            .and_then(|r| directions.get(r))
        {
            Some(sign) => freq + sign.as_i64().unwrap_or(0) * n(t, "standard_offset_hz")?,
            None => freq,
        }
    };
    if tx != freq {
        let d = p(t, "different")?;
        let r = if tx < freq { "rpt_below" } else { "rpt_above" };
        e.insert("rpt".into(), p(d, r)?.clone());
        e.insert("offset_hz".into(), Value::from((freq - tx).abs()));
    } else {
        let same = p(t, "same")?;
        e.insert("rpt".into(), p(same, "rpt")?.clone());
        e.insert("offset_hz".into(), p(same, "offset_hz")?.clone());
    }
    e.insert("split".into(), Value::Bool(false));
    Ok(e)
}

/// The note for the range and mode filters, or `None` when the entry is accepted.
fn drop_reason(src: &Value, rp: &Value) -> Result<Option<String>> {
    let a = p(rp, "accept")?;
    let f = int_of(src, "freq_hz", 0);
    if f < n(a, "freq_min_hz")? || f > n(a, "freq_max_hz")? {
        return Ok(Some(s(p(rp, "notes")?, "range")?.to_owned()));
    }
    let ok = src
        .get("mode")
        .and_then(Value::as_str)
        .is_some_and(|m| strings(&a["modes"]).contains(&m));
    if !ok {
        return Ok(Some(
            s(p(rp, "notes")?, "mode")?.replace("{mode}", &shown(src.get("mode"))),
        ));
    }
    Ok(None)
}

fn merge(mut head: Map<String, Value>, tail: Map<String, Value>) -> Value {
    head.extend(tail);
    Value::Object(head)
}

fn list<'a>(doc: &'a Value, key: &str) -> Result<Option<&'a Vec<Value>>> {
    match doc.get(key) {
        None => Ok(None),
        Some(Value::Array(a)) => Ok(Some(a)),
        Some(_) => Err(Error::Document(format!("`{key}` is not a list"))),
    }
}

/// The FTX-1 HOME entry of band default `d` (rule `cross_home`): the entry `e` without the keys of `omit_keys`, under
/// the band name and index.
fn home_entry(mut e: Map<String, Value>, d: &Value, h: &Value) -> Result<Value> {
    for k in strings(p(h, "omit_keys")?) {
        e.remove(k);
    }
    let head = obj(&serde_json::json!({"band": p(d, "band")?, "index": p(d, "index")?}));
    Ok(merge(head, e))
}

/// The FTX-1 HOME entry a band gets when nothing names its frequency: the FTX-1 entry defaults with the frequency and
/// mode of the band's default (rule `cross_home`).
fn home_default(rp: &Value, h: &Value, d: &Value) -> Result<Value> {
    let mut e = obj(p(rp, "ftx1_defaults")?);
    e.insert("name".into(), Value::String(String::new()));
    e.insert("freq_hz".into(), p(d, "freq_hz")?.clone());
    e.insert("mode".into(), p(d, "mode")?.clone());
    home_entry(e, d, h)
}

/// The five FTX-1 HOME entries of the defaults of rule `cross_home` (HF, 50 MHz, AIR, 144 MHz, 430 MHz), in index
/// order. One table serves the conversion from the FT-3185 and every FTX-1 file built without a template (rule
/// `template_free`).
pub fn ftx1_home_defaults() -> Result<Vec<Value>> {
    let rp = rule("cross_ft3185_to_ftx1")?;
    let h = p(rule("cross_home")?, "ft3185_to_ftx1")?;
    p(h, "defaults")?
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| home_default(rp, h, d))
        .collect()
}

/// A new memory-channel entry of `radio` (`FTX-1` or `FT-3185`) for `slot`: the slot and number the slot map of rule
/// `cross_slot_map` gives, and the entry defaults of the conversion rules (`ftx1_defaults`, `ft3185_defaults`) for
/// everything else, so the importer has a complete entry. The frequency is 0 until the caller sets it. A slot outside
/// the memory channels of the radio is refused.
pub fn new_channel_entry(radio: &str, slot: i64) -> Result<Value> {
    let c = p(rule("cross_slot_map")?, "channels")?;
    let (number, defaults) = match radio {
        "FTX-1" => {
            if slot < n(c, "ftx1_first_slot")? {
                return Err(Error::Request(format!(
                    "slot {slot} is not a memory channel of the FTX-1"
                )));
            }
            (
                (slot + n(c, "ftx1_number_offset")?).to_string(),
                p(rule("cross_ft3185_to_ftx1")?, "ftx1_defaults")?,
            )
        }
        "FT-3185" => {
            let first = n(c, "ft3185_first_slot")?;
            if slot < first || slot >= first + n(c, "ft3185_count")? {
                return Err(Error::Request(format!(
                    "slot {slot} is not a memory channel of the FT-3185 ({first} to {})",
                    first + n(c, "ft3185_count")? - 1
                )));
            }
            (
                s(c, "ft3185_number")?.replace("{slot}", &slot.to_string()),
                p(rule("cross_ftx1_to_ft3185")?, "ft3185_defaults")?,
            )
        }
        other => return Err(Error::Request(format!("unknown radio {other:?}"))),
    };
    let head = obj(&serde_json::json!({"slot": slot, "number": number}));
    Ok(merge(head, obj(defaults)))
}

fn from_ft3185(doc: &Value) -> Result<Conversion> {
    let rp = rule("cross_ft3185_to_ftx1")?;
    let slots = rule("cross_slot_map")?;
    let home_rule = rule("cross_home")?;
    let mut notes = Notes::default();
    let mut out = Map::new();
    if let Some(src_list) = list(doc, "channels")? {
        let c = p(slots, "channels")?;
        let mut v = Vec::new();
        for src in src_list {
            let e = ftx1_from_ft3185(src, rp, &mut notes)?;
            let slot =
                slot_of(src, "channels")? - n(c, "ft3185_first_slot")? + n(c, "ftx1_first_slot")?;
            let head = obj(&serde_json::json!({
                "slot": slot,
                "number": (slot + n(c, "ftx1_number_offset")?).to_string(),
            }));
            v.push(merge(head, e));
        }
        out.insert("channels".into(), Value::Array(v));
    }
    if let Some(src_list) = list(doc, "pms")? {
        let c = p(slots, "pms")?;
        let mut v = Vec::new();
        for src in src_list {
            let i = slot_of(src, "pms")? - n(c, "ft3185_first_slot")?;
            let e = ftx1_from_ft3185(src, rp, &mut notes)?;
            let head = obj(&serde_json::json!({
                "slot": n(c, "ftx1_first_slot")? + i,
                "number": pms_label(slots, i, "ftx1")?,
            }));
            v.push(merge(head, e));
        }
        out.insert("pms".into(), Value::Array(v));
    }
    let h = p(home_rule, "ft3185_to_ftx1")?;
    if let Some(src_list) = list(doc, "home")? {
        let home_index = n(home_rule, "ft3185_home_index")?;
        let band_index = n(home_rule, "ftx1_band_index")?;
        let given = src_list
            .iter()
            .find(|e| int_of(e, "index", home_index) == home_index && int_of(e, "freq_hz", 0) != 0);
        let mut v = Vec::new();
        for d in p(h, "defaults")?.as_array().into_iter().flatten() {
            match given {
                Some(g) if n(d, "index")? == band_index => {
                    let e = home_entry(ftx1_from_ft3185(g, rp, &mut notes)?, d, h)?;
                    v.push(e);
                }
                _ => v.push(home_default(rp, h, d)?),
            }
        }
        out.insert("home".into(), Value::Array(v));
    }
    // note_always: every conversion to the FTX-1 gives the HOME-defaults note
    notes.add(s(h, "note_defaults")?);
    document_notes(rp, doc, &mut notes)?;
    Ok(Conversion {
        fragment: Value::Object(out),
        notes: notes.render(),
    })
}

fn to_ft3185(doc: &Value) -> Result<Conversion> {
    let rp = rule("cross_ftx1_to_ft3185")?;
    let slots = rule("cross_slot_map")?;
    let home_rule = rule("cross_home")?;
    let nf = rule("cross_name_filter")?;
    let slot_notes = p(slots, "notes")?;
    let mut notes = Notes::default();
    let mut out = Map::new();
    if let Some(src_list) = list(doc, "channels")? {
        let c = p(slots, "channels")?;
        let mut v = Vec::new();
        for src in src_list {
            let nn = slot_of(src, "channels")? - n(c, "ftx1_first_slot")?;
            if nn >= n(c, "ft3185_count")? {
                notes.add(s(slot_notes, "slot")?);
                continue;
            }
            if let Some(d) = drop_reason(src, rp)? {
                notes.add(d);
                continue;
            }
            let slot = nn + n(c, "ft3185_first_slot")?;
            let head = obj(&serde_json::json!({
                "slot": slot,
                "number": s(c, "ft3185_number")?.replace("{slot}", &slot.to_string()),
            }));
            v.push(merge(head, ft3185_from_ftx1(src, rp, nf, &mut notes)?));
        }
        out.insert("channels".into(), Value::Array(v));
    }
    if let Some(src_list) = list(doc, "pms")? {
        let c = p(slots, "pms")?;
        let first = n(c, "ftx1_first_slot")?;
        let mut v = Vec::new();
        for src in src_list {
            let slot = slot_of(src, "pms")?;
            let i = slot - first;
            if i < 0 {
                return Err(Error::Document(format!(
                    "pms slot {slot} is below the first PMS slot {first}"
                )));
            }
            if i >= n(c, "ft3185_count")? {
                notes.add(s(slot_notes, "pms_index")?);
                continue;
            }
            if let Some(d) = drop_reason(src, rp)? {
                notes.add(d);
                continue;
            }
            let head = obj(&serde_json::json!({
                "slot": n(c, "ft3185_first_slot")? + i,
                "number": pms_label(slots, i, "ft3185")?,
            }));
            v.push(merge(head, ft3185_from_ftx1(src, rp, nf, &mut notes)?));
        }
        out.insert("pms".into(), Value::Array(v));
    }
    // cross_home: only the 144 MHz HOME, only when it passes the channel filter
    let h = p(home_rule, "ftx1_to_ft3185")?;
    let band = s(h, "uses_band")?;
    let mut usable: Option<&Value> = None;
    for e in doc
        .get("home")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if e.get("band").and_then(Value::as_str) != Some(band) {
            continue;
        }
        match drop_reason(e, rp)? {
            Some(d) => notes.add(d),
            None => {
                usable.get_or_insert(e);
            }
        }
    }
    match usable {
        Some(e) => {
            let entry = ft3185_from_ftx1(e, rp, nf, &mut notes)?;
            out.insert(
                "home".into(),
                Value::Array(vec![merge(obj(p(h, "output")?), entry)]),
            );
        }
        None => notes.add(s(h, "note_missing")?),
    }
    document_notes(rp, doc, &mut notes)?;
    Ok(Conversion {
        fragment: Value::Object(out),
        notes: notes.render(),
    })
}

/// Apply the `channel_convert` rule `rule_key` (`cross_ft3185_to_ftx1` or `cross_ftx1_to_ft3185`) to a document or
/// fragment. `has_template` says whether the caller has the template rule `cross_template` demands for the direction;
/// without one the conversion is refused with the rule's text, before anything is converted.
pub fn convert_fragment(rule_key: &str, doc: &Value, has_template: bool) -> Result<Conversion> {
    let rule_def = spec()?
        .normalisation_rule(rule_key)
        .ok_or_else(|| Error::Spec(format!("normalisation.json: no rule {rule_key}")))?;
    if rule_def["rule"] != "channel_convert" {
        return Err(Error::Spec(format!(
            "{rule_key} is not a channel_convert rule"
        )));
    }
    let rp = &rule_def["params"];
    let tp = rule("cross_template")?;
    let direction = format!("{}_to_{}", s(rp, "from")?, s(rp, "to")?);
    if tp["requires_template"] == true && s(tp, "direction")? == direction && !has_template {
        return Err(Error::TemplateRequired(s(tp, "refusal")?.to_owned()));
    }
    if s(rp, "from")? == "ft3185" {
        from_ft3185(doc)
    } else {
        to_ft3185(doc)
    }
}

/// Convert a radio document (its `radio` key names the source) to radio `to_radio` ("FTX-1" or "FT-3185").
///
/// To the FT-3185 a template (an FT-3185 radio document) is optional: with one the result is the template with its
/// `channels` and `pms` replaced by the converted ones (template slots the conversion does not list are dropped) and
/// its `home` replaced when the conversion has one; everything else (settings, PMG, VFO, weather names, `unknown_hex`)
/// stays the template's. Without one, and to the FTX-1, the result is the converted fragment with `radio` set; the
/// builder of the target file supplies the rest (rule `template_free`).
pub fn convert(doc: &Value, to_radio: &str, template: Option<&Value>) -> Result<Conversion> {
    let from = doc
        .get("radio")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Document("the document has no `radio` key".into()))?;
    let rule_key =
        rule_for_source(from).ok_or_else(|| Error::Document(format!("unknown radio `{from}`")))?;
    let target = if from == "FTX-1" { "FT-3185" } else { "FTX-1" };
    if to_radio != target {
        return Err(Error::Document(format!(
            "a {from} document converts to {target}, not to {to_radio}"
        )));
    }
    let mut c = convert_fragment(rule_key, doc, template.is_some())?;
    let mut frag = obj(&c.fragment);
    if let Some(t) = template {
        if t.get("radio").and_then(Value::as_str) != Some("FT-3185") {
            return Err(Error::Document(
                "the template is not an FT-3185 radio document".into(),
            ));
        }
        let mut merged = obj(t);
        for key in ["channels", "pms", "home"] {
            if let Some(v) = frag.remove(key) {
                merged.insert(key.to_owned(), v);
            }
        }
        c.fragment = Value::Object(merged);
    } else {
        let mut with_radio = Map::new();
        with_radio.insert("radio".into(), Value::String(target.to_owned()));
        c.fragment = merge(with_radio, frag);
    }
    Ok(c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn notes_are_counted_and_sorted() {
        let mut n = Notes::default();
        n.add("b");
        n.add("a");
        n.add("a");
        assert_eq!(n.render(), vec!["a (2 entries)", "b"]);
    }

    #[test]
    fn neither_direction_needs_a_template_any_more() {
        // rule cross_template: requires_template is false since the template-free builds
        let c = convert_fragment("cross_ftx1_to_ft3185", &json!({}), false).unwrap();
        assert!(c.notes.iter().any(|t| t.starts_with("no 2 m HOME")));
        assert!(convert_fragment("cross_ft3185_to_ftx1", &json!({}), false).is_ok());
        assert!(convert_fragment("cross_template", &json!({}), true).is_err());
        assert!(convert_fragment("nope", &json!({}), true).is_err());
    }

    #[test]
    fn name_filter_uppercases_filters_and_cuts() {
        let doc = json!({"channels": [{"slot": 0, "freq_hz": 145500000, "mode": "FM", "name": "abc[x]defgh"}]});
        let c = convert_fragment("cross_ftx1_to_ft3185", &doc, true).unwrap();
        assert_eq!(c.fragment["channels"][0]["name"], "ABCXDE");
        assert_eq!(c.fragment["channels"][0]["show_name"], true);
        assert!(c.notes.iter().any(|t| t.starts_with("names upper-cased")));
    }

    #[test]
    fn range_mode_and_slot_filters_drop_entries() {
        let doc = json!({"channels": [
            {"slot": 0, "freq_hz": 14250000, "mode": "FM"},
            {"slot": 1, "freq_hz": 145500000, "mode": "USB"},
            {"slot": 1, "freq_hz": 145500000, "mode": 5},
            {"slot": 200, "freq_hz": 145500000, "mode": "FM"}]});
        let c = convert_fragment("cross_ftx1_to_ft3185", &doc, true).unwrap();
        assert_eq!(c.fragment["channels"], json!([]));
        assert!(c
            .notes
            .contains(&"channel outside 136-174 MHz dropped".to_owned()));
        assert!(c.notes.iter().any(|t| t.contains("mode USB dropped")));
        assert!(c.notes.iter().any(|t| t.contains("mode 5 dropped")));
        assert!(c.notes.iter().any(|t| t.starts_with("channel in slot 200")));
    }

    #[test]
    fn bad_documents_are_errors() {
        let doc = json!({"pms": [{"slot": 3, "freq_hz": 145500000, "mode": "FM"}]});
        assert!(matches!(
            convert_fragment("cross_ftx1_to_ft3185", &doc, true),
            Err(Error::Document(_))
        ));
        let no_slot = json!({"channels": [{"freq_hz": 1}]});
        assert!(convert_fragment("cross_ftx1_to_ft3185", &no_slot, true).is_err());
        let not_list = json!({"channels": 3});
        assert!(convert_fragment("cross_ftx1_to_ft3185", &not_list, true).is_err());
    }

    #[test]
    fn the_home_defaults_are_the_five_bands_of_rule_cross_home() {
        let home = ftx1_home_defaults().unwrap();
        assert_eq!(home.len(), 5);
        assert_eq!(home[0]["band"], "HF");
        assert_eq!(home[3]["band"], "144MHz");
        assert_eq!(home[3]["freq_hz"], 145_500_000);
        assert_eq!(home[4]["mode"], "FM");
        assert!(home.iter().all(|h| h["name"] == ""));
    }

    #[test]
    fn convert_checks_radio_and_template() {
        let ft = json!({"radio": "FT-3185", "channels": [], "home": [], "settings": {"x": 1}});
        let x = convert(&ft, "FTX-1", None).unwrap();
        assert_eq!(x.fragment["radio"], "FTX-1");
        assert_eq!(x.fragment["home"].as_array().unwrap().len(), 5);
        assert!(convert(&ft, "FT-3185", None).is_err());
        assert!(convert(&json!({}), "FTX-1", None).is_err());
        assert!(convert(&json!({"radio": "X"}), "FTX-1", None).is_err());

        let f1 = json!({"radio": "FTX-1", "channels": [
            {"slot": 0, "freq_hz": 145500000, "mode": "FM", "name": "A"}]});
        let bare = convert(&f1, "FT-3185", None).unwrap();
        assert_eq!(bare.fragment["radio"], "FT-3185");
        assert_eq!(bare.fragment["channels"].as_array().unwrap().len(), 1);
        assert!(bare.fragment.get("settings").is_none());
        assert!(bare.notes.iter().any(|t| t.starts_with("no 2 m HOME")));
        assert!(convert(&f1, "FT-3185", Some(&json!({"radio": "FTX-1"}))).is_err());
        let tpl = json!({"radio": "FT-3185", "settings": {"x": 1},
            "channels": [{"slot": 5}], "home": [{"index": 0, "freq_hz": 146000000}]});
        let m = convert(&f1, "FT-3185", Some(&tpl)).unwrap();
        assert_eq!(m.fragment["settings"], json!({"x": 1}));
        assert_eq!(m.fragment["channels"].as_array().unwrap().len(), 1);
        assert_eq!(m.fragment["home"], tpl["home"]);
        assert!(m.notes.iter().any(|t| t.starts_with("no 2 m HOME")));
    }

    #[test]
    fn new_channel_entries_come_from_the_slot_map_and_the_entry_defaults() {
        let a = new_channel_entry("FTX-1", 7).unwrap();
        assert_eq!(a["slot"], 7);
        assert_eq!(a["number"], "8");
        assert_eq!(a["used"], true);
        assert_eq!(a["freq_hz"], 0);
        assert!(a["modes"]["SSB"].is_object());
        let b = new_channel_entry("FT-3185", 15).unwrap();
        assert_eq!(b["number"], "15");
        assert_eq!(b["tx_power"], "HIGH");
        assert!(new_channel_entry("FT-3185", 200).is_err());
        assert!(new_channel_entry("FT-3185", -1).is_err());
        assert!(new_channel_entry("FTX-1", -1).is_err());
        assert!(new_channel_entry("X", 0).is_err());
    }
}
