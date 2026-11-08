//! Look-ups in the embedded spec (SPEC R12 `dict_lookup`, `dict_search`, `cat_describe`, `tones`, `spec_version`).
//! Pure functions over `spec/dictionary/`; nothing is carried here that the spec does not hold.

use std::collections::BTreeSet;

use serde_json::{json, Map, Value};

use crate::error::{Error, Result};
use crate::protocol::gate::{Gate, Path};
use crate::spec::{dictionary, spec, DICTIONARY_FILES};

/// The properties by which an entry of a dictionary is found.
const ID_KEYS: [&str; 4] = ["key", "code", "doc_key", "id"];
/// The properties whose text a search reads.
const TEXT_KEYS: [&str; 6] = ["key", "code", "doc_key", "id", "name", "doc"];

/// Every entry of every list of objects of the dictionaries: `(file, section, entry)`.
fn entries() -> Result<Vec<(&'static str, &'static str, &'static Value)>> {
    let mut all = Vec::new();
    for (file, _) in DICTIONARY_FILES {
        let Some(top) = dictionary(file)?.as_object() else {
            continue;
        };
        for (section, v) in top {
            if let Some(list) = v.as_array() {
                all.extend(
                    list.iter()
                        .filter(|e| e.is_object())
                        .map(|e| (*file, section.as_str(), e)),
                );
            }
        }
    }
    Ok(all)
}

fn ids(entry: &Value) -> impl Iterator<Item = &str> {
    ID_KEYS
        .into_iter()
        .filter_map(move |k| entry.get(k).and_then(Value::as_str))
}

fn first_id(entry: &Value) -> Option<&str> {
    ids(entry).next()
}

/// Every dictionary entry whose `key`, `code`, `doc_key` or `id` is `key` (case does not matter): the field
/// `ftx1.channel_record.name`, the menu item `01-01-01` or `apo`, the CAT command `FA`, the check code
/// `enum_member`, ... At most `limit` entries; each is `{dictionary, section, entry}`.
pub fn dict_lookup(key: &str, limit: usize) -> Result<Vec<Value>> {
    let key = key.trim();
    if key.is_empty() {
        return Err(Error::Request("a key is needed".into()));
    }
    Ok(entries()?
        .into_iter()
        .filter(|(_, _, e)| ids(e).any(|i| i.eq_ignore_ascii_case(key)))
        .take(limit)
        .map(|(file, section, e)| json!({"dictionary": file, "section": section, "entry": e}))
        .collect())
}

/// The result of [`dict_search`].
#[derive(Debug, Clone, PartialEq)]
pub struct Search {
    /// Entries that match, at most the limit; each `{dictionary, section, key, name}`.
    pub hits: Vec<Value>,
    /// How many entries match in all.
    pub total: usize,
}

/// Entries whose key, name or documentation contains every word of `query` (case does not matter).
pub fn dict_search(query: &str, limit: usize) -> Result<Search> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Err(Error::Request("a search text is needed".into()));
    }
    let mut hits = Vec::new();
    let mut total = 0;
    for (file, section, e) in entries()? {
        let text = TEXT_KEYS
            .iter()
            .filter_map(|k| e.get(*k).and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n")
            .to_lowercase();
        if words.iter().all(|w| text.contains(w.as_str())) {
            total += 1;
            if hits.len() < limit {
                hits.push(json!({
                    "dictionary": file,
                    "section": section,
                    "key": first_id(e),
                    "name": e.get("name"),
                }));
            }
        }
    }
    Ok(Search { hits, total })
}

fn radio_key(radio: &str) -> Result<&'static str> {
    match radio.to_ascii_lowercase().replace('-', "").as_str() {
        "ftx1" => Ok("ftx1"),
        "ft3185" => Ok("ft3185"),
        _ => Err(Error::Request(format!(
            "unknown radio {radio:?} (FTX-1 or FT-3185)"
        ))),
    }
}

fn verdict(gate: &Gate, frame: &[u8]) -> Value {
    match gate.check(frame) {
        Ok(entry) => json!({"admitted": true, "entry": entry}),
        Err(why) => json!({"admitted": false, "reason": why.to_string()}),
    }
}

/// Describe a CAT command of the protocol dictionary of `radio` (`FTX-1` or `FT-3185`): `command` is the code (`FA`)
/// or a whole frame (`FA014250000;`). For a frame the answer adds what the read gate and the write gate say about it
/// (with no opt-in open): the entry that admits it, or why it is refused. Nothing is sent; this reads the spec.
pub fn cat_describe(command: &str, radio: &str) -> Result<Value> {
    let radio = radio_key(radio)?;
    let text = command.trim();
    if text.is_empty() {
        return Err(Error::Request("a command is needed".into()));
    }
    let protocol = dictionary(&format!("protocol_{radio}.json"))?;
    let commands = protocol
        .get("commands")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::Spec(format!("protocol_{radio}.json has no commands")))?;
    let is_frame = text.ends_with(';');
    let code: String = if is_frame {
        text.chars().take(2).collect()
    } else {
        text.to_owned()
    };
    let found = commands.iter().find(|c| {
        c.get("code")
            .and_then(Value::as_str)
            .is_some_and(|k| k.eq_ignore_ascii_case(&code))
    });
    let mut out = Map::new();
    out.insert("radio".into(), radio.into());
    out.insert("code".into(), code.to_uppercase().into());
    out.insert("command".into(), found.cloned().unwrap_or(Value::Null));
    if is_frame {
        let none = BTreeSet::new();
        let frame = text.as_bytes();
        out.insert(
            "read_path".into(),
            verdict(
                &Gate::load(radio, Path::Read, &none, None)
                    .map_err(|e| Error::Spec(e.to_string()))?,
                frame,
            ),
        );
        out.insert(
            "write_path".into(),
            verdict(
                &Gate::load(radio, Path::Write, &none, None)
                    .map_err(|e| Error::Spec(e.to_string()))?,
                frame,
            ),
        );
    }
    if found.is_none() {
        out.insert(
            "note".into(),
            format!("no command {code:?} in protocol_{radio}.json").into(),
        );
    }
    Ok(Value::Object(out))
}

/// The CTCSS tones and DCS codes of the spec, and the names of the tone/squelch modes, for `radio` (`FTX-1`,
/// `FT-3185`) or for both when `None`.
pub fn tones(radio: Option<&str>) -> Result<Value> {
    let want = match radio {
        Some(r) => Some(match radio_key(r)? {
            "ftx1" => "FTX-1",
            _ => "FT-3185",
        }),
        None => None,
    };
    let mut out = Map::new();
    for e in &spec()?.enums {
        let kind = match e.key.as_str() {
            "ftx1.ctcss" => "ctcss_hz",
            "ftx1.dcs" => "dcs",
            "ftx1.sql_type" | "ft3185.tone_mode" => "tone_modes",
            _ => continue,
        };
        let radios: Vec<&String> = e
            .radios
            .iter()
            .filter(|r| want.is_none_or(|w| r.as_str() == w))
            .collect();
        if radios.is_empty() {
            continue;
        }
        let names: Vec<&str> = e.values.iter().map(|v| v.name.as_str()).collect();
        if kind == "tone_modes" {
            let m = out
                .entry("tone_modes".to_owned())
                .or_insert_with(|| Value::Object(Map::new()));
            for r in radios {
                m[r.as_str()] = json!(names);
            }
        } else {
            out.insert(
                kind.into(),
                json!({"enum": e.key, "radios": e.radios, "values": names}),
            );
        }
    }
    Ok(Value::Object(out))
}

/// The version of the embedded spec: `{spec_version, date, radios}`.
pub fn spec_version() -> Result<Value> {
    let mut v = dictionary("version.json")?.clone();
    if let Value::Object(m) = &mut v {
        m.remove("$schema");
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_finds_entries_of_every_dictionary_by_their_id() {
        let a = dict_lookup("01-01-01", 10).unwrap();
        assert!(a.iter().any(|h| h["dictionary"] == "menu_ftx1.json"));
        let b = dict_lookup("APO", 10).unwrap();
        assert!(b.iter().any(|h| h["dictionary"] == "menu_ft3185.json"));
        let c = dict_lookup("fa", 10).unwrap();
        assert!(c.iter().any(|h| h["section"] == "commands"));
        let d = dict_lookup("ftx1.ctcss", 10).unwrap();
        assert_eq!(d[0]["dictionary"], "enums.json");
        assert_eq!(dict_lookup("fa", 1).unwrap().len(), 1);
        assert!(dict_lookup("no such key", 10).unwrap().is_empty());
        assert!(dict_lookup("  ", 10).is_err());
    }

    #[test]
    fn search_matches_all_words_and_counts() {
        let s = dict_search("ctcss tone", 3).unwrap();
        assert!(s.total >= s.hits.len());
        assert!(!s.hits.is_empty());
        assert!(s.hits.len() <= 3);
        let narrow = dict_search("zzzz-not-in-the-spec", 3).unwrap();
        assert_eq!(narrow.total, 0);
        assert!(dict_search("   ", 3).is_err());
        let all = dict_search("ID", 1000).unwrap();
        assert_eq!(all.hits.len(), all.total.min(1000));
    }

    #[test]
    fn cat_describe_reports_command_and_gate_verdicts() {
        let id = cat_describe("ID", "FTX-1").unwrap();
        assert_eq!(id["code"], "ID");
        assert!(id["command"].is_object());
        assert!(id.get("read_path").is_none());
        let frame = cat_describe("ID;", "ftx1").unwrap();
        assert_eq!(frame["read_path"]["admitted"], true);
        assert!(frame["read_path"]["entry"].is_string());
        // a power command is on the deny list for the read path; a frame without a command entry is noted
        let ps = cat_describe("PS0;", "FTX-1").unwrap();
        assert_eq!(ps["read_path"]["admitted"], false);
        let unknown = cat_describe("QQ", "FTX-1").unwrap();
        assert!(unknown["note"].as_str().unwrap().contains("QQ"));
        assert!(unknown["command"].is_null());
        let long = cat_describe("FA014250000;", "FTX-1").unwrap();
        assert_eq!(long["code"], "FA");
        assert!(long["write_path"]["admitted"].is_boolean());
        let ft = cat_describe("START", "FT-3185").unwrap();
        assert!(ft["command"].is_object());
        assert!(cat_describe("", "FTX-1").is_err());
        assert!(cat_describe("ID", "X").is_err());
    }

    #[test]
    fn tones_come_from_the_enums() {
        let all = tones(None).unwrap();
        assert_eq!(all["ctcss_hz"]["values"][0], "67.0");
        assert_eq!(all["dcs"]["values"][0], "023");
        assert!(all["tone_modes"]["FTX-1"].is_array());
        assert!(all["tone_modes"]["FT-3185"].is_array());
        let ft = tones(Some("ft3185")).unwrap();
        assert!(ft["tone_modes"].get("FTX-1").is_none());
        assert!(ft["ctcss_hz"].is_object());
        assert!(tones(Some("x")).is_err());
    }

    #[test]
    fn the_version_is_the_embedded_one() {
        let v = spec_version().unwrap();
        assert_eq!(v["spec_version"], spec().unwrap().version.as_str());
        assert!(v.get("$schema").is_none());
        assert!(v["radios"].is_array());
        assert!(dictionary("nope.json").is_err());
    }
}
