//! Document-level edits (SPEC R12 `channels_*`, `settings_*`): read and change the memory channels and the settings of a
//! radio document without touching bytes. Sans-IO: a document in, a document out; the caller builds the file with
//! [`crate::import`] (using the original file as the template) and checks it (R10).
//!
//! Nothing here carries a field table. The keys a channel may have are the keys of the entry itself (or, for a new
//! entry, of the entry defaults of the conversion rules, see [`crate::convert::new_channel_entry`]); the settings that
//! exist are the settings the document holds. A key or path that is not there is refused with the list of what is
//! there, and a value must be of the same JSON kind as the one it replaces. Whether the value is legal for the radio
//! (enum members, ranges) is decided by the builder and the check, which the caller runs on the result.

use serde_json::{Map, Value};

use crate::convert::new_channel_entry;
use crate::error::{Error, Result};

/// The lists of a document whose entries are addressed by `slot`.
const LISTS: [&str; 2] = ["channels", "pms"];

fn request(m: impl Into<String>) -> Error {
    Error::Request(m.into())
}

fn list_ref<'a>(doc: &'a Value, list: &str) -> Result<&'a Vec<Value>> {
    if !LISTS.contains(&list) {
        return Err(request(format!(
            "unknown list {list:?}; the lists are {}",
            LISTS.join(", ")
        )));
    }
    match doc.get(list) {
        Some(Value::Array(a)) => Ok(a),
        // a document without the list (a settings-only file) has no entries of it
        None => Err(request(format!("the document has no `{list}` list"))),
        Some(_) => Err(Error::Document(format!("`{list}` is not a list"))),
    }
}

fn list_mut<'a>(doc: &'a mut Value, list: &str) -> Result<&'a mut Vec<Value>> {
    list_ref(doc, list)?;
    match doc.get_mut(list) {
        Some(Value::Array(a)) => Ok(a),
        _ => Err(request(format!("the document has no `{list}` list"))),
    }
}

fn slot_of(entry: &Value) -> Option<i64> {
    entry.get("slot").and_then(Value::as_i64)
}

/// The entries of `list` (`channels` or `pms`) with the given slots, or all of them. A slot that has no entry is
/// refused (the radio's empty slots are not in the document).
pub fn channels_get(doc: &Value, list: &str, slots: Option<&[i64]>) -> Result<Vec<Value>> {
    let entries = list_ref(doc, list)?;
    match slots {
        None => Ok(entries.clone()),
        Some(slots) => slots
            .iter()
            .map(|s| {
                entries
                    .iter()
                    .find(|e| slot_of(e) == Some(*s))
                    .cloned()
                    .ok_or_else(|| request(format!("`{list}` has no entry in slot {s}")))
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

/// What [`channels_set`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetOutcome {
    /// The slot had no entry and a new one was made (from the entry defaults of the spec).
    pub created: bool,
    /// The dotted paths whose value changed.
    pub changed: Vec<String>,
}

/// Set fields of the entry in `slot` of `list`. An existing entry is changed field by field; for `channels` a slot
/// without an entry gets a new one made of the entry defaults (see [`new_channel_entry`]) and `fields`. The keys
/// `slot` and `number` cannot be set. The entries stay sorted by slot.
pub fn channels_set(
    doc: &mut Value,
    list: &str,
    slot: i64,
    fields: &Map<String, Value>,
) -> Result<SetOutcome> {
    for reserved in ["slot", "number"] {
        if fields.contains_key(reserved) {
            return Err(request(format!(
                "{reserved} cannot be set; it is the address of the entry"
            )));
        }
    }
    let radio = doc
        .get("radio")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| Error::Document("the document has no `radio`".into()))?;
    let entries = list_mut(doc, list)?;
    let mut changed = Vec::new();
    if let Some(entry) = entries.iter_mut().find(|e| slot_of(e) == Some(slot)) {
        // all or nothing: the fields go into a copy that replaces the entry when every one was accepted
        let mut copy = entry.clone();
        // (an entry found by its `slot` is an object)
        if let Value::Object(map) = &mut copy {
            merge_fields(map, fields, "", &mut changed)?;
        }
        *entry = copy;
        return Ok(SetOutcome {
            created: false,
            changed,
        });
    }
    if list != "channels" {
        return Err(request(format!(
            "`{list}` has no entry in slot {slot}, and only `channels` entries are created"
        )));
    }
    let mut fresh = new_channel_entry(&radio, slot)?;
    let Some(map) = fresh.as_object_mut() else {
        return Err(Error::Spec("the entry defaults are not an object".into()));
    };
    merge_fields(map, fields, "", &mut changed)?;
    let at = entries
        .iter()
        .position(|e| slot_of(e).is_some_and(|s| s > slot))
        .unwrap_or(entries.len());
    entries.insert(at, fresh);
    Ok(SetOutcome {
        created: true,
        changed,
    })
}

/// Remove the entries in `slots` from `list`; every slot must have an entry (nothing is removed otherwise). Returns the
/// removed entries. On import the slot becomes empty.
pub fn channels_delete(doc: &mut Value, list: &str, slots: &[i64]) -> Result<Vec<Value>> {
    let entries = list_mut(doc, list)?;
    for s in slots {
        if !entries.iter().any(|e| slot_of(e) == Some(*s)) {
            return Err(request(format!("`{list}` has no entry in slot {s}")));
        }
    }
    let mut removed = Vec::new();
    entries.retain(|e| {
        if slot_of(e).is_some_and(|s| slots.contains(&s)) {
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

/// Set the setting at `path` (see [`settings_get`]) to `value`; returns the old value. The path must lead to a single
/// value (not a group) and the new value must be of the same kind.
pub fn settings_set(doc: &mut Value, path: &str, value: &Value) -> Result<Value> {
    settings_ref(doc)?;
    if path.is_empty() {
        return Err(request("a setting path is needed"));
    }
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
        assert!(channels_get(&d, "home", None)
            .unwrap_err()
            .to_string()
            .contains("unknown list"));
        assert!(channels_get(&json!({}), "channels", None)
            .unwrap_err()
            .to_string()
            .contains("no `channels` list"));
        assert!(channels_get(&json!({"channels": 3}), "channels", None).is_err());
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
        assert!(channels_delete(&mut d, "home", &[0]).is_err());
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
}
