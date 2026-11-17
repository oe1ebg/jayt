//! The JSON of `jayt --json` validates against the output schemas of `spec/schema/` (detect, check_report, diff, dump,
//! info, build_result), and an output with a required key missing is refused.
//!
//! The crate takes no JSON Schema library: [`validate`] checks the subset of draft 2020-12 that these schemas use
//! (type, enum, const, required, properties, additionalProperties, items, minimum, maximum, pattern, anyOf, oneOf,
//! allOf, `$ref`) and panics on any other keyword, so a schema that outgrows it fails loudly instead of being checked
//! too leniently. The unit tier runs on a synthetic zero image written to a temporary directory; the integration tier
//! (feature `integration`) replays the conformance fixtures.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

fn jayt(args: &[&str]) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_jayt"))
        .args(args)
        .output()
        .expect("run jayt");
    (
        o.status.code().expect("exit code"),
        String::from_utf8(o.stdout).unwrap(),
        String::from_utf8(o.stderr).unwrap(),
    )
}

fn schema_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/schema")
}

fn load(file: &str) -> Value {
    let text = std::fs::read_to_string(schema_dir().join(file)).expect("schema file");
    serde_json::from_str(&text).expect("schema JSON")
}

const KNOWN: [&str; 21] = [
    "$schema",
    "$id",
    "$defs",
    "title",
    "description",
    "doc",
    "$ref",
    "type",
    "enum",
    "const",
    "required",
    "properties",
    "additionalProperties",
    "items",
    "minimum",
    "maximum",
    "pattern",
    "anyOf",
    "oneOf",
    "allOf",
    "default",
];

fn type_of(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) if n.is_i64() || n.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn pointer<'a>(root: &'a Value, fragment: &str) -> &'a Value {
    let mut node = root;
    for part in fragment.split('/').filter(|p| !p.is_empty()) {
        node = &node[part.replace("~1", "/").replace("~0", "~")];
        assert!(!node.is_null(), "unresolved pointer #{fragment}");
    }
    node
}

/// The errors of `value` against `schema` (found in `file`); an empty list means it is valid.
fn validate(value: &Value, schema: &Value, file: &str, at: &str) -> Vec<String> {
    let s = schema.as_object().expect("a schema is an object");
    for k in s.keys() {
        assert!(
            KNOWN.contains(&k.as_str()),
            "{file}: keyword {k} is not supported by the test validator"
        );
    }
    let mut errors = Vec::new();
    if let Some(r) = s.get("$ref").and_then(Value::as_str) {
        let (name, fragment) = r.split_once('#').unwrap_or((r, ""));
        let target = if name.is_empty() { file } else { name };
        let doc = load(target);
        let resolved = pointer(&doc, fragment).clone();
        errors.extend(validate(value, &resolved, target, at));
        if !errors.is_empty() {
            return errors;
        }
    }
    if let Some(c) = s.get("const") {
        if c != value {
            errors.push(format!("{at}: not the constant {c}"));
        }
    }
    if let Some(Value::Array(options)) = s.get("enum") {
        if !options.contains(value) {
            errors.push(format!("{at}: not one of {options:?}"));
        }
    }
    if let Some(t) = s.get("type") {
        let types: Vec<&str> = match t {
            Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
            other => other.as_str().into_iter().collect(),
        };
        let got = type_of(value);
        if !types
            .iter()
            .any(|w| *w == got || (*w == "number" && got == "integer"))
        {
            errors.push(format!("{at}: is {got}, not {}", types.join(" or ")));
        }
    }
    if let (Some(p), Some(text)) = (s.get("pattern").and_then(Value::as_str), value.as_str()) {
        // the only pattern the output schemas reach is the finding code: lower-case words joined by `-`
        assert_eq!(p, "^[a-z][a-z-]*[a-z]$", "{file}: unsupported pattern");
        let ok = text.len() >= 2
            && text.starts_with(|c: char| c.is_ascii_lowercase())
            && text.ends_with(|c: char| c.is_ascii_lowercase())
            && text.chars().all(|c| c.is_ascii_lowercase() || c == '-');
        if !ok {
            errors.push(format!("{at}: does not match {p}"));
        }
    }
    if let Some(n) = value.as_f64() {
        if s.get("minimum")
            .and_then(Value::as_f64)
            .is_some_and(|m| n < m)
        {
            errors.push(format!("{at}: below the minimum"));
        }
        if s.get("maximum")
            .and_then(Value::as_f64)
            .is_some_and(|m| n > m)
        {
            errors.push(format!("{at}: above the maximum"));
        }
    }
    if let (Some(items), Value::Array(list)) = (s.get("items"), value) {
        for (i, item) in list.iter().enumerate() {
            errors.extend(validate(item, items, file, &format!("{at}[{i}]")));
        }
    }
    if let Value::Object(obj) = value {
        let props = s.get("properties").and_then(Value::as_object);
        for key in s
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !obj.contains_key(key) {
                errors.push(format!("{at}: missing required key {key}"));
            }
        }
        for (key, v) in obj {
            match (
                props.and_then(|p| p.get(key)),
                s.get("additionalProperties"),
            ) {
                (Some(p), _) => errors.extend(validate(v, p, file, &format!("{at}.{key}"))),
                (None, Some(Value::Bool(false))) => {
                    errors.push(format!("{at}: unexpected key {key}"));
                }
                (None, Some(extra @ Value::Object(_))) => {
                    errors.extend(validate(v, extra, file, &format!("{at}.{key}")));
                }
                _ => {}
            }
        }
    }
    if let Some(Value::Array(all)) = s.get("allOf") {
        for sub in all {
            errors.extend(validate(value, sub, file, at));
        }
    }
    if let Some(Value::Array(any)) = s.get("anyOf") {
        let branches: Vec<Vec<String>> = any.iter().map(|b| validate(value, b, file, at)).collect();
        if !branches.iter().any(Vec::is_empty) {
            let first: Vec<&str> = branches
                .iter()
                .filter_map(|b| b.first())
                .map(String::as_str)
                .collect();
            errors.push(format!(
                "{at}: matches none of the alternatives: {}",
                first.join(" | ")
            ));
        }
    }
    if let Some(Value::Array(one)) = s.get("oneOf") {
        let branches: Vec<Vec<String>> = one.iter().map(|b| validate(value, b, file, at)).collect();
        let hits = branches.iter().filter(|b| b.is_empty()).count();
        if hits != 1 {
            let first: Vec<&str> = branches
                .iter()
                .filter_map(|b| b.first())
                .map(String::as_str)
                .collect();
            errors.push(format!(
                "{at}: matches {hits} of the alternatives, not one: {}",
                first.join(" | ")
            ));
        }
    }
    errors
}

/// The errors of `value` against a whole schema file, or against one of its named `$defs`.
fn check_against(value: &Value, file: &str, def: Option<&str>) -> Vec<String> {
    let root = load(file);
    match def {
        None => validate(value, &root, file, "$"),
        Some(d) => validate(value, &root["$defs"][d], file, "$"),
    }
}

fn without(value: &Value, key: &str) -> Value {
    let mut v = value.clone();
    v.as_object_mut().expect("an object").remove(key);
    v
}

fn json_of(args: &[&str]) -> Value {
    let (code, out, err) = jayt(args);
    assert!(code == 0 || code == 1, "{args:?}: exit {code}: {err}");
    serde_json::from_str(out.trim()).unwrap_or_else(|e| panic!("{args:?}: {e}: {out}"))
}

/// A zero FTX-1 memory image in a fresh temporary directory (the smallest file that detects and parses).
fn zero_image(tag: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("jayt-output-schemas-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("zero.bin");
    std::fs::write(&path, vec![0u8; 129_011]).unwrap();
    path
}

#[test]
fn the_validator_refuses_a_missing_required_key_and_an_extra_key() {
    let detected = json!({"format": "ftx1_image", "layout": "new", "radio": "FTX-1", "size": 3,
        "image_state": null, "sd_kind": null, "notes": []});
    assert_eq!(
        check_against(&detected, "detect.schema.json", Some("detected")),
        Vec::<String>::new()
    );
    assert!(!check_against(&without(&detected, "size"), "detect.schema.json", None).is_empty());
    let mut extra = detected.clone();
    extra["surprise"] = json!(1);
    assert!(!check_against(&extra, "detect.schema.json", Some("detected")).is_empty());
    // the command line shape needs its `file`
    assert!(!check_against(&detected, "detect.schema.json", Some("detected_cli")).is_empty());
}

#[test]
fn the_cli_json_of_a_zero_image_validates_for_every_output_schema() {
    let path = zero_image("unit");
    let f = path.to_str().unwrap();

    let detect = json_of(&["--json", "detect", f]);
    assert_eq!(
        check_against(&detect, "detect.schema.json", None),
        Vec::<String>::new()
    );
    assert!(!check_against(
        &without(&detect, "file"),
        "detect.schema.json",
        Some("detected_cli")
    )
    .is_empty());

    let check = json_of(&["--json", "check", f]);
    assert_eq!(
        check_against(&check, "check_report.schema.json", None),
        Vec::<String>::new()
    );
    assert!(!check_against(
        &without(&check, "findings"),
        "check_report.schema.json",
        None
    )
    .is_empty());

    let info = json_of(&["--json", "info", f]);
    assert_eq!(
        check_against(&info, "info.schema.json", None),
        Vec::<String>::new()
    );
    assert!(!check_against(&without(&info, "file_size"), "info.schema.json", None).is_empty());

    let diff = json_of(&["--json", "diff", f, f]);
    assert_eq!(
        check_against(&diff, "diff.schema.json", None),
        Vec::<String>::new()
    );
    assert!(!check_against(&without(&diff, "differs"), "diff.schema.json", None).is_empty());

    let dump = json_of(&["--json", "dump", f, "ftx1_image.model_select"]);
    assert_eq!(
        check_against(&dump, "dump.schema.json", Some("region_dump")),
        Vec::<String>::new()
    );
    assert!(!check_against(
        &without(&dump, "hex"),
        "dump.schema.json",
        Some("region_dump")
    )
    .is_empty());

    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[cfg(feature = "integration")]
mod replay {
    use super::*;

    fn conformance() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance")
    }

    fn fixtures() -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::fs::read_dir(conformance().join("files"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x != "json"))
            .collect();
        v.sort();
        v
    }

    #[test]
    fn every_fixture_validates_for_detect_check_info_and_diff() {
        let all = fixtures();
        assert!(all.len() >= 40, "{}", all.len());
        for p in &all {
            let f = p.to_str().unwrap();
            let n = p.file_name().unwrap().to_string_lossy();
            for (cmd, file, def) in [
                ("detect", "detect.schema.json", "detected_cli"),
                ("check", "check_report.schema.json", "check_report_cli"),
                ("info", "info.schema.json", ""),
            ] {
                let v = json_of(&["--json", cmd, f]);
                let def = (!def.is_empty()).then_some(def);
                assert_eq!(
                    check_against(&v, file, def),
                    Vec::<String>::new(),
                    "{n} {cmd}"
                );
            }
            let d = json_of(&["--json", "diff", f, f]);
            assert_eq!(
                check_against(&d, "diff.schema.json", Some("diff_report_cli")),
                Vec::<String>::new(),
                "{n} diff"
            );
        }
    }

    #[test]
    fn dump_in_both_forms_and_import_validate() {
        let adms = conformance().join("files/synthetic_ftx1_adms_basic.FTX-1");
        let adms = if adms.exists() {
            adms
        } else {
            fixtures()
                .into_iter()
                .find(|p| {
                    p.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with("synthetic_ftx1_adms_basic.")
                })
                .expect("the synthetic ADMS-19 fixture")
        };
        let f = adms.to_str().unwrap();
        let hex = json_of(&["--json", "dump", f, "ftx1_adms.prefix"]);
        assert_eq!(
            check_against(&hex, "dump.schema.json", Some("region_dump")),
            Vec::<String>::new()
        );
        let decoded = json_of(&["--json", "dump", f, "ftx1_image.home", "--decoded"]);
        assert_eq!(
            check_against(&decoded, "dump.schema.json", Some("region_decoded")),
            Vec::<String>::new()
        );

        // import --json: the build facts of the command line (no `data`, no findings)
        let dir =
            std::env::temp_dir().join(format!("jayt-output-schemas-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let doc = dir.join("doc.json");
        let out = dir.join("out.FTX-1");
        let (code, _, err) = jayt(&["export", f, "--lossless", "-o", doc.to_str().unwrap()]);
        assert_eq!(code, 0, "{err}");
        let built = json_of(&[
            "--json",
            "import",
            doc.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
            "--force",
        ]);
        assert_eq!(
            check_against(&built, "build_result.schema.json", Some("build_result_cli")),
            Vec::<String>::new()
        );
        assert!(!check_against(
            &without(&built, "output"),
            "build_result.schema.json",
            Some("build_result_cli")
        )
        .is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
