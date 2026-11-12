//! The spec, embedded (ADR 0013). Nothing in the core carries a second copy of a table: the dictionaries and the
//! schema are `include_str!`ed from `spec/` and parsed once. Unknown keys are tolerated (no `deny_unknown_fields`)
//! so that additions to the spec do not break the build; parts the walker does not need yet stay `serde_json::Value`.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::Deserialize;
use serde_json::Value;

use crate::error::{Error, Result};

/// Every file of `spec/dictionary/`, embedded. A unit test fails when the directory holds a file that is not listed.
pub const DICTIONARY_FILES: &[(&str, &str)] = &[
    (
        "binding_api.json",
        include_str!("../../../spec/dictionary/binding_api.json"),
    ),
    (
        "check.json",
        include_str!("../../../spec/dictionary/check.json"),
    ),
    (
        "enums.json",
        include_str!("../../../spec/dictionary/enums.json"),
    ),
    (
        "fields.json",
        include_str!("../../../spec/dictionary/fields.json"),
    ),
    (
        "menu_ft3185.json",
        include_str!("../../../spec/dictionary/menu_ft3185.json"),
    ),
    (
        "menu_ftx1.json",
        include_str!("../../../spec/dictionary/menu_ftx1.json"),
    ),
    (
        "normalisation.json",
        include_str!("../../../spec/dictionary/normalisation.json"),
    ),
    (
        "protocol_ft3185.json",
        include_str!("../../../spec/dictionary/protocol_ft3185.json"),
    ),
    (
        "protocol_ftx1.json",
        include_str!("../../../spec/dictionary/protocol_ftx1.json"),
    ),
    (
        "undecoded.json",
        include_str!("../../../spec/dictionary/undecoded.json"),
    ),
    (
        "version.json",
        include_str!("../../../spec/dictionary/version.json"),
    ),
];

/// The JSON Schema of the radio document (large; parsed on first use only).
pub const RADIO_SCHEMA: &str = include_str!("../../../spec/schema/radio.schema.json");

fn embedded(name: &str) -> &'static str {
    DICTIONARY_FILES
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, s)| *s)
        .unwrap_or("null")
}

// ---------------------------------------------------------------------------------------------- fields.json

/// One layout of a format: its name and size (a minimum when `variable`).
#[derive(Debug, Clone, Deserialize)]
pub struct Layout {
    pub name: String,
    pub size: usize,
    #[serde(default)]
    pub variable: bool,
}

fn yes() -> bool {
    true
}

/// An entry of `formats`.
#[derive(Debug, Clone, Deserialize)]
pub struct Format {
    pub key: String,
    pub name: String,
    /// False for a format that is never a file of its own (decoded body, wire frames).
    #[serde(default = "yes")]
    pub file: bool,
    pub radio: String,
    #[serde(default)]
    pub embeds: Option<String>,
    pub layouts: Vec<Layout>,
    /// `ftx1_sd`: banner, obfuscation, checksum and kinds.
    #[serde(default)]
    pub codec: Value,
    /// `ft3185_wire`, `cat_block_frame`: frames, checksum, address, assembly.
    #[serde(default)]
    pub wire: Value,
    /// `ftx1_sd_body`: how a body is assembled from an image.
    #[serde(default)]
    pub assembly: Value,
    /// `ft3185_wire`: the content tests of detection (`rules`).
    #[serde(default)]
    pub detect: Option<Value>,
}

impl Format {
    pub fn layout(&self, name: &str) -> Option<&Layout> {
        self.layouts.iter().find(|l| l.name == name)
    }
}

/// An entry of `regions`: a part of a file, in a gap-free tiling.
#[derive(Debug, Clone, Deserialize)]
pub struct Region {
    pub key: String,
    pub format: String,
    pub layouts: Vec<String>,
    pub offset: usize,
    pub size: usize,
    /// `structure`, `decoded`, `unused`, `zero` or `unknown`.
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub record: Option<String>,
    #[serde(default)]
    pub count: Option<usize>,
    #[serde(default)]
    pub parent: Option<String>,
    #[serde(default)]
    pub copy_of: Option<String>,
    #[serde(default)]
    pub raw_in: Vec<String>,
    #[serde(default)]
    pub size_rule: Option<String>,
    /// Name of the `unknown_hex` entries that list the undecoded bytes of this region.
    #[serde(default)]
    pub doc_name: Option<String>,
    /// The program's own name of the block (`unknown_hex` names of RT documents are derived from it).
    #[serde(default)]
    pub vendor_name: Option<String>,
}

/// An entry of `records`: a fixed or variable structure made of fields.
#[derive(Debug, Clone, Deserialize)]
pub struct Record {
    pub key: String,
    pub name: String,
    pub size: usize,
    #[serde(default)]
    pub byte_order: Option<String>,
    #[serde(default)]
    pub variable: bool,
}

/// An entry of `fields`: a value at an offset (and optionally a bit mask) of a record.
#[derive(Debug, Clone, Deserialize)]
pub struct Field {
    pub key: String,
    pub record: String,
    pub offset: usize,
    pub size: usize,
    #[serde(default)]
    pub mask: Option<String>,
    #[serde(rename = "type")]
    pub ty: String,
    pub kind: String,
    #[serde(default)]
    pub doc_key: Option<String>,
    #[serde(default)]
    pub element: Option<String>,
    #[serde(default, rename = "enum")]
    pub enum_key: Option<String>,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub scale: Option<i64>,
    #[serde(default)]
    pub range: Option<Value>,
    #[serde(default)]
    pub chars: Option<usize>,
    #[serde(default)]
    pub padding: Option<String>,
    #[serde(default)]
    pub count: Option<usize>,
    #[serde(default)]
    pub bit_order: Option<String>,
    #[serde(default)]
    pub derived: bool,
    /// Fields that share a `doc_key` are parts of one value: this is the part's position, `doc_join` the separator.
    #[serde(default)]
    pub doc_part: Option<usize>,
    #[serde(default)]
    pub doc_join: Option<String>,
    /// Menu cross-reference: a string or a list of strings; kept raw.
    #[serde(default)]
    pub menu: Value,
    /// Name of the field in other programs (`{"rtsystems": "..."}`), kept raw.
    #[serde(default)]
    pub vendor_names: Value,
}

#[derive(Debug, Deserialize)]
struct FieldsFile {
    spec_version: String,
    formats: Vec<Format>,
    regions: Vec<Region>,
    records: Vec<Record>,
    fields: Vec<Field>,
}

// ---------------------------------------------------------------------------------------------- enums.json

#[derive(Debug, Clone, Deserialize)]
pub struct EnumValue {
    pub value: i64,
    pub name: String,
    #[serde(default)]
    pub number: Option<f64>,
    #[serde(default)]
    pub display: Value,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Enum {
    pub key: String,
    pub name: String,
    pub radios: Vec<String>,
    #[serde(default)]
    pub unit: Option<String>,
    pub values: Vec<EnumValue>,
    /// Valid stored codes without a name (the document shows the number).
    #[serde(default)]
    pub raw_values: Vec<i64>,
}

#[derive(Debug, Deserialize)]
struct EnumsFile {
    enums: Vec<Enum>,
}

// ---------------------------------------------------------------------------------------------- undecoded.json

/// A range that the spec knows is not (or not completely) decoded.
#[derive(Debug, Clone, Deserialize)]
pub struct UndecodedRange {
    pub key: String,
    pub format: String,
    pub layouts: Vec<String>,
    pub kind: String,
    #[serde(default)]
    pub regions: Vec<String>,
    #[serde(default)]
    pub offset: Option<usize>,
    #[serde(default)]
    pub size: Option<usize>,
    #[serde(default)]
    pub field: Option<String>,
    /// Hex strings of whole-range contents that are known and finding-free.
    #[serde(default)]
    pub values_seen: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct UndecodedFile {
    ranges: Vec<UndecodedRange>,
}

// ---------------------------------------------------------------------------------------------- check.json

/// A finding code of `check.json`.
#[derive(Debug, Clone, Deserialize)]
pub struct CheckCode {
    pub key: String,
    pub severities: Vec<String>,
    pub summary: String,
}

/// A check rule of `check.json`; `params` stays raw (each rule reads its own).
#[derive(Debug, Clone, Deserialize)]
pub struct CheckRule {
    pub key: String,
    pub code: String,
    pub severity: String,
    pub formats: Vec<String>,
    /// `file` or `document`.
    pub input: String,
    #[serde(default)]
    pub fatal: bool,
    #[serde(default)]
    pub params: Value,
}

#[derive(Debug, Deserialize)]
struct CheckFile {
    codes: Vec<CheckCode>,
    rules: Vec<CheckRule>,
}

// ---------------------------------------------------------------------------------------------- the whole spec

/// The parsed spec. Obtain it with [`spec()`].
#[derive(Debug)]
pub struct Spec {
    pub version: String,
    pub formats: Vec<Format>,
    pub regions: Vec<Region>,
    pub records: Vec<Record>,
    pub fields: Vec<Field>,
    pub enums: Vec<Enum>,
    pub undecoded: Vec<UndecodedRange>,
    pub check_codes: Vec<CheckCode>,
    pub check_rules: Vec<CheckRule>,
    /// `normalisation.json` `rules` and `countries`, raw until the normalise module needs more.
    pub normalisation: Value,
    pub menu_ftx1: Value,
    pub menu_ft3185: Value,
    pub protocol_ftx1: Value,
    pub protocol_ft3185: Value,
    format_ix: HashMap<String, usize>,
    region_ix: HashMap<String, usize>,
    record_ix: HashMap<String, usize>,
    enum_ix: HashMap<String, usize>,
    rule_ix: HashMap<String, usize>,
}

fn parse<'a, T: Deserialize<'a>>(name: &str) -> Result<T> {
    serde_json::from_str(embedded(name)).map_err(|e| Error::Spec(format!("{name}: {e}")))
}

fn index<T>(items: &[T], key: impl Fn(&T) -> &str) -> HashMap<String, usize> {
    items
        .iter()
        .enumerate()
        .map(|(i, x)| (key(x).to_owned(), i))
        .collect()
}

impl Spec {
    fn load() -> Result<Spec> {
        let f: FieldsFile = parse("fields.json")?;
        let e: EnumsFile = parse("enums.json")?;
        let u: UndecodedFile = parse("undecoded.json")?;
        let c: CheckFile = parse("check.json")?;
        let version: Value = parse("version.json")?;
        let declared = version
            .get("spec_version")
            .and_then(Value::as_str)
            .unwrap_or("");
        if declared != f.spec_version {
            return Err(Error::Spec(format!(
                "version.json says {declared}, fields.json says {}",
                f.spec_version
            )));
        }
        Ok(Spec {
            version: f.spec_version,
            format_ix: index(&f.formats, |x| &x.key),
            region_ix: index(&f.regions, |x| &x.key),
            record_ix: index(&f.records, |x| &x.key),
            enum_ix: index(&e.enums, |x| &x.key),
            rule_ix: index(&c.rules, |x| &x.key),
            formats: f.formats,
            regions: f.regions,
            records: f.records,
            fields: f.fields,
            enums: e.enums,
            undecoded: u.ranges,
            check_codes: c.codes,
            check_rules: c.rules,
            normalisation: parse("normalisation.json")?,
            menu_ftx1: parse("menu_ftx1.json")?,
            menu_ft3185: parse("menu_ft3185.json")?,
            protocol_ftx1: parse("protocol_ftx1.json")?,
            protocol_ft3185: parse("protocol_ft3185.json")?,
        })
    }

    pub fn format(&self, key: &str) -> Option<&Format> {
        self.format_ix.get(key).map(|&i| &self.formats[i])
    }

    pub fn region(&self, key: &str) -> Option<&Region> {
        self.region_ix.get(key).map(|&i| &self.regions[i])
    }

    pub fn record(&self, key: &str) -> Option<&Record> {
        self.record_ix.get(key).map(|&i| &self.records[i])
    }

    pub fn enumeration(&self, key: &str) -> Option<&Enum> {
        self.enum_ix.get(key).map(|&i| &self.enums[i])
    }

    pub fn check_rule(&self, key: &str) -> Option<&CheckRule> {
        self.rule_ix.get(key).map(|&i| &self.check_rules[i])
    }

    /// Regions of `format` valid in `layout`, in file order.
    pub fn regions_of<'a>(
        &'a self,
        format: &'a str,
        layout: &'a str,
    ) -> impl Iterator<Item = &'a Region> {
        self.regions
            .iter()
            .filter(move |r| r.format == format && r.layouts.iter().any(|l| l == layout))
    }

    /// Fields of a record, in record order.
    pub fn fields_of<'a>(&'a self, record: &'a str) -> impl Iterator<Item = &'a Field> {
        self.fields.iter().filter(move |f| f.record == record)
    }

    /// The operator hints (what the person at the radio does) of a protocol sequence: the `text` of every entry of the
    /// protocol's `operator_hints` that the sequence names, in the sequence's order. `radio` is `ftx1` or `ft3185`;
    /// empty when the radio, the sequence or its hints are not there.
    pub fn operator_hints(&self, radio: &str, sequence: &str) -> Vec<&str> {
        let protocol = match radio {
            "ftx1" => &self.protocol_ftx1,
            "ft3185" => &self.protocol_ft3185,
            _ => return Vec::new(),
        };
        let named = protocol
            .get("sequences")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|q| q.get("key").and_then(Value::as_str) == Some(sequence))
            .and_then(|q| q.get("operator_hints"))
            .and_then(Value::as_array);
        let defined = protocol.get("operator_hints").and_then(Value::as_array);
        named
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter_map(|key| {
                defined?
                    .iter()
                    .find(|h| h.get("key").and_then(Value::as_str) == Some(key))?
                    .get("text")?
                    .as_str()
            })
            .collect()
    }

    /// A rule of `normalisation.json` by key.
    pub fn normalisation_rule(&self, key: &str) -> Option<&Value> {
        self.normalisation
            .get("rules")?
            .as_array()?
            .iter()
            .find(|r| r.get("key").and_then(Value::as_str) == Some(key))
    }

    /// All rules of `normalisation.json` whose `rule` kind is `kind`.
    pub fn normalisation_rules_of_kind<'a>(
        &'a self,
        kind: &'a str,
    ) -> impl Iterator<Item = &'a Value> {
        self.normalisation
            .get("rules")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(move |r| r.get("rule").and_then(Value::as_str) == Some(kind))
    }
}

/// The parsed spec (parsed once, on first use).
pub fn spec() -> Result<&'static Spec> {
    static SPEC: OnceLock<std::result::Result<Spec, String>> = OnceLock::new();
    SPEC.get_or_init(|| Spec::load().map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| Error::Spec(e.clone()))
}

/// One dictionary file of `spec/dictionary/` as JSON (parsed once per file, on first use); `name` is the file name,
/// for example `enums.json`.
pub fn dictionary(name: &str) -> Result<&'static Value> {
    static PARSED: OnceLock<Vec<std::result::Result<Value, String>>> = OnceLock::new();
    let all = PARSED.get_or_init(|| {
        DICTIONARY_FILES
            .iter()
            .map(|(n, text)| serde_json::from_str(text).map_err(|e| format!("{n}: {e}")))
            .collect()
    });
    let at = DICTIONARY_FILES
        .iter()
        .position(|(n, _)| *n == name)
        .ok_or_else(|| Error::Request(format!("no dictionary file {name:?}")))?;
    all[at].as_ref().map_err(|e| Error::Spec(e.clone()))
}

/// The JSON Schema of the radio document (parsed once, on first use).
pub fn radio_schema() -> Result<&'static Value> {
    static SCHEMA: OnceLock<std::result::Result<Value, String>> = OnceLock::new();
    SCHEMA
        .get_or_init(|| {
            serde_json::from_str(RADIO_SCHEMA).map_err(|e| format!("radio.schema.json: {e}"))
        })
        .as_ref()
        .map_err(|e| Error::Spec(e.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::Path;

    #[test]
    fn spec_loads() {
        let s = spec().expect("spec loads");
        assert!(!s.version.is_empty());
        assert!(s.formats.len() >= 9);
        assert!(s.regions.len() > 100);
        assert!(s.fields.len() > 1000);
        assert!(!s.enums.is_empty());
        assert!(!s.undecoded.is_empty());
        assert!(!s.check_rules.is_empty() && !s.check_codes.is_empty());
        assert!(s.normalisation.get("rules").is_some());
        assert!(s.menu_ftx1.is_object() && s.menu_ft3185.is_object());
        assert!(s.protocol_ftx1.is_object() && s.protocol_ft3185.is_object());
        // a second call returns the same parsed value
        assert!(std::ptr::eq(s, spec().unwrap()));
    }

    #[test]
    fn operator_hints_come_from_the_sequences() {
        let s = spec().unwrap();
        let read = s.operator_hints("ft3185", "jayt_read");
        assert_eq!(read.len(), 1);
        assert!(read[0].contains("push the knob") && read[0].contains("progress bar"));
        assert_eq!(s.operator_hints("ft3185", "jayt_write"), read);
        assert!(s.operator_hints("ftx1", "jayt_read").is_empty());
        assert!(s.operator_hints("ft3185", "no_such_sequence").is_empty());
        assert!(s.operator_hints("nobody", "jayt_read").is_empty());
    }

    #[test]
    fn schema_loads_and_is_a_schema() {
        let v = radio_schema().expect("schema loads");
        assert!(
            v.get("$schema").is_some() || v.get("$defs").is_some() || v.get("properties").is_some()
        );
    }

    #[test]
    fn lookups() {
        let s = spec().unwrap();
        assert_eq!(
            s.format("ft3185_image")
                .unwrap()
                .layout("image")
                .unwrap()
                .size,
            6356
        );
        assert!(s.format("nope").is_none());
        assert!(s.region("ftx1_rt.image_state_old").is_some());
        assert!(s.record("ft3185.header").is_some());
        assert!(s.enumeration("ftx1.mode").is_some());
        assert!(s.check_rule("ft3185_image_model_code").is_some());
        assert!(s.normalisation_rule("rt_layout_detection").is_some());
        assert!(s.normalisation_rule("nope").is_none());
        assert!(s.normalisation_rules_of_kind("layout_detection").count() >= 2);
        assert!(s.fields_of("ft3185.header").count() >= 2);
        let first = s.regions_of("ft3185_image", "image").next().unwrap();
        assert_eq!(first.offset, 0);
    }

    #[test]
    fn regions_tile_each_layout_of_a_fixed_size_format_without_gap() {
        // Spec sanity that the walker relies on: for fixed-size top-level formats the top-level regions are gap-free.
        let s = spec().unwrap();
        for fmt in ["ft3185_image", "ftx1_image", "ft3185_rt"] {
            for lay in &s.format(fmt).unwrap().layouts {
                let mut regions: Vec<&Region> = s
                    .regions_of(fmt, &lay.name)
                    .filter(|r| r.parent.is_none())
                    .collect();
                regions.sort_by_key(|r| r.offset);
                let mut at = 0;
                for r in regions {
                    assert_eq!(r.offset, at, "{} gap before {}", fmt, r.key);
                    at += r.size;
                }
                if !lay.variable {
                    assert_eq!(at, lay.size, "{fmt}/{} does not end at its size", lay.name);
                }
            }
        }
    }

    #[test]
    fn every_dictionary_file_is_embedded() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec/dictionary");
        let on_disk: BTreeSet<String> = std::fs::read_dir(&dir)
            .expect("spec/dictionary exists")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".json"))
            .collect();
        let embedded: BTreeSet<String> = DICTIONARY_FILES
            .iter()
            .map(|(n, _)| (*n).to_owned())
            .collect();
        assert_eq!(
            on_disk, embedded,
            "spec/dictionary and spec::DICTIONARY_FILES differ"
        );
        for (name, text) in DICTIONARY_FILES {
            let disk = std::fs::read_to_string(dir.join(name)).unwrap();
            assert_eq!(&disk, text, "{name} embedded text differs from the file");
        }
    }

    #[test]
    fn unknown_keys_are_tolerated() {
        let r: Region = serde_json::from_str(
            r#"{"key":"a.b","format":"a","layouts":["x"],"offset":0,"size":1,"kind":"zero","name":"n","future":42}"#,
        )
        .unwrap();
        assert_eq!(r.key, "a.b");
    }

    #[test]
    fn missing_dictionary_name_embeds_null() {
        assert_eq!(embedded("does-not-exist.json"), "null");
    }
}
