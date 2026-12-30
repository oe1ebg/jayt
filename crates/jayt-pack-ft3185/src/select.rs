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
//! - `tables` keeps the tables whose record the selection holds, unchanged (the tables of the other radio name a record
//!   of that radio);
//! - `radios` is left out of fields and enums;
//! - `countries` is left out of the normalisation file;
//! - each `formats` list keeps only the formats of [`FORMATS`];
//! - `radios` in `version.json` names the FT-3185 only;
//! - the object `wire` of a format entry moves, whole and unchanged, to `params.wire` (the kit's format entry has no
//!   `wire` member); the records that its frame table names belong to the selection;
//! - the set-mode copy of `ft3185_rt` (a `copy_of` region that is larger than its original) is split: it keeps its key,
//!   offset and record with the size of the original and without `copy_of`, and one own region follows for each image
//!   region after the original, with its size and record, until the block is covered;
//! - the other stored copies of `ft3185_rt` lose `copy_of` (the kit refuses it when the layout names differ; the pack
//!   reads and writes both copies itself);
//! - the embedded image region has kind `structure` (the kit's loader finds the embedded part by it).

use std::collections::BTreeSet;

use serde_json::{json, Map, Value};

/// The formats of the pack.
pub const FORMATS: [&str; 3] = ["ft3185_image", "ft3185_rt", "ft3185_wire"];
/// The format that embeds the image and holds stored copies of parts of it.
const CONTAINER: &str = "ft3185_rt";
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
const SHARED_RULES: [&str; 4] = [
    "import_merge",
    "tx_derivation",
    "template_free",
    "cross_ftx1_to_ft3185",
];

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

fn number(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}

/// The regions of the pack's formats, with the shape changes of the container (see the module docs).
fn reshape_regions(src: &Value) -> Result<Vec<Value>, String> {
    let all = list(src, "regions");
    let embeds = list(src, "formats")
        .iter()
        .find(|f| s(f, "key") == CONTAINER)
        .map(|f| s(f, "embeds"))
        .unwrap_or_default();
    let mut out = Vec::new();
    for r in all.iter().filter(|r| is_ours(s(r, "format"))) {
        let mut r = r.clone();
        if s(&r, "format") != CONTAINER {
            out.push(r);
            continue;
        }
        let original = r
            .get("copy_of")
            .and_then(Value::as_str)
            .and_then(|k| all.iter().find(|o| s(o, "key") == k));
        let image_size = list(src, "formats")
            .iter()
            .find(|f| s(f, "key") == embeds)
            .and_then(|f| f.pointer("/layouts/0/size"))
            .and_then(Value::as_u64);
        if let Some(m) = r.as_object_mut() {
            if m.get("record").is_none() && image_size == m.get("size").and_then(Value::as_u64) {
                m.insert("kind".into(), "structure".into());
            }
            m.remove("copy_of");
        }
        match original {
            Some(o) if number(o, "size") < number(&r, "size") => out.extend(split(all, &r, o)?),
            _ => out.push(r),
        }
    }
    Ok(out)
}

/// The block `copy` as one region per image region from `original` on, with their sizes and records. The first keeps
/// the key of the copy. An error when the image regions do not cover the block exactly.
fn split(all: &[Value], copy: &Value, original: &Value) -> Result<Vec<Value>, String> {
    let (key, size) = (s(copy, "key"), number(copy, "size"));
    let uncovered = || format!("fields.json: the image regions do not cover the region {key}");
    let mut out = Vec::new();
    let (mut done, mut at) = (0, number(original, "offset"));
    while done < size {
        let part = all
            .iter()
            .find(|r| s(r, "format") == s(original, "format") && number(r, "offset") == at)
            .ok_or_else(uncovered)?;
        let n = number(part, "size");
        if n == 0 || done + n > size {
            return Err(uncovered());
        }
        let mut new = copy.clone();
        let m = new
            .as_object_mut()
            .ok_or_else(|| format!("fields.json: the region {key} is not an object"))?;
        m.insert("offset".into(), (number(copy, "offset") + done).into());
        m.insert("size".into(), n.into());
        if done > 0 {
            let suffix = s(part, "key")
                .strip_prefix(s(original, "key"))
                .ok_or_else(uncovered)?;
            m.insert("key".into(), format!("{key}{suffix}").into());
            for k in ["name", "record"] {
                match part.get(k) {
                    Some(v) => m.insert(k.into(), v.clone()),
                    None => m.remove(k),
                };
            }
            m.remove("doc_name");
        }
        out.push(new);
        done += n;
        at += n;
    }
    Ok(out)
}

/// The format entries of the pack, with `wire` moved to `params.wire`.
fn reshape_formats(src: &Value) -> Result<Vec<Value>, String> {
    list(src, "formats")
        .iter()
        .filter(|f| is_ours(s(f, "key")))
        .cloned()
        .map(|mut f| {
            let key = s(&f, "key").to_owned();
            let bad = |what: &str| format!("fields.json: format {key}: {what}");
            if f.pointer("/params/wire").is_some() {
                return Err(bad("`params.wire` is already there"));
            }
            let Some(m) = f.as_object_mut() else {
                return Ok(f);
            };
            if let Some(wire) = m.remove("wire") {
                if !wire.is_object() {
                    return Err(bad("`wire` is not an object"));
                }
                m.entry("params")
                    .or_insert_with(|| json!({}))
                    .as_object_mut()
                    .ok_or_else(|| bad("`params` is not an object"))?
                    .insert("wire".into(), wire);
            }
            Ok(f)
        })
        .collect()
}

/// `fields.json`: the formats, regions, records and fields of the pack; with the enums its fields name.
fn select_fields(src: &Value) -> Result<(Value, BTreeSet<String>), String> {
    let regions = reshape_regions(src)?;
    // the records of the regions, and the records those nest (a sub-record, an element or a union case)
    let mut records: BTreeSet<String> = regions
        .iter()
        .filter_map(|r| r.get("record").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let formats = reshape_formats(src)?;
    for f in &formats {
        for frame in f
            .pointer("/params/wire/frames")
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice)
        {
            if let Some(r) = frame.get("record").and_then(Value::as_str) {
                records.insert(r.to_owned());
            }
        }
    }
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
        "tables": list(src, "tables").iter()
            .filter(|t| records.contains(s(t, "record"))).cloned().collect::<Vec<_>>(),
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
                {"key": "ft3185_image", "ksy": "k"}, {"key": "ft3185_rt", "embeds": "ft3185_image"},
                {"key": "ft3185_wire", "wire": {"frames": [{"record": "framed"}, {"key": "x"}]}},
                {"key": "ft3185_demo"}],
                "regions": [region("a", "ft3185_image", Some("outer")), region("b", "ft3185_demo", Some("other"))],
                "records": [{"key": "outer", "ksy": "k"}, {"key": "inner"}, {"key": "other"}, {"key": "framed"}],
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
            json!({"spec_version": "1", "ranges": [{"format": "ft3185_image"}, {"format": "ft3185_demo"}]}),
            json!({"spec_version": "1", "conventions": {}, "codes": [{"key": "c1"}, {"key": "c2"}], "rules": [
                {"key": "r1", "code": "c1", "formats": ["ft3185_image", "ft3185_demo"]},
                {"key": "r2", "code": "c2", "formats": ["ft3185_demo"]}]}),
            json!({"spec_version": "1", "countries": [1], "rules": [
                {"key": "ft3185_undecoded_listing"}, {"key": "ft3185_demo_frames"},
                {"key": "ft3185_wire_frames"}, {"key": "ft3185_rt_header"}, {"key": "ft3185_image_x"},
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
        assert_eq!(
            keys(&f, "formats"),
            ["ft3185_image", "ft3185_rt", "ft3185_wire"]
        );
        assert_eq!(keys(&f, "regions"), ["a"]);
        assert_eq!(
            keys(&f, "records"),
            ["outer", "inner", "framed"].map(String::from)[..]
        );
        let fields: Vec<_> = list(&f, "fields").iter().map(|x| s(x, "key")).collect();
        assert_eq!(fields, ["x", "y", "u", "v"]);
        assert_eq!(keys(&by("enums.json"), "enums"), ["e1"]);
        assert_eq!(list(&by("undecoded.json"), "ranges").len(), 1);
        let c = by("check.json");
        assert_eq!(keys(&c, "rules"), ["r1"]);
        assert_eq!(list(&c, "rules")[0]["formats"], json!(["ft3185_image"]));
        assert_eq!(keys(&c, "codes"), ["c1"]);
        let n = by("normalisation.json");
        assert_eq!(
            keys(&n, "rules"),
            [
                "ft3185_undecoded_listing",
                "ft3185_wire_frames",
                "ft3185_rt_header",
                "ft3185_image_x",
                "tx_derivation"
            ]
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

    fn copies(tail: u64) -> Vec<Value> {
        let part = |key: &str, offset: u64, size: u64| {
            json!({"key": key, "format": "ft3185_image", "offset": offset, "size": size, "name": key,
                "kind": "decoded"})
        };
        let mut src = sources();
        let mut tail_part = part("ft3185_image.block_tail", 3, tail);
        tail_part["record"] = "tail".into();
        src[0]["formats"][0]["layouts"] = json!([{"size": 40}]);
        src[0]["regions"] = json!([
            part("ft3185_image.block", 0, 3),
            tail_part,
            {"key": "ft3185_rt.copy", "format": "ft3185_rt", "offset": 100, "size": 10, "record": "r",
                "kind": "decoded", "doc_name": "rs:Block", "copy_of": "ft3185_image.block"},
            {"key": "ft3185_rt.same", "format": "ft3185_rt", "offset": 110, "size": 3, "kind": "decoded",
                "copy_of": "ft3185_image.block"},
            {"key": "ft3185_rt.image", "format": "ft3185_rt", "offset": 113, "size": 40, "kind": "decoded"},
        ]);
        src
    }

    #[test]
    fn a_larger_copy_is_split_by_the_image_regions() {
        let out = select(&copies(7)).unwrap();
        let regions = list(&out[0].1, "regions");
        let got: Vec<_> = regions
            .iter()
            .filter(|r| s(r, "format") == "ft3185_rt")
            .map(|r| {
                (
                    s(r, "key"),
                    number(r, "offset"),
                    number(r, "size"),
                    s(r, "record"),
                    s(r, "kind"),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                ("ft3185_rt.copy", 100, 3, "r", "decoded"),
                ("ft3185_rt.copy_tail", 103, 7, "tail", "decoded"),
                ("ft3185_rt.same", 110, 3, "", "decoded"),
                ("ft3185_rt.image", 113, 40, "", "structure"),
            ]
        );
        assert!(regions.iter().all(|r| r.get("copy_of").is_none()));
    }

    #[test]
    fn image_regions_that_do_not_cover_a_copy_are_an_error() {
        // too short (a gap follows) and too long
        for tail in [4, 8, 0] {
            let e = select(&copies(tail)).unwrap_err();
            assert!(e.contains("ft3185_rt.copy"), "{e}");
        }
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
    fn the_wire_facts_move_to_params_unchanged() {
        let src = sources();
        let out = select(&src).unwrap();
        let formats = list(&out[0].1, "formats");
        let wire = formats
            .iter()
            .find(|f| s(f, "key") == "ft3185_wire")
            .unwrap();
        assert!(wire.get("wire").is_none());
        assert_eq!(wire["params"]["wire"], src[0]["formats"][2]["wire"]);
        assert!(formats
            .iter()
            .filter(|f| s(f, "key") != "ft3185_wire")
            .all(|f| f.get("params").is_none()));
    }

    #[test]
    fn a_wire_object_that_cannot_move_names_the_format() {
        for (member, value) in [
            ("wire", json!(1)),
            ("params", json!({"wire": {}})),
            ("params", json!(3)),
        ] {
            let mut src = sources();
            src[0]["formats"][2][member] = value;
            let e = select(&src).unwrap_err();
            assert!(e.contains("format ft3185_wire"), "{e}");
        }
    }

    #[test]
    fn a_rule_of_another_format_is_not_ours() {
        let all = ["ft3185_image", "ft3185_rt", "ft3185_wire", "ft3185_demo"].map(str::to_owned);
        assert!(of_other_format("ft3185_demo_frames", &all));
        assert!(!of_other_format("ft3185_rt_header", &all));
        assert!(!of_other_format("ft3185_image_x", &all));
        assert!(!of_other_format("ft3185_undecoded_listing", &all));
    }
}
