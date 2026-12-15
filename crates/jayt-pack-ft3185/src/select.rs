//! The selection of the pack's spec from the shared dictionaries (`spec/dictionary/`).
//!
//! The build script includes this file with `#[path]` and the unit tests call it, so the logic lives in one place. It
//! has no dependency on the rest of the crate.
//!
//! The formats of the pack are the constant [`FORMATS`]. The selection holds those formats and every region, record,
//! field, enum, undecoded range, check rule and normalisation rule that they need, records and enums reached through
//! other records and fields included. It changes no value. The shape changes are exactly these:
//!
//! - `schema_version` is added to each file that a kit schema validates (by the build script, which knows the schema);
//! - `ksy` is left out of formats, regions, records and fields;
//! - `radios` is left out of fields and enums;
//! - `countries` is left out of the normalisation file;
//! - each `formats` list keeps only the formats of [`FORMATS`];
//! - `radios` in `version.json` names the FT-3185 only.

use std::collections::BTreeSet;

use serde_json::{json, Map, Value};

/// The formats of the pack.
pub const FORMATS: [&str; 1] = ["ft3185_image"];
/// The radio of the pack, as the shared dictionaries name it.
pub const RADIO: &str = "FT-3185";
/// The shared dictionaries the selection reads, in the order of its output.
pub const SOURCES: [&str; 6] = [
    "fields.json",
    "enums.json",
    "undecoded.json",
    "check.json",
    "normalisation.json",
    "version.json",
];
/// The key prefix of the normalisation rules of the radio.
const RULE_PREFIX: &str = "ft3185_";
/// The normalisation rules the formats of the pack read besides those with the key prefix of the radio.
const SHARED_RULES: [&str; 3] = ["import_merge", "tx_derivation", "template_free"];

fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn is_ours(format: &str) -> bool {
    FORMATS.contains(&format)
}

/// The key of a rule that belongs to another format of the radio: `<format key>_…`, with the format key of a format
/// that the pack does not supply (`ft3185_rt_layout` belongs to `ft3185_rt`).
fn of_other_format(key: &str, all_formats: &[String]) -> bool {
    all_formats
        .iter()
        .any(|f| !is_ours(f) && key.starts_with(&format!("{f}_")))
}

fn take_object<'a>(v: &'a mut Value, name: &str) -> Result<&'a mut Map<String, Value>, String> {
    v.as_object_mut()
        .ok_or_else(|| format!("{name}: the file is not a JSON object"))
}

/// The pack's files from the six shared dictionaries `sources` (in the order of [`SOURCES`]). Each output has no
/// `$schema` key; the caller adds `schema_version`.
pub fn select(sources: &[Value]) -> Result<Vec<(&'static str, Value)>, String> {
    if sources.len() != SOURCES.len() {
        return Err(format!("expected {} dictionaries", SOURCES.len()));
    }
    for (name, v) in SOURCES.iter().zip(sources) {
        if !v.is_object() {
            return Err(format!("{name}: the file is not a JSON object"));
        }
    }
    let (fields, enums, undecoded, check, norm, version) = (
        &sources[0],
        &sources[1],
        &sources[2],
        &sources[3],
        &sources[4],
        &sources[5],
    );
    let all_formats: Vec<String> = list(fields, "formats")
        .iter()
        .map(|f| s(f, "key").to_owned())
        .collect();
    for f in FORMATS {
        if !all_formats.iter().any(|k| k == f) {
            return Err(format!("fields.json: format {f} is not defined"));
        }
    }
    let (fields_out, used_enums) = select_fields(fields)?;
    Ok(vec![
        ("fields.json", fields_out),
        ("enums.json", select_enums(enums, &used_enums)?),
        ("undecoded.json", select_undecoded(undecoded)?),
        ("check.json", select_check(check)?),
        (
            "normalisation.json",
            select_normalisation(norm, &all_formats)?,
        ),
        ("version.json", select_version(version)?),
    ])
}

/// `fields.json`: the formats, regions, records and fields of the pack; with the enums its fields name.
fn select_fields(src: &Value) -> Result<(Value, BTreeSet<String>), String> {
    let regions: Vec<Value> = list(src, "regions")
        .iter()
        .filter(|r| is_ours(s(r, "format")))
        .cloned()
        .collect();
    // the records of the regions, and the records those nest (a sub-record, an element or a union case)
    let mut records: BTreeSet<String> = regions
        .iter()
        .filter_map(|r| r.get("record").and_then(Value::as_str).map(str::to_owned))
        .collect();
    loop {
        let before = records.len();
        for f in list(src, "fields") {
            if !records.contains(s(f, "record")) {
                continue;
            }
            if let Some(e) = f.get("element").and_then(Value::as_str) {
                records.insert(e.to_owned());
            }
            if let Some(e) = f.get("record_ref").and_then(Value::as_str) {
                records.insert(e.to_owned());
            }
            for c in f
                .pointer("/union/cases")
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice)
            {
                records.insert(s(c, "record").to_owned());
            }
        }
        if records.len() == before {
            break;
        }
    }
    let formats: Vec<Value> = list(src, "formats")
        .iter()
        .filter(|f| is_ours(s(f, "key")))
        .cloned()
        .collect();
    let fields: Vec<Value> = list(src, "fields")
        .iter()
        .filter(|f| records.contains(s(f, "record")))
        .filter(|f| {
            // a field that names radios belongs to the pack only when it names the radio of the pack
            f.get("radios")
                .and_then(Value::as_array)
                .is_none_or(|r| r.iter().any(|x| x == RADIO))
        })
        .cloned()
        .collect();
    let enums = fields
        .iter()
        .filter_map(|f| f.get("enum").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let mut out = json!({
        "spec_version": src["spec_version"],
        "formats": formats,
        "regions": regions,
        "records": list(src, "records").iter()
            .filter(|r| records.contains(s(r, "key"))).cloned().collect::<Vec<_>>(),
        "fields": fields,
    });
    for table in ["formats", "regions", "records", "fields"] {
        for item in out[table].as_array_mut().into_iter().flatten() {
            if let Some(m) = item.as_object_mut() {
                m.remove("ksy");
                if table == "fields" {
                    m.remove("radios");
                }
            }
        }
    }
    Ok((out, enums))
}

/// `enums.json`: the enums that apply to the radio or that its fields name.
fn select_enums(src: &Value, used: &BTreeSet<String>) -> Result<Value, String> {
    let enums: Vec<Value> = list(src, "enums")
        .iter()
        .filter(|e| used.contains(s(e, "key")) || list(e, "radios").iter().any(|r| r == RADIO))
        .cloned()
        .map(|mut e| {
            if let Some(m) = e.as_object_mut() {
                m.remove("radios");
            }
            e
        })
        .collect();
    Ok(json!({"spec_version": src["spec_version"], "enums": enums}))
}

/// `undecoded.json`: the ranges of the pack's formats.
fn select_undecoded(src: &Value) -> Result<Value, String> {
    let ranges: Vec<Value> = list(src, "ranges")
        .iter()
        .filter(|r| is_ours(s(r, "format")))
        .cloned()
        .collect();
    Ok(json!({"spec_version": src["spec_version"], "ranges": ranges}))
}

/// `check.json`: the rules that apply to the pack's formats (the `formats` list cut to them) and the codes they use.
fn select_check(src: &Value) -> Result<Value, String> {
    let rules: Vec<Value> = list(src, "rules")
        .iter()
        .filter(|r| {
            list(r, "formats")
                .iter()
                .any(|f| is_ours(f.as_str().unwrap_or_default()))
        })
        .cloned()
        .map(|mut r| {
            let ours: Vec<Value> = list(&r, "formats")
                .iter()
                .filter(|f| is_ours(f.as_str().unwrap_or_default()))
                .cloned()
                .collect();
            r["formats"] = ours.into();
            r
        })
        .collect();
    let used: BTreeSet<&str> = rules.iter().map(|r| s(r, "code")).collect();
    let codes: Vec<Value> = list(src, "codes")
        .iter()
        .filter(|c| used.contains(s(c, "key")))
        .cloned()
        .collect();
    let mut out = Map::new();
    out.insert("spec_version".into(), src["spec_version"].clone());
    if let Some(c) = src.get("conventions") {
        out.insert("conventions".into(), c.clone());
    }
    out.insert("codes".into(), codes.into());
    out.insert("rules".into(), rules.into());
    Ok(Value::Object(out))
}

/// `normalisation.json`: the rules of the radio that no other format of it owns, and the shared ones. `countries` is
/// left out.
fn select_normalisation(src: &Value, all_formats: &[String]) -> Result<Value, String> {
    let rules: Vec<Value> = list(src, "rules")
        .iter()
        .filter(|r| {
            let key = s(r, "key");
            SHARED_RULES.contains(&key)
                || (key.starts_with(RULE_PREFIX) && !of_other_format(key, all_formats))
        })
        .cloned()
        .collect();
    Ok(json!({"spec_version": src["spec_version"], "rules": rules}))
}

/// `version.json`: `radios` names the radio of the pack only.
fn select_version(src: &Value) -> Result<Value, String> {
    let mut v = src.clone();
    let m = take_object(&mut v, "version.json")?;
    m.insert("radios".into(), json!([RADIO]));
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn region(key: &str, format: &str, record: Option<&str>) -> Value {
        let mut r = json!({"key": key, "format": format, "ksy": "x"});
        if let Some(rec) = record {
            r["record"] = rec.into();
        }
        r
    }

    fn sources() -> Vec<Value> {
        vec![
            json!({"spec_version": "1", "formats": [
                {"key": "ft3185_image", "ksy": "k"}, {"key": "ft3185_rt", "embeds": "ft3185_image"}],
                "regions": [region("a", "ft3185_image", Some("outer")), region("b", "ft3185_rt", Some("other"))],
                "records": [{"key": "outer", "ksy": "k"}, {"key": "inner"}, {"key": "other"}],
                "fields": [
                    {"record": "outer", "key": "x", "element": "inner", "enum": "e1", "ksy": "k"},
                    {"record": "outer", "key": "y", "radios": ["FT-3185"]},
                    {"record": "outer", "key": "z", "radios": ["FTX-1"]},
                    {"record": "inner", "key": "u", "union": {"cases": [{"record": "case"}]}},
                    {"record": "case", "key": "v"},
                    {"record": "other", "key": "w", "enum": "e2"}]}),
            json!({"spec_version": "1", "enums": [
                {"key": "e1", "radios": ["FTX-1"]}, {"key": "e2"},
                {"key": "e3", "radios": ["FT-3185", "FTX-1"]}]}),
            json!({"spec_version": "1", "ranges": [{"format": "ft3185_image"}, {"format": "ft3185_rt"}]}),
            json!({"spec_version": "1", "conventions": {}, "codes": [{"key": "c1"}, {"key": "c2"}], "rules": [
                {"key": "r1", "code": "c1", "formats": ["ft3185_image", "ft3185_rt"]},
                {"key": "r2", "code": "c2", "formats": ["ft3185_rt"]}]}),
            json!({"spec_version": "1", "countries": [1], "rules": [
                {"key": "ft3185_undecoded_listing"}, {"key": "ft3185_rt_header"},
                {"key": "ftx1_image_document"}, {"key": "tx_derivation"}, {"key": "rt_name"}]}),
            json!({"spec_version": "1", "date": "d", "radios": ["FTX-1", "FT-3185"]}),
        ]
    }

    fn keys(v: &Value, table: &str) -> Vec<String> {
        list(v, table)
            .iter()
            .map(|x| s(x, "key").to_owned())
            .collect()
    }

    #[test]
    fn the_selection_holds_what_the_formats_need() {
        let out = select(&sources()).unwrap();
        let by = |n: &str| out.iter().find(|(k, _)| *k == n).unwrap().1.clone();
        let f = by("fields.json");
        assert_eq!(keys(&f, "formats"), ["ft3185_image"]);
        assert_eq!(keys(&f, "regions"), ["a"]);
        assert_eq!(
            keys(&f, "records"),
            ["outer", "inner"].map(String::from)[..]
        );
        let fields: Vec<_> = list(&f, "fields").iter().map(|x| s(x, "key")).collect();
        assert_eq!(fields, ["x", "y", "u", "v"]);
        assert_eq!(keys(&by("enums.json"), "enums"), ["e1", "e3"]);
        assert_eq!(list(&by("undecoded.json"), "ranges").len(), 1);
        let c = by("check.json");
        assert_eq!(keys(&c, "rules"), ["r1"]);
        assert_eq!(list(&c, "rules")[0]["formats"], json!(["ft3185_image"]));
        assert_eq!(keys(&c, "codes"), ["c1"]);
        let n = by("normalisation.json");
        assert_eq!(
            keys(&n, "rules"),
            ["ft3185_undecoded_listing", "tx_derivation"]
        );
        assert!(n.get("countries").is_none());
        assert_eq!(by("version.json")["radios"], json!(["FT-3185"]));
    }

    #[test]
    fn only_the_shape_changes_and_no_value() {
        let src = sources();
        let out = select(&src).unwrap();
        let f = &out[0].1;
        // `ksy` and `radios` are gone, nothing else of the selected objects differs
        let region_out = &list(f, "regions")[0];
        assert!(region_out.get("ksy").is_none());
        let mut expect = src[0]["regions"][0].clone();
        expect.as_object_mut().unwrap().remove("ksy");
        assert_eq!(region_out, &expect);
        let y = list(f, "fields")
            .iter()
            .find(|x| s(x, "key") == "y")
            .unwrap();
        assert_eq!(y, &json!({"record": "outer", "key": "y"}));
        assert_eq!(f["spec_version"], "1");
    }

    #[test]
    fn a_bad_input_names_the_file() {
        assert!(select(&[]).is_err());
        let mut bad = sources();
        bad[3] = json!([]);
        assert!(select(&bad).unwrap_err().contains("check.json"));
        let mut missing = sources();
        missing[0]["formats"] = json!([]);
        assert!(select(&missing).unwrap_err().contains("ft3185_image"));
        let mut v = json!(1);
        assert!(take_object(&mut v, "x.json")
            .unwrap_err()
            .contains("x.json"));
    }

    #[test]
    fn a_rule_of_another_format_is_not_ours() {
        let all = ["ft3185_image".to_owned(), "ft3185_rt".to_owned()];
        assert!(of_other_format("ft3185_rt_header", &all));
        assert!(!of_other_format("ft3185_image_x", &all));
        assert!(!of_other_format("ft3185_undecoded_listing", &all));
    }
}
