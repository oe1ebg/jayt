//! The selection of the pack's spec from the shared dictionaries (`spec/dictionary/`).
//!
//! The build script includes this file with `#[path]` and the unit tests call it, so the logic lives in one place. It
//! has no dependency on the rest of the crate.
//!
//! The formats of the pack are the constant [`FORMATS`]. The selection holds them and every region, record, field, enum,
//! undecoded range, check rule and normalisation rule that it needs, records and enums reached through other records
//! and fields included, and the enums and rules that the code of the pack reads by name. It changes no value. The
//! shape changes are exactly these:
//!
//! - `schema_version` is added to each file that a kit schema validates (by the build script, which knows the schema);
//! - `ksy` is left out of formats, regions, records and fields;
//! - `tables` keeps the tables whose record the selection holds, unchanged (the tables of the other radio name a record
//!   of that radio);
//! - `radios` is left out of fields and enums;
//! - each field of the channel record that has a `doc_key` and is not derived gets a `default`: the value at the
//!   `doc_key` in the entry defaults of the cross rule for the radio (a field of kind `zero` or `unknown` that the table
//!   lacks gets the zero of its type); fields of other records get none;
//! - `menu` is left out of fields (the link also stands in the image cells of `menu_ftx1.json`);
//! - `countries` of the normalisation file goes unchanged to its own file `countries.json`;
//! - each `formats` list keeps only the formats of [`FORMATS`];
//! - `radios` in `version.json` names the FTX-1 only;
//! - the `codec` of `ftx1_sd` moves whole to `params.codec`, the `assembly` of `ftx1_sd_body` moves whole to
//!   `params.assembly`, and the `copy_of` pairs of the regions of `ftx1_sd_body` move to `params.copies` (a list of
//!   `{region, copy_of}` in region order); the regions lose `copy_of`. A source that lacks one of these members is
//!   refused with an error that names it;
//! - the 19 `copy_of` pairs of the regions of `ftx1_rt` move the same way to `params.copies` of `ftx1_rt` (in region
//!   order), and its regions lose `copy_of`; a source without copy pairs for `ftx1_rt` is refused;
//! - the regions `ftx1_rt.image_old` and `ftx1_rt.image_new`, which hold the embedded radio image, change their kind
//!   from `decoded` to `structure` (the image is checked as a format of its own).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value};

/// The formats of the pack.
pub const FORMATS: [&str; 5] = [
    "ftx1_image",
    "ftx1_adms",
    "ftx1_sd",
    "ftx1_sd_body",
    "ftx1_rt",
];
/// The format whose `codec` moves to `params.codec`.
pub const SD_FORMAT: &str = "ftx1_sd";
/// The format whose `assembly` moves to `params.assembly` and whose `copy_of` pairs move to `params.copies`.
pub const SD_BODY_FORMAT: &str = "ftx1_sd_body";
/// The format whose `copy_of` pairs move to `params.copies` and whose image regions become `structure`.
pub const RT_FORMAT: &str = "ftx1_rt";
/// The regions of `ftx1_rt` that hold the embedded radio image.
const RT_IMAGE_REGIONS: [&str; 2] = ["ftx1_rt.image_old", "ftx1_rt.image_new"];
/// The radio of the pack, as the shared dictionaries name it.
pub const RADIO: &str = "FTX-1";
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
const RULE_PREFIX: &str = "ftx1_";
/// The normalisation rules that the code of the pack reads by name; each must be in the source.
const NAMED_RULES: [&str; 22] = [
    "import_merge",
    "template_free",
    "cross_home",
    "cross_ft3185_to_ftx1",
    "tx_derivation",
    "rt_country",
    "rt_band_shifts",
    "rt_undecoded_listing",
    "ftx1_image_document",
    "rt_layout_detection",
    "rt_header",
    "rt_direction",
    "rt_mode_map",
    "rt_tone_map",
    "rt_name",
    "rt_five_mhz_usb",
    "rt_clarifier",
    "rt_noise_blanker_byte",
    "rt_filter_record",
    "rt_document_slots",
    "rt_vendor_only_keys",
    "rt_filter_limits",
];
/// The enums that the code of the pack reads by name.
const NAMED_ENUMS: [&str; 8] = [
    "ftx1.home_band",
    "ftx1.band_stack_band",
    "ftx1.dcs",
    "ftx1.rpt_dir",
    "ftx1.mode",
    "ftx1.sql_type",
    "ftx1_rt.mode",
    "ftx1_rt.tone_mode",
];

/// What [`select`] makes.
pub struct Selection {
    /// The files that have a kit schema, in the order of [`SOURCES`]. They have no `$schema` key; the caller adds
    /// `schema_version`.
    pub files: Vec<(&'static str, Value)>,
    /// The content of `countries.json`.
    pub countries: Value,
}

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

/// The pack's files from the six shared dictionaries `sources` (in the order of [`SOURCES`]).
pub fn select(sources: &[Value]) -> Result<Selection, String> {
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
    let (fields_out, used_enums) = select_fields(fields, norm)?;
    let countries = norm
        .get("countries")
        .filter(|c| c.is_array())
        .cloned()
        .ok_or("normalisation.json: `countries` is not a list")?;
    let files = vec![
        ("fields.json", fields_out),
        ("enums.json", select_enums(enums, &used_enums)?),
        ("undecoded.json", select_undecoded(undecoded)?),
        ("check.json", select_check(check)?),
        (
            "normalisation.json",
            select_normalisation(norm, &all_formats)?,
        ),
        ("version.json", select_version(version)?),
    ];
    Ok(Selection { files, countries })
}

/// `fields.json`: the formats, regions, records and fields of the pack; with the enums its fields name.
fn select_fields(src: &Value, norm: &Value) -> Result<(Value, BTreeSet<String>), String> {
    let pick = |table: &str, keep: &dyn Fn(&Value) -> bool| -> Vec<Value> {
        list(src, table)
            .iter()
            .filter(|v| keep(v))
            .cloned()
            .collect()
    };
    let formats = pick("formats", &|f| is_ours(s(f, "key")));
    let regions = pick("regions", &|r| is_ours(s(r, "format")));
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
            for k in ["element", "record_ref"] {
                if let Some(e) = f.get(k).and_then(Value::as_str) {
                    records.insert(e.to_owned());
                }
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
    // a field that names radios belongs to the pack only when it names the radio of the pack
    let fields = pick("fields", &|f| {
        records.contains(s(f, "record"))
            && f.get("radios")
                .and_then(Value::as_array)
                .is_none_or(|r| r.iter().any(|x| x == RADIO))
    });
    let enums = fields
        .iter()
        .filter_map(|f| f.get("enum").and_then(Value::as_str).map(str::to_owned))
        .chain(NAMED_ENUMS.map(str::to_owned))
        .collect();
    let (formats, regions) = move_sd_members(formats, regions)?;
    let mut out = json!({
        "spec_version": src["spec_version"],
        "formats": formats,
        "regions": regions,
        "records": pick("records", &|r| records.contains(s(r, "key"))),
        "fields": fields,
        "tables": list(src, "tables").iter()
            .filter(|t| records.contains(s(t, "record"))).cloned().collect::<Vec<_>>(),
    });
    add_defaults(&mut out, norm)?;
    for table in ["formats", "regions", "records", "fields"] {
        for item in out[table].as_array_mut().into_iter().flatten() {
            if let Some(m) = item.as_object_mut() {
                m.remove("ksy");
                if table == "fields" {
                    m.remove("radios");
                    m.remove("menu");
                }
            }
        }
    }
    Ok((out, enums))
}

/// The record whose fields get a `default`.
pub const CHANNEL_RECORD: &str = "ftx1.channel_record";
/// The normalisation rule whose entry defaults give the values, and the member of its `params` that holds them.
const DEFAULTS_RULE: &str = "cross_ft3185_to_ftx1";
const DEFAULTS_MEMBER: &str = "ftx1_defaults";

/// The value at a dotted path in an object of entry defaults.
fn at_path<'a>(table: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(table, |v, k| v.get(k))
}

/// Give each field of the channel record that has a `doc_key` and is not derived a `default`: the value at the
/// `doc_key` (a dotted key is a path) in the entry defaults of the cross rule, so that no table value is written in
/// code. A field of kind `zero` or `unknown` that the table does not name gets the zero of its type (false for a
/// flag, 0 for bits): the radio stores no value there and a built entry needs the zero bits. A decoded field that the
/// table lacks is an error that names it. Fields of other records get no default.
fn add_defaults(out: &mut Value, norm: &Value) -> Result<(), String> {
    let table = list(norm, "rules")
        .iter()
        .find(|r| s(r, "key") == DEFAULTS_RULE)
        .ok_or_else(|| format!("normalisation.json: the rule {DEFAULTS_RULE} is missing"))?
        .pointer(&format!("/params/{DEFAULTS_MEMBER}"))
        .filter(|t| t.is_object())
        .ok_or_else(|| {
            format!("normalisation.json: the rule {DEFAULTS_RULE} has no {DEFAULTS_MEMBER}")
        })?;
    for f in out["fields"].as_array_mut().into_iter().flatten() {
        if s(f, "record") != CHANNEL_RECORD
            || f.get("derived") == Some(&Value::Bool(true))
            || f.get("doc_key").and_then(Value::as_str).is_none()
        {
            continue;
        }
        let doc_key = s(f, "doc_key").to_owned();
        let value = match at_path(table, &doc_key) {
            Some(v) => v.clone(),
            None if matches!(s(f, "kind"), "zero" | "unknown") => {
                if s(f, "type") == "flag" {
                    json!(false)
                } else {
                    json!(0)
                }
            }
            None => {
                return Err(format!(
                    "normalisation.json: {DEFAULTS_RULE} has no {DEFAULTS_MEMBER} value for the field {}",
                    s(f, "key")
                ))
            }
        };
        if let Some(m) = f.as_object_mut() {
            m.insert("default".into(), value);
        }
    }
    Ok(())
}

/// Move the members of the microSD formats and of `ftx1_rt` that the kit schema has no place for (see the module docs).
/// A member that the source lacks is an error that names it.
fn move_sd_members(
    mut formats: Vec<Value>,
    mut regions: Vec<Value>,
) -> Result<(Vec<Value>, Vec<Value>), String> {
    let mut copies: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
    for r in &mut regions {
        let format = s(r, "format").to_owned();
        let Some(format) = [SD_BODY_FORMAT, RT_FORMAT]
            .into_iter()
            .find(|f| *f == format)
        else {
            continue;
        };
        if let Some(m) = r.as_object_mut() {
            if let Some(orig) = m.remove("copy_of") {
                copies
                    .entry(format)
                    .or_default()
                    .push(json!({"region": m["key"], "copy_of": orig}));
            }
        }
    }
    for r in &mut regions {
        if RT_IMAGE_REGIONS.contains(&s(r, "key")) {
            if let Some(m) = r.as_object_mut() {
                m.insert("kind".into(), "structure".into());
            }
        }
    }
    for f in &mut formats {
        let key = s(f, "key").to_owned();
        let (member, with_copies) = match key.as_str() {
            SD_FORMAT => (Some("codec"), false),
            SD_BODY_FORMAT => (Some("assembly"), true),
            RT_FORMAT => (None, true),
            _ => continue,
        };
        let m = f
            .as_object_mut()
            .ok_or_else(|| format!("fields.json: format {key} is not an object"))?;
        let mut params = Map::new();
        if let Some(member) = member {
            let moved = m
                .remove(member)
                .ok_or_else(|| format!("fields.json: format {key} has no {member}"))?;
            params.insert(member.to_owned(), moved);
        }
        if with_copies {
            let list = copies.get(key.as_str()).cloned().unwrap_or_default();
            if list.is_empty() {
                return Err(format!("fields.json: format {key} has no copies"));
            }
            params.insert("copies".into(), list.into());
        }
        m.insert("params".into(), params.into());
    }
    Ok((formats, regions))
}

/// `enums.json`: the enums that apply to the radio or that its fields name.
fn select_enums(src: &Value, used: &BTreeSet<String>) -> Result<Value, String> {
    let enums: Vec<Value> = list(src, "enums")
        .iter()
        .filter(|e| used.contains(s(e, "key")))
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

/// `normalisation.json`: the rules of the radio that no other format of it owns, and those the code reads by name.
/// `countries` is left out.
fn select_normalisation(src: &Value, all_formats: &[String]) -> Result<Value, String> {
    if let Some(missing) = NAMED_RULES
        .iter()
        .find(|k| !list(src, "rules").iter().any(|r| s(r, "key") == **k))
    {
        return Err(format!("normalisation.json: the rule {missing} is missing"));
    }
    let rules: Vec<Value> = list(src, "rules")
        .iter()
        .filter(|r| {
            let key = s(r, "key");
            NAMED_RULES.contains(&key)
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

    fn sources() -> Vec<Value> {
        let named: Vec<Value> = NAMED_RULES
            .iter()
            .chain(&["ftx1_rt_demo", "ftx1_image_x", "other"])
            .map(|k| json!({"key": k, "params": {"ftx1_defaults": {}}}))
            .collect();
        vec![
            json!({"spec_version": "1", "formats": [{"key": "ftx1_image", "ksy": "k"}, {"key": "ftx1_adms"}, {"key": "ftx1_rt"},
                    {"key": "ftx1_sd", "codec": {"c": 1}}, {"key": "ftx1_sd_body", "assembly": {"a": 2}},
                    {"key": "ft3185_rt"}],
                "regions": [{"key": "a", "format": "ftx1_image", "record": "outer", "ksy": "k"},
                    {"key": "c", "format": "ftx1_adms"},
                    {"key": "b", "format": "ftx1_rt", "record": "other", "copy_of": "a"},
                    {"key": "ftx1_rt.image_old", "format": "ftx1_rt", "kind": "decoded"},
                    {"key": "ftx1_rt.image_new", "format": "ftx1_rt", "kind": "decoded"},
                    {"key": "other_rt", "format": "ft3185_rt", "record": "alien"},
                    {"key": "d", "format": "ftx1_sd_body", "copy_of": "a"},
                    {"key": "e", "format": "ftx1_sd_body"},
                    {"key": "f", "format": "ftx1_sd_body", "copy_of": "c"}],
                "records": [{"key": "outer", "ksy": "k"}, {"key": "inner"}, {"key": "other"}],
                "fields": [
                    {"record": "outer", "key": "x", "element": "inner", "enum": "e1", "menu": "m", "ksy": "k"},
                    {"record": "outer", "key": "y", "radios": ["FTX-1"]},
                    {"record": "outer", "key": "z", "radios": ["FT-3185"]},
                    {"record": "inner", "key": "u", "union": {"cases": [{"record": "case"}]}},
                    {"record": "other", "key": "w", "enum": "e2"}]}),
            json!({"spec_version": "1", "enums": [
                {"key": "e1", "radios": ["FTX-1"]}, {"key": "e2"}, {"key": "ftx1.home_band"}]}),
            json!({"spec_version": "1", "ranges": [{"format": "ftx1_image"}, {"format": "ftx1_adms"}, {"format": "ftx1_rt"}]}),
            json!({"spec_version": "1", "conventions": {}, "codes": [{"key": "c1"}, {"key": "c2"}], "rules": [
                {"key": "r1", "code": "c1", "formats": ["ftx1_image", "ftx1_rt"]},
                {"key": "r2", "code": "c2", "formats": ["ftx1_rt"]},
                {"key": "r3", "code": "c1", "formats": ["ftx1_adms"]}]}),
            json!({"spec_version": "1", "countries": [1], "rules": named}),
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
    fn the_selection_holds_what_the_format_needs() {
        let out = select(&sources()).unwrap();
        let by = |n: &str| out.files.iter().find(|(k, _)| *k == n).unwrap().1.clone();
        let f = by("fields.json");
        assert_eq!(
            keys(&f, "formats"),
            [
                "ftx1_image",
                "ftx1_adms",
                "ftx1_rt",
                "ftx1_sd",
                "ftx1_sd_body"
            ]
        );
        assert_eq!(
            keys(&f, "regions"),
            [
                "a",
                "c",
                "b",
                "ftx1_rt.image_old",
                "ftx1_rt.image_new",
                "d",
                "e",
                "f"
            ]
        );
        // the copy pairs of the RT document move to its params, and its image regions become `structure`
        assert_eq!(
            list(&f, "formats")[2]["params"],
            json!({"copies": [{"region": "b", "copy_of": "a"}]})
        );
        assert_eq!(list(&f, "regions")[3]["kind"], json!("structure"));
        assert_eq!(list(&f, "regions")[4]["kind"], json!("structure"));
        // the moved members: `codec`, `assembly` and the copy pairs live in `params`, `copy_of` is gone
        assert_eq!(list(&f, "formats")[3]["params"], json!({"codec": {"c": 1}}));
        assert!(list(&f, "formats")[3].get("codec").is_none());
        assert_eq!(
            list(&f, "formats")[4]["params"],
            json!({"assembly": {"a": 2}, "copies": [
                {"region": "d", "copy_of": "a"}, {"region": "f", "copy_of": "c"}]})
        );
        assert!(list(&f, "formats")[4].get("assembly").is_none());
        assert!(list(&f, "regions")
            .iter()
            .all(|r| r.get("copy_of").is_none()));
        assert_eq!(keys(&f, "records"), ["outer", "inner", "other"]);
        assert_eq!(keys(&f, "fields"), ["x", "y", "u", "w"]);
        assert_eq!(
            f["fields"][0],
            json!({"record": "outer", "key": "x", "element": "inner", "enum": "e1"})
        );
        assert_eq!(
            keys(&by("enums.json"), "enums"),
            ["e1", "e2", "ftx1.home_band"]
        );
        assert_eq!(list(&by("undecoded.json"), "ranges").len(), 3);
        let c = by("check.json");
        assert_eq!(keys(&c, "rules"), ["r1", "r2", "r3"]);
        assert_eq!(
            list(&c, "rules")[0]["formats"],
            json!(["ftx1_image", "ftx1_rt"])
        );
        assert_eq!(keys(&c, "codes"), ["c1", "c2"]);
        let n = by("normalisation.json");
        let mut want: Vec<&str> = NAMED_RULES.to_vec();
        want.push("ftx1_rt_demo");
        want.push("ftx1_image_x");
        assert_eq!(keys(&n, "rules"), want);
        assert!(n.get("countries").is_none());
        assert_eq!(out.countries, json!([1]));
        assert_eq!(by("version.json")["radios"], json!(["FTX-1"]));
    }

    /// Made-up sources with a channel record: a decoded field, a dotted one, a `zero` flag, an `unknown` field of bits
    /// (named by the table or not), a derived field, a field without `doc_key` and a field of another record.
    fn with_channel() -> Vec<Value> {
        let mut src = sources();
        src[0]["regions"].as_array_mut().unwrap().push(json!(
            {"key": "ch", "format": "ftx1_image", "record": CHANNEL_RECORD}));
        src[0]["records"]
            .as_array_mut()
            .unwrap()
            .push(json!({"key": CHANNEL_RECORD}));
        let field = |key: &str, kind: &str, doc_key: Option<&str>, ty: &str| {
            let mut f = json!({"record": CHANNEL_RECORD, "key": key, "kind": kind, "type": ty});
            if let Some(d) = doc_key {
                f["doc_key"] = d.into();
            }
            f
        };
        let mut derived = field("d", "decoded", Some("split"), "flag");
        derived["derived"] = true.into();
        let mut group = field("group", "structure", None, "record");
        group["record_ref"] = "other".into();
        src[0]["fields"].as_array_mut().unwrap().extend([
            field("freq", "decoded", Some("freq_hz"), "u32be"),
            field("digi", "decoded", Some("narrow.digi"), "flag"),
            field("pad", "zero", Some("unknown_4"), "flag"),
            field("bits", "unknown", Some("unknown_b"), "bits"),
            field("named", "unknown", Some("named_bits"), "bits"),
            field("none", "unknown", None, "bits"),
            group,
            derived,
        ]);
        let rule = src[4]["rules"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|r| r["key"] == "cross_ft3185_to_ftx1")
            .unwrap();
        rule["params"]["ftx1_defaults"] = json!({"freq_hz": 7, "narrow": {"digi": true}, "named_bits": 3, "split": false, "extra": 1});
        src
    }

    #[test]
    fn the_channel_record_fields_get_the_defaults_of_the_cross_rule() {
        let out = select(&with_channel()).unwrap();
        let fields = list(&out.files[0].1, "fields");
        let default = |key: &str| {
            fields
                .iter()
                .find(|f| s(f, "key") == key)
                .unwrap()
                .get("default")
                .cloned()
        };
        assert_eq!(default("freq"), Some(json!(7)));
        assert_eq!(default("digi"), Some(json!(true)));
        assert_eq!(default("named"), Some(json!(3)));
        // the zero of the type, for a field that the table does not name
        assert_eq!(default("pad"), Some(json!(false)));
        assert_eq!(default("bits"), Some(json!(0)));
        // no doc_key, derived, nested record, another record: no default
        for key in ["none", "d", "group", "x", "y", "u", "w"] {
            assert_eq!(default(key), None, "{key}");
        }
        let with: Vec<&str> = fields
            .iter()
            .filter(|f| f.get("default").is_some())
            .map(|f| s(f, "record"))
            .collect();
        assert!(with.iter().all(|r| *r == CHANNEL_RECORD));
        assert_eq!(with.len(), 5);
    }

    #[test]
    fn a_decoded_field_without_a_default_value_is_named() {
        let mut src = with_channel();
        let rule = src[4]["rules"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|r| r["key"] == "cross_ft3185_to_ftx1")
            .unwrap();
        rule["params"]["ftx1_defaults"]
            .as_object_mut()
            .unwrap()
            .remove("freq_hz");
        let e = select(&src).map(|_| ()).unwrap_err();
        assert!(e.contains("freq") && e.contains("ftx1_defaults"), "{e}");
        let mut no_table = with_channel();
        for r in no_table[4]["rules"].as_array_mut().unwrap() {
            r["params"] = json!({});
        }
        assert!(select(&no_table)
            .map(|_| ())
            .unwrap_err()
            .contains("ftx1_defaults"));
    }

    #[test]
    fn a_bad_input_names_the_file_or_the_rule() {
        let error = |src: &[Value]| select(src).map(|_| ()).unwrap_err();
        assert!(!error(&[]).is_empty());
        for (at, name) in SOURCES.iter().enumerate() {
            let mut bad = sources();
            bad[at] = json!([]);
            assert!(error(&bad).contains(name), "{name}");
        }
        let mut missing = sources();
        missing[0]["formats"] = json!([]);
        assert!(error(&missing).contains("ftx1_image"));
        let mut no_countries = sources();
        no_countries[4]["countries"] = json!(1);
        assert!(error(&no_countries).contains("normalisation.json"));
        for rule in NAMED_RULES {
            let mut src = sources();
            src[4]["rules"]
                .as_array_mut()
                .unwrap()
                .retain(|r| r["key"] != rule);
            assert!(error(&src).contains(rule), "{rule}");
        }
        // a moved member that the source lacks is named in the error
        let mut no_codec = sources();
        no_codec[0]["formats"][3]
            .as_object_mut()
            .unwrap()
            .remove("codec");
        assert!(error(&no_codec).contains("codec"));
        let mut no_assembly = sources();
        no_assembly[0]["formats"][4]
            .as_object_mut()
            .unwrap()
            .remove("assembly");
        assert!(error(&no_assembly).contains("assembly"));
        let mut no_copies = sources();
        for r in no_copies[0]["regions"].as_array_mut().unwrap() {
            r.as_object_mut().unwrap().remove("copy_of");
        }
        assert!(error(&no_copies).contains("copies"));
        // the RT document without copy pairs is refused, and the error names it
        let mut no_rt_copies = sources();
        no_rt_copies[0]["regions"][2]
            .as_object_mut()
            .unwrap()
            .remove("copy_of");
        let message = error(&no_rt_copies);
        assert!(
            message.contains("ftx1_rt") && message.contains("copies"),
            "{message}"
        );
        assert!(take_object(&mut json!(1), "x.json")
            .unwrap_err()
            .contains("x.json"));
    }
}
