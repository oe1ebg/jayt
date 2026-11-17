//! Document-level edits (SPEC R12 `channels_*`, `settings_*`): read and change the memory channels and the settings of a
//! radio document without touching bytes. Sans-IO: a document in, a document out; the caller builds the file with
//! [`crate::import`] (using the original file as the template) and checks it (R10).
//!
//! Nothing here carries a field table or a list of lists. The lists that hold addressable entries are the properties of
//! the radio document schema (`spec/schema/radio.schema.json`) that carry the annotation `x-entry-address` (see
//! [`lists`]); the keys a channel may have are the keys of the entry itself (or, for a new entry, of the entry defaults of
//! the conversion rules, see [`crate::convert::new_channel_entry`]); the settings that exist are the settings the
//! document holds. A key or path that is not there is refused with the list of what is there, and a value must be of the
//! same JSON kind as the one it replaces. Whether the value is legal for the radio (enum members, ranges) is decided by
//! the builder and the check, which the caller runs on the result.

use serde_json::{Map, Value};

use crate::convert::new_channel_entry;
use crate::error::{Error, Result};
use crate::spec::radio_schema;

/// How the entries of a list are addressed (the value of `x-entry-address` in the schema).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Address {
    /// By the entry's `slot` (a memory slot of the radio, which may be empty: entries can be removed).
    Slot,
    /// By the entry's `index` (a fixed position of the radio's structure, such as a HOME band or a band stack level).
    Index,
    /// By the position of the entry in the list (entries that carry no address of their own).
    Position,
}

impl Address {
    /// The word the schema and the API use.
    pub fn name(self) -> &'static str {
        match self {
            Address::Slot => "slot",
            Address::Index => "index",
            Address::Position => "position",
        }
    }
}

/// One list of a radio document whose entries can be read and edited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListInfo {
    /// The path in the document: `channels`, `special.wx`, `band_stack.vfo_a`, `pmg.channels`, ...
    pub name: String,
    pub address: Address,
    /// The list has exactly this many entries (`minItems` = `maxItems` in the schema).
    pub fixed_size: Option<usize>,
    /// A slot without an entry can get one (`channels` only: the entry defaults of the conversion rules need the slot map).
    pub create: bool,
    /// Entries can be removed: the list is addressed by `slot` and has no fixed size (the slot becomes empty on import).
    pub delete: bool,
}

fn request(m: impl Into<String>) -> Error {
    Error::Request(m.into())
}

fn schema_props<'a>(schema: &'a Value, radio: &str) -> Result<&'a Value> {
    let key = format!("{}_document", radio.to_lowercase().replace('-', ""));
    schema
        .pointer(&format!("/$defs/{key}/properties"))
        .ok_or_else(|| request(format!("unknown radio {radio:?}")))
}

fn list_info(name: String, prop: &Value) -> Option<ListInfo> {
    let address = match prop.get("x-entry-address")?.as_str()? {
        "slot" => Address::Slot,
        "index" => Address::Index,
        "position" => Address::Position,
        _ => return None,
    };
    let bound = |k: &str| prop.get(k).and_then(Value::as_u64);
    let fixed_size = match (bound("minItems"), bound("maxItems")) {
        (Some(a), Some(b)) if a == b => usize::try_from(a).ok(),
        _ => None,
    };
    Some(ListInfo {
        create: name == "channels",
        delete: address == Address::Slot && fixed_size.is_none(),
        name,
        address,
        fixed_size,
    })
}

/// The editable lists of a radio's document, sorted by name, derived from the schema: every array property
/// (at the top of the document or one object below it) annotated with `x-entry-address`. `radio` is the `radio` of the
/// document (`FTX-1`, `FT-3185`).
pub fn lists(radio: &str) -> Result<Vec<ListInfo>> {
    let props = schema_props(radio_schema()?, radio)?
        .as_object()
        .ok_or_else(|| Error::Spec("the document schema has no properties".into()))?;
    let mut out = Vec::new();
    for (key, prop) in props {
        if let Some(l) = list_info(key.clone(), prop) {
            out.push(l);
        } else if let Some(inner) = prop.get("properties").and_then(Value::as_object) {
            out.extend(
                inner
                    .iter()
                    .filter_map(|(k, p)| list_info(format!("{key}.{k}"), p)),
            );
        }
    }
    Ok(out)
}

fn radio_of(doc: &Value) -> Result<&str> {
    doc.get("radio")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::Document("the document has no `radio`".into()))
}

fn list_of(doc: &Value, list: &str) -> Result<ListInfo> {
    let radio = radio_of(doc)?;
    let all = lists(radio)?;
    all.iter().find(|l| l.name == list).cloned().ok_or_else(|| {
        let names: Vec<&str> = all.iter().map(|l| l.name.as_str()).collect();
        request(format!(
            "unknown list {list:?}; the lists of the {radio} are {}",
            names.join(", ")
        ))
    })
}

fn at_path<'a>(doc: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(doc, |v, seg| v.get(seg))
}

fn at_path_mut<'a>(doc: &'a mut Value, path: &str) -> Option<&'a mut Value> {
    path.split('.').try_fold(doc, |v, seg| v.get_mut(seg))
}

fn list_ref<'a>(doc: &'a Value, info: &ListInfo) -> Result<&'a Vec<Value>> {
    match at_path(doc, &info.name) {
        Some(Value::Array(a)) => Ok(a),
        // a document without the list (a settings-only file) has no entries of it
        None => Err(request(format!("the document has no `{}` list", info.name))),
        Some(_) => Err(Error::Document(format!("`{}` is not a list", info.name))),
    }
}

fn list_mut<'a>(doc: &'a mut Value, info: &ListInfo) -> Result<&'a mut Vec<Value>> {
    list_ref(doc, info)?;
    match at_path_mut(doc, &info.name) {
        Some(Value::Array(a)) => Ok(a),
        _ => Err(request(format!("the document has no `{}` list", info.name))),
    }
}

/// The address of the entry at `position` of a list.
fn address_of(info: &ListInfo, position: usize, entry: &Value) -> Option<i64> {
    match info.address {
        Address::Slot => entry.get("slot").and_then(Value::as_i64),
        Address::Index => entry.get("index").and_then(Value::as_i64),
        Address::Position => i64::try_from(position).ok(),
    }
}

fn find(info: &ListInfo, entries: &[Value], slot: i64) -> Option<usize> {
    entries
        .iter()
        .enumerate()
        .position(|(i, e)| address_of(info, i, e) == Some(slot))
}

fn no_entry_text(info: &ListInfo, slot: i64) -> String {
    let place = match info.address {
        Address::Slot => format!("in slot {slot}"),
        a => format!("with {} {slot}", a.name()),
    };
    format!("`{}` has no entry {place}", info.name)
}

fn no_entry(info: &ListInfo, slot: i64) -> Error {
    request(no_entry_text(info, slot))
}

/// The entries of `list` (a name of [`lists`]) with the given addresses, or all of them. An address that has no entry is
/// refused (the radio's empty slots are not in the document).
pub fn channels_get(doc: &Value, list: &str, slots: Option<&[i64]>) -> Result<Vec<Value>> {
    let info = list_of(doc, list)?;
    let entries = list_ref(doc, &info)?;
    match slots {
        None => Ok(entries.clone()),
        Some(slots) => slots
            .iter()
            .map(|s| {
                find(&info, entries, *s)
                    .map(|i| entries[i].clone())
                    .ok_or_else(|| no_entry(&info, *s))
            })
            .collect(),
    }
}

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "list",
        Value::Object(_) => "object",
    }
}

/// An object with only a `hex` key stands for text the radio holds that is not printable; plain text may replace it.
fn is_hex_text(v: &Value) -> bool {
    v.as_object()
        .is_some_and(|m| m.len() == 1 && m.contains_key("hex"))
}

/// Replace `old` by `new` when the kinds agree; returns the dotted paths changed.
fn replace_leaf(old: &mut Value, new: &Value, path: &str, changed: &mut Vec<String>) -> Result<()> {
    if old == new {
        return Ok(());
    }
    let ok = old.is_null()
        || kind(old) == kind(new)
        || (is_hex_text(old) && new.is_string())
        || (old.is_string() && is_hex_text(new));
    if !ok {
        return Err(request(format!(
            "{path}: the value must be a {} (it is a {})",
            kind(old),
            kind(new)
        )));
    }
    *old = new.clone();
    changed.push(path.to_owned());
    Ok(())
}

/// Merge `fields` into `entry` key by key (nested objects too). Only keys the entry has may be set.
fn merge_fields(
    entry: &mut Map<String, Value>,
    fields: &Map<String, Value>,
    prefix: &str,
    changed: &mut Vec<String>,
) -> Result<()> {
    for (key, new) in fields {
        let path = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        let Some(old) = entry.get_mut(key) else {
            let keys: Vec<&str> = entry.keys().map(String::as_str).collect();
            return Err(request(format!(
                "{path}: no such field; the fields here are {}",
                keys.join(", ")
            )));
        };
        let nested = old.is_object() && !is_hex_text(old);
        match (nested, old.as_object_mut(), new.as_object()) {
            (true, Some(o), Some(n)) => merge_fields(o, n, &path, changed)?,
            _ => replace_leaf(old, new, &path, changed)?,
        }
    }
    Ok(())
}

/// The parts of a document the derivation of `tx_hz` reads, without the lists (which `channels_set` borrows mutably).
fn derivation_context(doc: &Value) -> Value {
    let mut shell = serde_json::Map::new();
    if let Some(r) = doc.get("radio") {
        shell.insert("radio".into(), r.clone());
    }
    if let Some(f) = doc.pointer("/source/format") {
        shell.insert("source".into(), serde_json::json!({ "format": f }));
    }
    if let Some(c) = doc.pointer("/vendor/rtsystems/conversion") {
        shell.insert(
            "vendor".into(),
            serde_json::json!({"rtsystems": {"conversion": c}}),
        );
    }
    Value::Object(shell)
}

/// What [`channels_set`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetOutcome {
    /// The slot had no entry and a new one was made (from the entry defaults of the spec).
    pub created: bool,
    /// The dotted paths whose value changed.
    pub changed: Vec<String>,
}

/// Set fields of the entry at address `slot` of `list` (a name of [`lists`]; the address is the `slot`, the `index` or the
/// position, see [`ListInfo::address`]). An existing entry is changed field by field; for `channels` a slot without an
/// entry gets a new one made of the entry defaults (see [`new_channel_entry`]) and `fields`; in every other list only
/// existing entries are changed. The keys `slot`, `number` and `index` cannot be set. The entries stay sorted by slot.
pub fn channels_set(
    doc: &mut Value,
    list: &str,
    slot: i64,
    fields: &Map<String, Value>,
) -> Result<SetOutcome> {
    for reserved in ["slot", "number", "index"] {
        if fields.contains_key(reserved) {
            return Err(request(format!(
                "{reserved} cannot be set; it is the address of the entry"
            )));
        }
    }
    let info = list_of(doc, list)?;
    let radio = radio_of(doc)?.to_owned();
    // the derived keys of an entry follow its edit (rule `tx_derivation`, `after_edit`); they need the whole document
    let shell = derivation_context(doc);
    let entries = list_mut(doc, &info)?;
    let mut changed = Vec::new();
    if let Some(at) = find(&info, entries, slot) {
        // all or nothing: the fields go into a copy that replaces the entry when every one was accepted
        let mut copy = entries[at].clone();
        match &mut copy {
            Value::Object(map) => {
                merge_fields(map, fields, "", &mut changed)?;
                crate::normalise::refresh_derived(&shell, &info.name, map)?;
            }
            _ => {
                return Err(Error::Document(format!(
                    "an entry of `{list}` is not an object"
                )))
            }
        }
        entries[at] = copy;
        return Ok(SetOutcome {
            created: false,
            changed,
        });
    }
    if !info.create {
        return Err(request(format!(
            "{}, and only `channels` entries are created",
            no_entry_text(&info, slot)
        )));
    }
    let mut fresh = new_channel_entry(&radio, slot)?;
    let Some(map) = fresh.as_object_mut() else {
        return Err(Error::Spec("the entry defaults are not an object".into()));
    };
    merge_fields(map, fields, "", &mut changed)?;
    crate::normalise::refresh_derived(&shell, &info.name, map)?;
    let at = entries
        .iter()
        .position(|e| {
            e.get("slot")
                .and_then(Value::as_i64)
                .is_some_and(|s| s > slot)
        })
        .unwrap_or(entries.len());
    entries.insert(at, fresh);
    Ok(SetOutcome {
        created: true,
        changed,
    })
}

/// Remove the entries in `slots` from `list`; every address must have an entry (nothing is removed otherwise). Returns
/// the removed entries. On import the slot becomes empty. Only lists with [`ListInfo::delete`] allow it: the lists of
/// fixed structure (HOME, VFO, PMG, QMB, band stack, the weather names) always have all their entries.
pub fn channels_delete(doc: &mut Value, list: &str, slots: &[i64]) -> Result<Vec<Value>> {
    let info = list_of(doc, list)?;
    if !info.delete {
        return Err(request(format!(
            "entries of `{list}` cannot be removed: its entries are {}{} (use channels_set to change them)",
            match info.address {
                Address::Slot => "slots that are always there".to_owned(),
                _ => format!("fixed positions of the radio, addressed by {}", info.address.name()),
            },
            info.fixed_size
                .map_or_else(String::new, |n| format!(", {n} in all"))
        )));
    }
    let entries = list_mut(doc, &info)?;
    for s in slots {
        if find(&info, entries, *s).is_none() {
            return Err(no_entry(&info, *s));
        }
    }
    let mut removed = Vec::new();
    entries.retain(|e| {
        if e.get("slot")
            .and_then(Value::as_i64)
            .is_some_and(|s| slots.contains(&s))
        {
            removed.push(e.clone());
            false
        } else {
            true
        }
    });
    Ok(removed)
}

fn settings_ref(doc: &Value) -> Result<&Value> {
    doc.get("settings")
        .filter(|s| s.is_object())
        .ok_or_else(|| {
            request("the document has no settings (a memory-channel image or file has none)")
        })
}

fn step<'a>(v: &'a Value, seg: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => m.get(seg),
        Value::Array(a) => seg.parse::<usize>().ok().and_then(|i| a.get(i)),
        _ => None,
    }
}

fn step_mut<'a>(v: &'a mut Value, seg: &str) -> Option<&'a mut Value> {
    match v {
        Value::Object(m) => m.get_mut(seg),
        Value::Array(a) => seg.parse::<usize>().ok().and_then(|i| a.get_mut(i)),
        _ => None,
    }
}

fn children(v: &Value) -> String {
    match v {
        Value::Object(m) => m.keys().cloned().collect::<Vec<_>>().join(", "),
        Value::Array(a) => format!("0 to {}", a.len().saturating_sub(1)),
        _ => String::new(),
    }
}

/// The settings of the document, or the part at the dotted `path` below `settings` (for example `apo` on an FT-3185,
/// `radio_setting.mode_ssb.lcut_freq` on an FTX-1; a number indexes a list). An unknown path names what is there.
pub fn settings_get(doc: &Value, path: Option<&str>) -> Result<Value> {
    let root = settings_ref(doc)?;
    let Some(path) = path.filter(|p| !p.is_empty()) else {
        return Ok(root.clone());
    };
    let mut at = root;
    let mut walked = String::from("settings");
    for seg in path.split('.') {
        at = step(at, seg).ok_or_else(|| {
            request(format!(
                "no setting at {walked}.{seg}; below {walked} there is: {}",
                children(at)
            ))
        })?;
        walked = format!("{walked}.{seg}");
    }
    Ok(at.clone())
}

/// The `value` description of the menu item behind the settings `path` of a document of `radio`, when the item is an
/// enum (read from the menu dictionary through [`crate::menu`]).
fn enum_item(radio: &str, path: &str) -> Option<&'static Value> {
    let key = format!("settings.{path}");
    let item = match radio {
        "FTX-1" => crate::menu::ftx1_item(&key)?,
        "FT-3185" => crate::menu::ft3185_items()
            .ok()?
            .iter()
            .find(|i| i.doc_key == key)?,
        _ => return None,
    };
    (item.value["type"] == "enum").then_some(item.value)
}

/// The canonical name of the enum entry `new` stands for: the name itself, or a number that is one of the codes.
fn canonical_name(spec: &Value, new: &Value) -> Option<Value> {
    let list = spec["values"].as_array()?;
    let code = new.as_i64().or_else(|| {
        new.as_f64()
            .filter(|f| f.fract() == 0.0)
            .map(|f| f as i64)
    });
    list.iter()
        .find(|e| &e["value"] == new)
        .or_else(|| code.and_then(|n| list.iter().find(|e| e["code"].as_i64() == Some(n))))
        .map(|e| e["value"].clone())
}

/// Set the setting at `path` (see [`settings_get`]) to `value`; returns the old value. The path must lead to a single
/// value (not a group) and the new value must be of the same kind. One exception: for an enum item of the menu (the
/// FT-3185 settings the radio holds as a code, which the document keeps as a number when the menu has no name for it) a
/// name of the item replaces a number, and a number that is a code of the item is stored as the canonical name.
pub fn settings_set(doc: &mut Value, path: &str, value: &Value) -> Result<Value> {
    settings_ref(doc)?;
    if path.is_empty() {
        return Err(request("a setting path is needed"));
    }
    let radio = radio_of(doc)?.to_owned();
    let mut at = doc
        .get_mut("settings")
        .ok_or_else(|| request("the document has no settings"))?;
    let mut walked = String::from("settings");
    for seg in path.split('.') {
        let names = children(at);
        at = step_mut(at, seg).ok_or_else(|| {
            request(format!(
                "no setting at {walked}.{seg}; below {walked} there is: {names}"
            ))
        })?;
        walked = format!("{walked}.{seg}");
    }
    if at.is_object() || at.is_array() {
        return Err(request(format!(
            "{walked} is a group, not a setting; below it there is: {}",
            children(at)
        )));
    }
    let old = at.clone();
    let spec = enum_item(&radio, path).filter(|_| old.is_number() || old.is_string());
    if spec.is_some() && value.as_f64().is_some_and(|f| f.fract() != 0.0) {
        return Err(request(format!(
            "{walked}: the value must be a whole number or a name of the item (it is {value})"
        )));
    }
    let canonical = spec.and_then(|s| canonical_name(s, value));
    let value = canonical.as_ref().unwrap_or(value);
    // a name over a number is only taken from the branch above: it is not a same-kind replacement
    if old.is_number() && value.is_string() && canonical.is_some() {
        *at = value.clone();
        return Ok(old);
    }
    let mut changed = Vec::new();
    replace_leaf(at, value, &walked, &mut changed)?;
    Ok(old)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ftx1() -> Value {
        json!({"radio": "FTX-1", "channels": [
            {"slot": 0, "number": "1", "name": "A", "freq_hz": 145500000, "narrow": {"ssb": false}, "mode": "FM"},
            {"slot": 9, "number": "10", "name": {"hex": "41ff"}, "freq_hz": 7100000, "narrow": {"ssb": true}, "mode": "LSB"}],
          "pms": [{"slot": 999, "number": "L1", "freq_hz": 144000000}],
          "settings": {"radio_setting": {"mode_ssb": {"lcut_freq": 1, "slope": "18 dB/oct"}}, "list": [1, 2]}})
    }

    fn fields(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn get_returns_the_entries_asked_for() {
        let d = ftx1();
        assert_eq!(channels_get(&d, "channels", None).unwrap().len(), 2);
        let one = channels_get(&d, "channels", Some(&[9])).unwrap();
        assert_eq!(one[0]["mode"], "LSB");
        assert_eq!(channels_get(&d, "pms", Some(&[999])).unwrap().len(), 1);
        assert!(channels_get(&d, "channels", Some(&[3]))
            .unwrap_err()
            .to_string()
            .contains("no entry in slot 3"));
        let e = channels_get(&d, "bogus", None).unwrap_err().to_string();
        assert!(
            e.contains("unknown list") && e.contains("band_stack.vfo_a"),
            "{e}"
        );
        assert!(channels_get(&json!({}), "channels", None)
            .unwrap_err()
            .to_string()
            .contains("no `radio`"));
        assert!(channels_get(&json!({"radio": "FTX-1"}), "channels", None)
            .unwrap_err()
            .to_string()
            .contains("no `channels` list"));
        assert!(channels_get(&json!({"radio": "X"}), "channels", None).is_err());
        assert!(channels_get(&json!({"radio": "FTX-1", "channels": 3}), "channels", None).is_err());
    }

    #[test]
    fn set_changes_fields_of_an_existing_entry() {
        let mut d = ftx1();
        let o = channels_set(
            &mut d,
            "channels",
            0,
            &fields(json!({"name": "B", "narrow": {"ssb": true}, "freq_hz": 145600000})),
        )
        .unwrap();
        assert!(!o.created);
        assert_eq!(o.changed, ["freq_hz", "name", "narrow.ssb"]);
        assert_eq!(d["channels"][0]["name"], "B");
        assert_eq!(d["channels"][0]["narrow"]["ssb"], true);
        // unchanged values are not reported
        let o = channels_set(&mut d, "channels", 0, &fields(json!({"name": "B"}))).unwrap();
        assert!(o.changed.is_empty());
        // unprintable text can be replaced by text, and back
        channels_set(&mut d, "channels", 9, &fields(json!({"name": "OK"}))).unwrap();
        assert_eq!(d["channels"][1]["name"], "OK");
        channels_set(
            &mut d,
            "channels",
            9,
            &fields(json!({"name": {"hex": "41"}})),
        )
        .unwrap();
        assert_eq!(d["channels"][1]["name"], json!({"hex": "41"}));
    }

    #[test]
    fn set_refuses_unknown_keys_wrong_kinds_and_the_address() {
        let mut d = ftx1();
        let e = channels_set(&mut d, "channels", 0, &fields(json!({"nme": "B"})))
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("nme: no such field") && e.contains("freq_hz"),
            "{e}"
        );
        let e = channels_set(&mut d, "channels", 0, &fields(json!({"narrow": {"x": 1}})))
            .unwrap_err()
            .to_string();
        assert!(e.contains("narrow.x"), "{e}");
        let e = channels_set(&mut d, "channels", 0, &fields(json!({"freq_hz": "145"})))
            .unwrap_err()
            .to_string();
        assert!(e.contains("must be a number"), "{e}");
        assert!(channels_set(&mut d, "channels", 0, &fields(json!({"slot": 1}))).is_err());
        assert!(channels_set(&mut d, "channels", 0, &fields(json!({"number": "2"}))).is_err());
        assert!(channels_set(&mut d, "pms", 998, &fields(json!({}))).is_err());
        assert!(channels_set(&mut d, "channels", 0, &fields(json!({"narrow": 1}))).is_err());
        let mut no_radio = json!({"channels": []});
        assert!(channels_set(&mut no_radio, "channels", 0, &fields(json!({}))).is_err());
        let mut none = json!({"radio": "FTX-1"});
        assert!(channels_set(&mut none, "channels", 0, &fields(json!({}))).is_err());
        // a failed set leaves the document as it was
        assert_eq!(d, ftx1());
    }

    fn ft3185(source: &str) -> Value {
        json!({"radio": "FT-3185", "source": {"format": source},
          "channels": [{"slot": 0, "number": "0", "name": "A", "freq_hz": 145500000, "offset_hz": 600000,
            "tx_hz": 145500000, "tx_derived_by": "simplex", "rpt": "SIMP", "split": false,
            "step": "12.5k", "step_change": false}],
          "vfo": [{"index": 0, "freq_hz": 0, "offset_hz": 0, "tx_hz": 0, "tx_derived_by": "simplex",
            "rpt": "SIMP", "split": false, "step": "5k", "step_change": false}]})
    }

    #[test]
    fn set_brings_the_ft3185_derived_values_in_step() {
        let mut d = ft3185("ft3185_image");
        channels_set(&mut d, "channels", 0, &fields(json!({"rpt": "+"}))).unwrap();
        assert_eq!(d["channels"][0]["tx_hz"], 146100000);
        assert_eq!(d["channels"][0]["tx_derived_by"], "offset");
        channels_set(
            &mut d,
            "channels",
            0,
            &fields(json!({"rpt": "-", "freq_hz": 145000000})),
        )
        .unwrap();
        assert_eq!(d["channels"][0]["tx_hz"], 144400000);
        channels_set(&mut d, "channels", 0, &fields(json!({"split": true}))).unwrap();
        assert_eq!(d["channels"][0]["tx_derived_by"], "split");
        // a VFO of a new file has frequency 0; tuning it makes tx follow (simplex)
        channels_set(&mut d, "vfo", 0, &fields(json!({"freq_hz": 433500000}))).unwrap();
        assert_eq!(d["vfo"][0]["tx_hz"], 433500000);
        // the image formats store step_change as it is
        assert_eq!(d["vfo"][0]["step_change"], false);
    }

    #[test]
    fn set_recomputes_step_change_of_an_rt_ft3185_document() {
        let mut d = ft3185("ft3185_rt");
        channels_set(
            &mut d,
            "channels",
            0,
            &fields(json!({"freq_hz": 145031250})),
        )
        .unwrap();
        assert_eq!(d["channels"][0]["step_change"], true);
        channels_set(
            &mut d,
            "channels",
            0,
            &fields(json!({"step": "6.25k", "freq_hz": 145025000})),
        )
        .unwrap();
        assert_eq!(d["channels"][0]["step_change"], false);
        channels_set(
            &mut d,
            "channels",
            0,
            &fields(json!({"step": "25k", "freq_hz": 145012500})),
        )
        .unwrap();
        assert_eq!(d["channels"][0]["step_change"], true);
    }

    #[test]
    fn set_drops_or_recomputes_the_ftx1_derived_values() {
        let mut d = ftx1();
        d["channels"][0]["rpt"] = json!("SIMP");
        d["channels"][0]["tx_hz"] = json!(145500000);
        d["channels"][0]["tx_derived_by"] = json!("simplex");
        // the document records neither shifts nor country: the stale keys are removed
        channels_set(
            &mut d,
            "channels",
            0,
            &fields(json!({"freq_hz": 145600000})),
        )
        .unwrap();
        assert!(d["channels"][0].get("tx_hz").is_none());
        assert!(d["channels"][0].get("tx_derived_by").is_none());
        // an RT document records them: recomputed (band shift 600 kHz on 2 m, tag band-shift)
        let mut rt = ftx1();
        rt["channels"][0]["rpt"] = json!("SIMP");
        rt["pms"][0]["freq_hz"] = json!(144000000);
        rt["vendor"] = json!({"rtsystems": {"conversion": {"radio_country": 4,
            "rpt_shifts_hz": [29000000, 600000, 600000, 5000000]}}});
        channels_set(
            &mut rt,
            "channels",
            0,
            &fields(json!({"rpt": "SIMP", "freq_hz": 145600000})),
        )
        .unwrap();
        assert_eq!(rt["channels"][0]["tx_hz"], 145600000);
        assert_eq!(rt["channels"][0]["tx_derived_by"], "simplex");
        channels_set(&mut rt, "channels", 0, &fields(json!({"rpt": "-"}))).unwrap();
        assert_eq!(rt["channels"][0]["tx_hz"], 145000000);
        assert_eq!(rt["channels"][0]["tx_derived_by"], "band-shift");
        // frequency 0: neither key
        channels_set(&mut rt, "channels", 0, &fields(json!({"freq_hz": 0}))).unwrap();
        assert!(rt["channels"][0].get("tx_hz").is_none());
        // a created entry gets them too
        let o = channels_set(
            &mut rt,
            "channels",
            5,
            &fields(json!({"freq_hz": 433500000, "rpt": "SIMP"})),
        )
        .unwrap();
        assert!(o.created);
        assert_eq!(rt["channels"][1]["tx_hz"], 433500000);
        // an entry without rpt is treated as ARS by the rule (no range for 144.1 MHz in the EU table: ambiguous)
        channels_set(&mut rt, "pms", 999, &fields(json!({"freq_hz": 144100000}))).unwrap();
        assert_eq!(rt["pms"][0]["tx_hz"], 144100000);
        assert_eq!(rt["pms"][0]["tx_derived_by"], "ambiguous");
    }

    #[test]
    fn set_creates_a_new_channel_from_the_defaults_in_slot_order() {
        let mut d = ftx1();
        let o = channels_set(
            &mut d,
            "channels",
            5,
            &fields(json!({"name": "NEW", "freq_hz": 433500000})),
        )
        .unwrap();
        assert!(o.created);
        assert_eq!(o.changed, ["freq_hz", "name"]);
        let slots: Vec<i64> = d["channels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["slot"].as_i64().unwrap())
            .collect();
        assert_eq!(slots, [0, 5, 9]);
        assert_eq!(d["channels"][1]["number"], "6");
        assert_eq!(d["channels"][1]["used"], true);
        channels_set(&mut d, "channels", 20, &fields(json!({"name": "LAST"}))).unwrap();
        assert_eq!(d["channels"][3]["slot"], 20);
        // a field the defaults do not have is refused
        assert!(channels_set(&mut d, "channels", 6, &fields(json!({"bogus": 1}))).is_err());
        assert_eq!(d["channels"].as_array().unwrap().len(), 4);
        let mut ft = json!({"radio": "FT-3185", "channels": []});
        assert!(channels_set(&mut ft, "channels", 200, &fields(json!({}))).is_err());
        assert!(
            channels_set(&mut ft, "channels", 3, &fields(json!({"tx_power": "LOW1"})))
                .unwrap()
                .created
        );
    }

    #[test]
    fn delete_removes_entries_all_or_nothing() {
        let mut d = ftx1();
        assert!(channels_delete(&mut d, "channels", &[0, 4]).is_err());
        assert_eq!(d["channels"].as_array().unwrap().len(), 2);
        let gone = channels_delete(&mut d, "channels", &[0]).unwrap();
        assert_eq!(gone[0]["name"], "A");
        assert_eq!(d["channels"].as_array().unwrap().len(), 1);
        // the lists of fixed structure are never emptied
        d["home"] = json!([{"index": 0, "band": "HF"}]);
        let e = channels_delete(&mut d, "home", &[0])
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("cannot be removed") && e.contains("index"),
            "{e}"
        );
        let mut fixed =
            json!({"radio": "FT-3185", "special": {"wx": [{"number": "WX-1", "name": "A"}]}});
        let e = channels_delete(&mut fixed, "special.wx", &[0])
            .unwrap_err()
            .to_string();
        assert!(e.contains("10 in all"), "{e}");
        // the special slots are slots: they can be removed
        let mut sp = json!({"radio": "FTX-1", "special": {"emg": [{"slot": 1114, "name": "E"}]}});
        assert_eq!(
            channels_delete(&mut sp, "special.emg", &[1114])
                .unwrap()
                .len(),
            1
        );
        assert_eq!(sp["special"]["emg"], json!([]));
        // a second removal of the same slot finds nothing
        assert!(channels_delete(&mut sp, "special.emg", &[1114]).is_err());
    }

    #[test]
    fn the_lists_come_from_the_schema() {
        let f = lists("FTX-1").unwrap();
        let names: Vec<&str> = f.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "band_stack.vfo_a",
                "band_stack.vfo_b",
                "channels",
                "home",
                "pmg",
                "pms",
                "qmb",
                "special.emg",
                "special.five_mhz",
                "special.wx",
                "vfo"
            ]
        );
        let get = |n: &str| f.iter().find(|l| l.name == n).unwrap();
        assert_eq!(get("channels").address, Address::Slot);
        assert!(get("channels").create && get("channels").delete);
        assert!(!get("pms").create && get("pms").delete);
        assert_eq!(get("home").address, Address::Index);
        assert!(!get("home").delete && get("home").fixed_size.is_none());
        assert_eq!(get("band_stack.vfo_a").fixed_size, Some(45));
        assert_eq!(get("qmb").fixed_size, Some(10));
        let t = lists("FT-3185").unwrap();
        let names: Vec<&str> = t.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "channels",
                "home",
                "pmg.channels",
                "pms",
                "special.wx",
                "vfo"
            ]
        );
        let wx = t.iter().find(|l| l.name == "special.wx").unwrap();
        assert_eq!(
            (wx.address, wx.fixed_size, wx.delete),
            (Address::Position, Some(10), false)
        );
        assert_eq!(Address::Position.name(), "position");
        assert!(lists("FT-9").is_err());
    }

    #[test]
    fn index_and_position_lists_are_edited_in_place() {
        let mut d = json!({"radio": "FTX-1",
            "home": [{"index": 0, "band": "HF", "name": "H0", "freq_hz": 1}, {"index": 1, "band": "VHF", "name": "H1", "freq_hz": 2}],
            "band_stack": {"vfo_a": [{"index": 3, "level": 0, "name": "B3"}], "vfo_b": []},
            "vfo": [{"index": 0, "name": "V0"}, {"index": 1, "name": "V1"}]});
        let o = channels_set(
            &mut d,
            "home",
            1,
            &fields(json!({"name": "NEW", "freq_hz": 9})),
        )
        .unwrap();
        assert!(!o.created);
        assert_eq!(o.changed, ["freq_hz", "name"]);
        assert_eq!(d["home"][1]["name"], "NEW");
        channels_set(&mut d, "band_stack.vfo_a", 3, &fields(json!({"name": "X"}))).unwrap();
        assert_eq!(d["band_stack"]["vfo_a"][0]["name"], "X");
        assert_eq!(
            channels_get(&d, "vfo", Some(&[1])).unwrap()[0]["name"],
            "V1"
        );
        assert_eq!(channels_get(&d, "band_stack.vfo_a", None).unwrap().len(), 1);
        // the address cannot be changed, a missing index is not created, a failed set changes nothing
        assert!(channels_set(&mut d, "home", 1, &fields(json!({"index": 5}))).is_err());
        let before = d.clone();
        let e = channels_set(&mut d, "home", 7, &fields(json!({"name": "Z"})))
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("no entry with index 7") && e.contains("only `channels`"),
            "{e}"
        );
        assert!(channels_set(&mut d, "vfo", 0, &fields(json!({"nope": 1}))).is_err());
        assert_eq!(d, before);
        assert!(channels_get(&d, "vfo", Some(&[4])).is_err());
        // by position
        let mut t = json!({"radio": "FT-3185", "special": {"wx": [
            {"number": "WX-1", "name": "A"}, {"number": "WX-2", "name": {"hex": "41"}}]}});
        channels_set(&mut t, "special.wx", 1, &fields(json!({"name": "TWO"}))).unwrap();
        assert_eq!(t["special"]["wx"][1]["name"], "TWO");
        assert_eq!(
            channels_get(&t, "special.wx", Some(&[0])).unwrap()[0]["name"],
            "A"
        );
        assert!(channels_set(&mut t, "special.wx", 2, &fields(json!({"name": "X"}))).is_err());
        // a list below a missing parent, an entry that is not an object
        assert!(channels_get(&json!({"radio": "FTX-1"}), "special.wx", None).is_err());
        let mut odd = json!({"radio": "FTX-1", "vfo": [1, 2]});
        assert!(channels_set(&mut odd, "vfo", 0, &fields(json!({}))).is_err());
    }

    #[test]
    fn settings_are_read_and_set_by_dotted_path() {
        let mut d = ftx1();
        assert_eq!(settings_get(&d, None).unwrap()["list"], json!([1, 2]));
        assert_eq!(settings_get(&d, Some("")).unwrap()["list"], json!([1, 2]));
        assert_eq!(
            settings_get(&d, Some("radio_setting.mode_ssb.lcut_freq")).unwrap(),
            1
        );
        assert_eq!(settings_get(&d, Some("list.1")).unwrap(), 2);
        let e = settings_get(&d, Some("radio_setting.mode_x"))
            .unwrap_err()
            .to_string();
        assert!(e.contains("mode_ssb"), "{e}");
        assert!(settings_get(&d, Some("list.7"))
            .unwrap_err()
            .to_string()
            .contains("0 to 1"));
        let old = settings_set(&mut d, "radio_setting.mode_ssb.lcut_freq", &json!(5)).unwrap();
        assert_eq!(old, 1);
        assert_eq!(d["settings"]["radio_setting"]["mode_ssb"]["lcut_freq"], 5);
        settings_set(&mut d, "list.0", &json!(9)).unwrap();
        assert_eq!(d["settings"]["list"], json!([9, 2]));
        assert!(settings_set(&mut d, "radio_setting", &json!(1))
            .unwrap_err()
            .to_string()
            .contains("is a group"));
        assert!(
            settings_set(&mut d, "radio_setting.mode_ssb.slope", &json!(3))
                .unwrap_err()
                .to_string()
                .contains("must be a string")
        );
        assert!(settings_set(&mut d, "nope", &json!(3)).is_err());
        assert!(settings_set(&mut d, "", &json!(3)).is_err());
        assert!(settings_set(&mut d, "list.0.x", &json!(3)).is_err());
        let mut none = json!({"radio": "FTX-1"});
        assert!(settings_get(&none, None).is_err());
        assert!(settings_set(&mut none, "a", &json!(1)).is_err());
    }

    fn ft3185_settings() -> Value {
        json!({"radio": "FT-3185", "settings": {
            "apo": 9, "beep": 1, "tot": "OFF", "other": {"dtmf_selection": 4}}})
    }

    #[test]
    fn a_name_of_the_item_replaces_a_raw_number() {
        let mut d = ft3185_settings();
        let old = settings_set(&mut d, "apo", &json!("3.0H")).unwrap();
        assert_eq!(old, 9);
        assert_eq!(d["settings"]["apo"], "3.0H");
        // a name over a name is the same-kind replacement it always was
        settings_set(&mut d, "tot", &json!("2MIN")).unwrap();
        assert_eq!(d["settings"]["tot"], "2MIN");
    }

    #[test]
    fn a_number_that_names_a_code_is_stored_as_the_canonical_name() {
        let mut d = ft3185_settings();
        // `beep` has `other_values: raw`; code 2 is HIGH
        settings_set(&mut d, "beep", &json!(2)).unwrap();
        assert_eq!(d["settings"]["beep"], "HIGH");
        // a number that names no code stays a number
        settings_set(&mut d, "apo", &json!(12)).unwrap();
        assert_eq!(d["settings"]["apo"], 12);
        settings_set(&mut d, "apo", &json!(3)).unwrap();
        assert_eq!(d["settings"]["apo"], "3.0H");
    }

    #[test]
    fn settings_set_refuses_what_is_no_name_or_code_of_the_item() {
        let mut d = ft3185_settings();
        let before = d.clone();
        let e = settings_set(&mut d, "apo", &json!("NOPE"))
            .unwrap_err()
            .to_string();
        assert!(e.contains("must be a number"), "{e}");
        for bad in [json!(true), json!({"a": 1}), json!([3]), json!(1.5)] {
            assert!(settings_set(&mut d, "apo", &bad).is_err(), "{bad}");
        }
        // a name for an item that is not an enum
        let e = settings_set(&mut d, "other.dtmf_selection", &json!("OFF"))
            .unwrap_err()
            .to_string();
        assert!(e.contains("must be a number"), "{e}");
        assert_eq!(d, before);
    }

    #[test]
    fn replace_leaf_keeps_the_same_kind_rule() {
        let mut changed = Vec::new();
        let mut old = json!(9);
        assert!(replace_leaf(&mut old, &json!("3.0H"), "apo", &mut changed).is_err());
        assert_eq!(old, 9);
        assert!(changed.is_empty());
        replace_leaf(&mut old, &json!(3), "apo", &mut changed).unwrap();
        assert_eq!((old, changed), (json!(3), vec!["apo".to_owned()]));
    }
}
