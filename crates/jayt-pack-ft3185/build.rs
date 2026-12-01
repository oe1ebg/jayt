//! Build script of the FT-3185 pack: derives the FT-3185 subset of the shared spec dictionaries
//! (`spec/dictionary/`, which stay unchanged and keep serving every other product) and writes it, reshaped to the kit
//! schemas, into `OUT_DIR`. The pack embeds the generated files with `include_str!`.
//!
//! The subset holds the formats `ft3185_image`, `ft3185_rt` and `ft3185_wire` and what they reach: their regions, the
//! records those regions (and the records they nest) use, the fields of those records, the enums the fields name or
//! that apply to the FT-3185, the undecoded ranges, check rules and normalisation rules of those formats. The settings
//! dictionary of the FT-3185 (`menu_ft3185.json`) is pack data the kit has no schema for; it is copied as it is.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

/// The formats of the pack.
const FORMATS: [&str; 3] = ["ft3185_image", "ft3185_rt", "ft3185_wire"];
/// The radio of the pack, as the shared dictionaries name it.
const RADIO: &str = "FT-3185";
/// The dictionaries that are reshaped, with the kit schema each follows.
const REHAPED: [(&str, &str); 6] = [
    ("fields.json", "fields.schema.json"),
    ("enums.json", "enums.schema.json"),
    ("undecoded.json", "undecoded.schema.json"),
    ("check.json", "check.schema.json"),
    ("normalisation.json", "normalisation.schema.json"),
    ("version.json", "version.schema.json"),
];
/// The normalisation rules the FT-3185 formats read besides those whose key starts with `ft3185_`.
const SHARED_RULES: [&str; 2] = ["import_merge", "tx_derivation"];

fn main() {
    let dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"))
        .join("../../spec/dictionary");
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    println!("cargo:rerun-if-changed=build.rs");
    for (name, _) in REHAPED {
        println!("cargo:rerun-if-changed={}", dir.join(name).display());
    }
    println!(
        "cargo:rerun-if-changed={}",
        dir.join("menu_ft3185.json").display()
    );

    let read = |name: &str| -> Value {
        let text = fs::read_to_string(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"))
    };
    let fields = read("fields.json");
    let enums = read("enums.json");
    let check = read("check.json");
    let norm = read("normalisation.json");
    let undecoded = read("undecoded.json");
    let version = read("version.json");

    let (fields_out, used_enums) = derive_fields(&fields);
    let model_code = model_code(&check);
    let record_keys: BTreeSet<String> = list(&fields_out, "records")
        .iter()
        .map(|r| s(r, "key").to_owned())
        .collect();
    let outputs = [
        ("fields.json", fields_out),
        ("enums.json", derive_enums(&enums, &used_enums)),
        ("undecoded.json", derive_undecoded(&undecoded)),
        ("check.json", derive_check(&check, &record_keys)),
        ("normalisation.json", derive_normalisation(&norm)),
        ("version.json", derive_version(&version, &model_code)),
    ];
    for ((name, mut v), (_, schema)) in outputs.into_iter().zip(REHAPED) {
        let obj = v.as_object_mut().expect("a dictionary is an object");
        obj.remove("$schema");
        obj.insert(
            "schema_version".into(),
            rigpack_spec::schema::schema_version(schema)
                .unwrap_or_else(|e| panic!("{schema}: {e}"))
                .into(),
        );
        write(&out, name, &v);
    }
    fs::copy(dir.join("menu_ft3185.json"), out.join("menu_ft3185.json"))
        .expect("copy menu_ft3185.json");
}

fn write(out: &Path, name: &str, v: &Value) {
    let text = serde_json::to_string_pretty(v).expect("serialise");
    fs::write(out.join(name), text).unwrap_or_else(|e| panic!("{name}: {e}"));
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

/// The model code of the radio image, from the check rule that names it.
fn model_code(check: &Value) -> String {
    list(check, "rules")
        .iter()
        .find(|r| s(r, "key") == "ft3185_image_model_code")
        .and_then(|r| r.pointer("/params/model_code"))
        .and_then(Value::as_str)
        .expect("check.json: rule ft3185_image_model_code has no params.model_code")
        .to_owned()
}

/// `fields.json`: the formats, regions, records and fields of the pack; the enums the fields name.
fn derive_fields(src: &Value) -> (Value, BTreeSet<String>) {
    let regions: Vec<Value> = list(src, "regions")
        .iter()
        .filter(|r| is_ours(s(r, "format")))
        .cloned()
        .collect();
    // the records of the regions, and the records those nest (a sub-record or a union case)
    let mut records: BTreeSet<String> = regions
        .iter()
        .filter_map(|r| r.get("record").and_then(Value::as_str).map(str::to_owned))
        .collect();
    // the frame table of a format (`wire`, later `params`) names the record of each frame
    for f in list(src, "formats").iter().filter(|f| is_ours(s(f, "key"))) {
        named_records(f.get("wire").unwrap_or(&Value::Null), &mut records);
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
        .map(|f| {
            let mut f = f.clone();
            let m = f.as_object_mut().expect("format");
            // the frame table of the clone stream is the kit's free-form `params` of a format
            if let Some(w) = m.remove("wire") {
                m.insert("params".into(), w);
            }
            f
        })
        .collect();
    let fields: Vec<Value> = list(src, "fields")
        .iter()
        .filter(|f| records.contains(s(f, "record")))
        .filter(|f| {
            // a field that names radios applies to ours or it does not belong in the subset
            f.get("radios")
                .and_then(Value::as_array)
                .is_none_or(|r| r.iter().any(|x| x == RADIO))
        })
        .map(|f| {
            let mut f = f.clone();
            f.as_object_mut().expect("field").remove("radios");
            f
        })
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
    // KIT FINDING K1: the kit refuses a `copy_of` that names a region of another format (an RT file region that copies
    // a block of the image it embeds); the key is left out of the pack's spec, the relation stays in the shared one
    let own_format: Vec<(String, String)> = regions
        .iter()
        .map(|r| (s(r, "key").to_owned(), s(r, "format").to_owned()))
        .collect();
    for r in out["regions"].as_array_mut().expect("regions") {
        let foreign = r.get("copy_of").and_then(Value::as_str).is_some_and(|c| {
            own_format
                .iter()
                .find(|(k, _)| k == c)
                .is_none_or(|(_, f)| f != s(r, "format"))
        });
        if foreign {
            r.as_object_mut().expect("region").remove("copy_of");
        }
    }
    // the Kaitai Struct link of an item is jayt's own key; the kit schema has no such key
    for table in ["formats", "regions", "records", "fields"] {
        for item in out[table].as_array_mut().expect("table") {
            item.as_object_mut().expect("item").remove("ksy");
        }
    }
    (out, enums)
}

/// The values of every `record` key below `v`.
fn named_records(v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                match (k.as_str(), x) {
                    ("record", Value::String(r)) => {
                        out.insert(r.clone());
                    }
                    _ => named_records(x, out),
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|x| named_records(x, out)),
        _ => {}
    }
}

/// `enums.json`: the enums that apply to the FT-3185 or that its fields name. The kit calls the radios of an enum
/// `models`.
fn derive_enums(src: &Value, used: &BTreeSet<String>) -> Value {
    let enums: Vec<Value> = list(src, "enums")
        .iter()
        .filter(|e| used.contains(s(e, "key")) || list(e, "radios").iter().any(|r| r == RADIO))
        .map(|e| {
            let mut e = e.clone();
            let m = e.as_object_mut().expect("enum");
            if let Some(r) = m.remove("radios") {
                let ours: Vec<Value> = r
                    .as_array()
                    .map_or(&[][..], Vec::as_slice)
                    .iter()
                    .filter(|x| *x == RADIO)
                    .cloned()
                    .collect();
                m.insert("models".into(), ours.into());
            }
            e
        })
        .collect();
    json!({"spec_version": src["spec_version"], "enums": enums})
}

/// `undecoded.json`: the ranges of the pack's formats.
fn derive_undecoded(src: &Value) -> Value {
    let ranges: Vec<Value> = list(src, "ranges")
        .iter()
        .filter(|r| is_ours(s(r, "format")))
        .cloned()
        .collect();
    json!({"spec_version": src["spec_version"], "ranges": ranges})
}

/// `check.json`: the rules that apply to the pack's formats (their `formats` list cut to ours) and the codes they use.
fn derive_check(src: &Value, records: &BTreeSet<String>) -> Value {
    let rules: Vec<Value> = list(src, "rules")
        .iter()
        .filter(|r| {
            list(r, "formats")
                .iter()
                .any(|f| is_ours(f.as_str().unwrap_or_default()))
        })
        .map(|r| {
            let mut r = r.clone();
            let ours: Vec<Value> = list(&r, "formats")
                .iter()
                .filter(|f| is_ours(f.as_str().unwrap_or_default()))
                .cloned()
                .collect();
            r["formats"] = ours.into();
            // a parameter list of placeholder records keeps the records the subset holds
            if let Some(Value::Array(p)) = r.pointer_mut("/params/placeholder_records") {
                p.retain(|x| records.contains(s(x, "record")));
            }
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
    out.insert("conventions".into(), src["conventions"].clone());
    out.insert("codes".into(), codes.into());
    out.insert("rules".into(), rules.into());
    Value::Object(out)
}

/// `normalisation.json`: the rules of the pack's formats. A parameter that is a table keyed by format keeps only the
/// pack's formats; the transmit derivation keeps its FT-3185 part. The country tables belong to the FTX-1.
fn derive_normalisation(src: &Value) -> Value {
    let rules: Vec<Value> = list(src, "rules")
        .iter()
        .filter(|r| s(r, "key").starts_with("ft3185_") || SHARED_RULES.contains(&s(r, "key")))
        .map(|r| {
            let mut r = r.clone();
            let key = s(&r, "key").to_owned();
            if let Some(Value::Object(p)) = r.get_mut("params") {
                if key == "tx_derivation" {
                    p.retain(|k, _| k == "ft3185");
                } else {
                    for v in p.values_mut() {
                        cut_to_ours(v);
                    }
                }
            }
            r
        })
        .collect();
    json!({"spec_version": src["spec_version"], "rules": rules})
}

/// A table keyed by format keys keeps the pack's formats; a list of items that name `formats` keeps the items of the
/// pack's formats, with the list cut to them.
fn cut_to_ours(v: &mut Value) {
    match v {
        Value::Object(m) if m.keys().any(|k| k.starts_with("ftx1_") || is_ours(k)) => {
            m.retain(|k, _| is_ours(k));
        }
        Value::Array(items) => {
            items.retain_mut(|i| {
                let Some(f) = i.get("formats").and_then(Value::as_array) else {
                    return true;
                };
                let ours: Vec<Value> = f
                    .iter()
                    .filter(|x| is_ours(x.as_str().unwrap_or_default()))
                    .cloned()
                    .collect();
                i["formats"] = ours.clone().into();
                !ours.is_empty()
            });
        }
        _ => {}
    }
}

/// `version.json` of the kit: the radio and the model list (the one model code the check rule names).
fn derive_version(src: &Value, model_code: &str) -> Value {
    json!({
        "spec_version": src["spec_version"],
        "date": src["date"],
        "radios": [RADIO],
        "models": [{"code": model_code, "name": RADIO, "verified": true}],
    })
}
