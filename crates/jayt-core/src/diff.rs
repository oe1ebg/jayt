//! `diff` (R11): the differences between two files of the same radio. Named differences come first (the radio
//! documents of both files compared key by key: `path: old -> new`); the byte ranges that remain are the differing
//! bytes no decoded field explains (see [`crate::dump::unexplained_ranges`]).

use serde::Serialize;
use serde_json::Value;

use crate::document::{ExportMode, ExportOptions, Parsed};
use crate::dump;
use crate::error::{Error, Result};

/// One named difference: a path in the document and the two values (`None` = absent on that side).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Difference {
    pub path: String,
    pub old: Option<Value>,
    pub new: Option<Value>,
}

/// A range of differing bytes that no named difference explains.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ByteRange {
    pub offset: usize,
    pub length: usize,
    pub region: String,
}

/// The result of comparing two files.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DiffReport {
    pub radio: String,
    pub named: Vec<Difference>,
    pub ranges: Vec<ByteRange>,
    /// Why the byte comparison was not made (different formats or layouts), if so.
    pub bytes_skipped: Option<String>,
}

impl DiffReport {
    /// True when the files differ in any way found.
    pub fn differs(&self) -> bool {
        !self.named.is_empty() || !self.ranges.is_empty()
    }
}

/// Keys that describe where a document came from, not what it holds; never compared.
const IGNORED_TOP_KEYS: [&str; 1] = ["source"];

/// The identity of an array element, so that channels are matched by slot and not by position. Rule (code): the
/// first of `slot`, `band`+`index`, `index`, `name`+`offset` that the element object has; otherwise its position.
fn identity(item: &Value, pos: usize) -> String {
    let Some(o) = item.as_object() else {
        return format!("{pos}");
    };
    let get = |k: &str| o.get(k).map(|v| v.to_string().trim_matches('"').to_owned());
    if let Some(s) = get("slot") {
        return format!("slot={s}");
    }
    match (get("band"), get("index")) {
        (Some(b), Some(i)) => return format!("band={b},index={i}"),
        (None, Some(i)) => return format!("index={i}"),
        _ => {}
    }
    match (get("name"), get("offset")) {
        (Some(n), Some(off)) => format!("name={n},offset={off}"),
        _ => format!("{pos}"),
    }
}

fn walk(path: &str, a: Option<&Value>, b: Option<&Value>, out: &mut Vec<Difference>) {
    match (a, b) {
        (Some(Value::Object(x)), Some(Value::Object(y))) => {
            let mut keys: Vec<&String> = x.keys().collect();
            keys.extend(y.keys().filter(|k| !x.contains_key(*k)));
            for k in keys {
                let p = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                walk(&p, x.get(k), y.get(k), out);
            }
        }
        // an array of plain values (bit lists, byte lists) is one value: positions carry no identity
        (Some(Value::Array(x)), Some(Value::Array(y)))
            if x.iter().chain(y).all(|e| !e.is_object() && !e.is_array()) =>
        {
            if x != y {
                out.push(Difference {
                    path: path.to_owned(),
                    old: Some(Value::Array(x.clone())),
                    new: Some(Value::Array(y.clone())),
                });
            }
        }
        (Some(Value::Array(x)), Some(Value::Array(y))) => {
            let ids = |v: &[Value]| -> Vec<String> {
                v.iter().enumerate().map(|(i, e)| identity(e, i)).collect()
            };
            let (xi, yi) = (ids(x), ids(y));
            // positional ids ("3") are only comparable by position; duplicates fall back to position as well
            let unique = |ids: &[String]| {
                let mut s: Vec<&String> = ids.iter().collect();
                s.sort();
                s.dedup();
                s.len() == ids.len()
            };
            let by_id = unique(&xi) && unique(&yi);
            let ids_x = if by_id {
                xi
            } else {
                (0..x.len()).map(|i| i.to_string()).collect()
            };
            let ids_y = if by_id {
                yi
            } else {
                (0..y.len()).map(|i| i.to_string()).collect()
            };
            let mut order: Vec<&String> = ids_x.iter().collect();
            order.extend(ids_y.iter().filter(|i| !ids_x.contains(i)));
            for id in order {
                let ex = ids_x.iter().position(|i| i == id).map(|i| &x[i]);
                let ey = ids_y.iter().position(|i| i == id).map(|i| &y[i]);
                walk(&format!("{path}[{id}]"), ex, ey, out);
            }
        }
        (a, b) => {
            if a != b {
                out.push(Difference {
                    path: path.to_owned(),
                    old: a.cloned(),
                    new: b.cloned(),
                });
            }
        }
    }
}

/// Section order of the named differences: channels first, then the other memory sections, then settings, then the
/// other document keys; `unknown_hex` and `vendor` last.
fn rank(path: &str) -> u8 {
    let top = path.split(['.', '[']).next().unwrap_or("");
    match top {
        "channels" => 0,
        "pms" | "special" | "home" | "vfo" | "pmg" | "qmb" | "band_stack" => 1,
        "settings" => 2,
        "vendor" => 4,
        "unknown_hex" => 5,
        _ => 3,
    }
}

/// The named differences between two radio documents (top-level `source` is skipped), in the order of [`rank`].
pub fn diff_documents(old: &Value, new: &Value) -> Vec<Difference> {
    let strip = |v: &Value| -> Value {
        let mut v = v.clone();
        if let Value::Object(m) = &mut v {
            for k in IGNORED_TOP_KEYS {
                m.remove(k);
            }
        }
        v
    };
    let mut out = Vec::new();
    walk("", Some(&strip(old)), Some(&strip(new)), &mut out);
    out.sort_by_key(|d| rank(&d.path)); // stable: document order within a section
    out
}

/// Compare two parsed files: both are exported (plain) and compared as documents, then the bytes are compared. Files
/// of different radios are refused.
pub fn diff(old: &Parsed, new: &Parsed) -> Result<DiffReport> {
    let (ro, rn) = (&old.detected().radio, &new.detected().radio);
    if ro != rn {
        return Err(Error::Request(format!(
            "cannot compare files of different radios ({ro} and {rn}); use `jayt convert` first"
        )));
    }
    let opts = ExportOptions {
        mode: ExportMode::Plain,
        country: None,
    };
    let (da, db) = (old.export(opts.clone())?, new.export(opts)?);
    let named = diff_documents(&da, &db);
    let unknown = named_unknown(&named);
    let (ranges, skipped) = match dump::unexplained_ranges(old, new)? {
        Some(r) => (
            r.into_iter()
                .filter(|u| !explained_as_unknown(&u.region, &unknown))
                .map(|u| ByteRange {
                    offset: u.offset,
                    length: u.length,
                    region: u.region,
                })
                .collect(),
            None,
        ),
        None => (
            Vec::new(),
            Some(
                "the files differ in format or layout; bytes are not comparable region by region"
                    .to_owned(),
            ),
        ),
    };
    Ok(DiffReport {
        radio: ro.clone(),
        named,
        ranges,
        bytes_skipped: skipped,
    })
}

/// Rule (code): the `unknown_hex` entries of a document list the undecoded bytes of a region under its document name
/// (`spec::doc_name`, optionally prefixed `<container>:`). A named difference at `unknown_hex[name=N,...]` therefore
/// explains the differing bytes of the region with that document name.
fn named_unknown(named: &[Difference]) -> Vec<String> {
    named
        .iter()
        .filter_map(|d| {
            let rest = d.path.strip_prefix("unknown_hex[name=")?;
            let end = rest.find([',', ']'])?;
            Some(rest[..end].to_owned())
        })
        .collect()
}

fn explained_as_unknown(region_key: &str, names: &[String]) -> bool {
    let Some(r) = crate::spec::spec().ok().and_then(|s| s.region(region_key)) else {
        return false;
    };
    if !matches!(r.kind.as_str(), "unknown" | "zero" | "unused") {
        return false;
    }
    r.layouts.iter().any(|l| {
        let dn = crate::format::walker::doc_name(r, l);
        names
            .iter()
            .any(|n| *n == dn || n.ends_with(&format!(":{dn}")))
    })
}

/// Short text of a value for a `path: old -> new` line.
pub fn show(v: &Option<Value>) -> String {
    match v {
        None => "(absent)".to_owned(),
        Some(x) => {
            let t = x.to_string();
            match t.char_indices().nth(80) {
                Some((i, _)) => format!("{}...", &t[..i]),
                None => t,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn identical_documents_have_no_differences() {
        let d = json!({"channels": [{"slot": 1, "name": "A"}], "settings": {"apo": 1}});
        assert!(diff_documents(&d, &d).is_empty());
    }

    #[test]
    fn scalar_and_nested_changes_are_named_by_path() {
        let a = json!({"settings": {"apo": 1, "dimmer": {"level": 2}}, "model_code": "X"});
        let b = json!({"settings": {"apo": 3, "dimmer": {"level": 2}}, "model_code": "Y"});
        let d = diff_documents(&a, &b);
        assert_eq!(d.len(), 2);
        // settings come before the other keys
        assert_eq!(d[0].path, "settings.apo");
        assert_eq!(
            (d[0].old.clone(), d[0].new.clone()),
            (Some(json!(1)), Some(json!(3)))
        );
        assert_eq!(d[1].path, "model_code");
    }

    #[test]
    fn channels_are_matched_by_slot_not_position() {
        let a = json!({"channels": [{"slot": 1, "name": "A"}, {"slot": 2, "name": "B"}]});
        let b = json!({"channels": [{"slot": 2, "name": "B2"}]});
        let d = diff_documents(&a, &b);
        let paths: Vec<&str> = d.iter().map(|x| x.path.as_str()).collect();
        assert_eq!(paths, ["channels[slot=1]", "channels[slot=2].name"]);
        assert_eq!(d[0].new, None);
        assert_eq!(d[1].old, Some(json!("B")));
    }

    #[test]
    fn added_keys_and_elements_are_absent_on_one_side() {
        let a = json!({"x": {}});
        let b = json!({"x": {"y": 1}, "z": [1]});
        let d = diff_documents(&a, &b);
        assert_eq!(d.len(), 2);
        assert!(d.iter().all(|x| x.old.is_none()));
    }

    #[test]
    fn duplicate_ids_fall_back_to_position_and_source_is_ignored() {
        let a = json!({"source": {"file": "a"}, "unknown_hex": [{"v": 1}, {"v": 2}]});
        let b = json!({"source": {"file": "b"}, "unknown_hex": [{"v": 1}, {"v": 3}]});
        let d = diff_documents(&a, &b);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].path, "unknown_hex[1].v");
    }

    #[test]
    fn ordering_puts_channels_then_settings_then_the_rest() {
        let a = json!({"vendor": {"v": 1}, "other": 1, "settings": {"s": 1}, "channels": [{"slot": 0, "n": 1}], "home": [{"index": 0, "n": 1}]});
        let b = json!({"vendor": {"v": 2}, "other": 2, "settings": {"s": 2}, "channels": [{"slot": 0, "n": 2}], "home": [{"index": 0, "n": 2}]});
        let paths: Vec<String> = diff_documents(&a, &b).into_iter().map(|d| d.path).collect();
        assert_eq!(
            paths,
            [
                "channels[slot=0].n",
                "home[index=0].n",
                "settings.s",
                "other",
                "vendor.v"
            ]
        );
    }

    #[test]
    fn arrays_of_plain_values_are_one_value() {
        let d = diff_documents(&json!({"bits": [1, 2, 3]}), &json!({"bits": [1, 9]}));
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].path, "bits");
        assert_eq!(d[0].new, Some(json!([1, 9])));
    }

    #[test]
    fn unknown_hex_names_are_extracted_from_paths() {
        let d = |path: &str| Difference {
            path: path.into(),
            old: None,
            new: None,
        };
        let named = vec![
            d("unknown_hex[name=image:header-reserved,offset=7].unknown_hex"),
            d("unknown_hex[name=mgmt,offset=0]"),
            d("channels[slot=1].name"),
        ];
        assert_eq!(named_unknown(&named), ["image:header-reserved", "mgmt"]);
        assert!(!explained_as_unknown(
            "no.such.region",
            &["mgmt".to_owned()]
        ));
        assert!(explained_as_unknown(
            "ftx1_image.mgmt",
            &["mgmt".to_owned()]
        ));
        assert!(!explained_as_unknown(
            "ftx1_image.home",
            &["home".to_owned()]
        ));
    }

    #[test]
    fn show_truncates_long_values() {
        assert_eq!(show(&None), "(absent)");
        assert_eq!(show(&Some(json!("a"))), "\"a\"");
        assert!(show(&Some(json!("x".repeat(200)))).ends_with("..."));
        assert_eq!(show(&Some(json!(5))), "5");
    }

    #[test]
    fn different_radios_are_refused() {
        let mut a = vec![0u8; 6356];
        a[..6].copy_from_slice(b"AH087N");
        let ft3185 = crate::parse(&a).unwrap();
        let mut d = ft3185.detected().clone();
        d.radio = "FTX-1".into();
        let other = Parsed::new(d, a);
        let e = diff(&ft3185, &other).unwrap_err().to_string();
        assert!(e.contains("different radios"), "{e}");
    }
}
