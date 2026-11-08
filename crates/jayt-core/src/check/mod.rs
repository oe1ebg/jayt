//! `check` (R10): the rules of `spec/dictionary/check.json` applied to a file or a radio document.
//!
//! The engine reads the rule table from the spec: every finding takes its `code`, `severity` and the `fatal` flag from
//! the rule it names, so a severity change in `check.json` needs no code change. What code decides, and names where it
//! does:
//!
//! * which rules apply to which format (the `formats` list of each rule) and how a format is taken apart into the
//!   *views* the generic rules look at ([`view`]): the file, the de-obfuscated body of a microSD file, the image
//!   reassembled from a clone stream;
//! * the generic byte accounting ([`mount`]): undecoded ranges, regions of kind `zero`, enum and range fields, bitmap
//!   consistency, bytes no field or range accounts for; all of it driven by `fields.json` and `undecoded.json`;
//! * the structural rules of each format, in [`adms`], [`rt`], [`sd`], [`ft3185`] and [`wire`], with their constants
//!   from the `params` of the rule or from the rules of `normalisation.json` they `use`.
//!
//! `rebuild_equals` needs the build side of a format; where the build is not there yet the check says so in
//! [`Report::notes`] and skips the rule.

mod adms;
mod ft3185;
mod mount;
mod rt;
mod sd;
mod view;
mod wire;

#[cfg(test)]
mod adms_tests;
#[cfg(test)]
mod ft3185_tests;
#[cfg(test)]
mod rt_tests;
#[cfg(test)]
mod sd_tests;
#[cfg(test)]
mod testkit;
#[cfg(test)]
mod wire_tests;

use serde::Serialize;
use serde_json::Value;

use crate::detect::{detect, Detected};
use crate::error::{Error, Result};
use crate::spec::{spec, Spec};

/// Severity of a finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

/// One finding (`findings.schema.json`): code, severity, rule, offset, region and message. Conformance compares code,
/// severity, rule, offset, region and path, not the message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub code: String,
    pub severity: Severity,
    pub rule: String,
    /// Absolute offset in the checked file; `None` for a finding about a document.
    pub offset: Option<usize>,
    pub region: String,
    pub message: String,
    /// JSON path in the document, for a finding about a value of the document.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// The result of a check: the findings in the order of `check.json` conventions.order and the rules that were not
/// evaluated (with the reason).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    /// The format key the input was identified as (`None` for a document).
    pub format: Option<String>,
    pub findings: Vec<Finding>,
    pub notes: Vec<String>,
}

impl Report {
    /// Number of findings of severity error.
    pub fn errors(&self) -> usize {
        self.findings
            .iter()
            .filter(|f| f.severity == Severity::Error)
            .count()
    }

    /// Number of findings of severity warning.
    pub fn warnings(&self) -> usize {
        self.findings.len() - self.errors()
    }
}

/// Inputs a check can use besides the file.
#[derive(Debug, Clone, Default)]
pub struct CheckOptions<'a> {
    /// A radio image to compare a Menu file with (rule `sd_prefix_model_word`); without it that rule is skipped.
    pub image: Option<&'a [u8]>,
}

/// State of one check run.
pub(crate) struct Ctx {
    pub spec: &'static Spec,
    pub findings: Vec<Finding>,
    pub notes: Vec<String>,
    /// A rule with `fatal: true` fired: the check of the file ends.
    pub fatal: bool,
}

impl Ctx {
    fn new() -> Result<Ctx> {
        Ok(Ctx {
            spec: spec()?,
            findings: Vec::new(),
            notes: Vec::new(),
            fatal: false,
        })
    }

    /// Report a finding of `rule`. Code, severity and the fatal flag come from the rule of `check.json`.
    pub fn emit(
        &mut self,
        rule: &str,
        offset: Option<usize>,
        region: &str,
        message: impl Into<String>,
        path: Option<String>,
    ) {
        let Some(r) = self.spec.check_rule(rule) else {
            self.notes
                .push(format!("rule {rule} is not in check.json: finding dropped"));
            return;
        };
        let severity = if r.severity == "warning" {
            Severity::Warning
        } else {
            Severity::Error
        };
        self.findings.push(Finding {
            code: r.code.clone(),
            severity,
            rule: rule.to_owned(),
            offset,
            region: region.to_owned(),
            message: message.into(),
            path,
        });
        if r.fatal {
            self.fatal = true;
        }
    }

    /// A string parameter of a rule.
    pub fn param_str(&self, rule: &str, key: &str) -> Result<&'static str> {
        self.spec
            .check_rule(rule)
            .and_then(|r| r.params.get(key))
            .and_then(Value::as_str)
            .ok_or_else(|| Error::Spec(format!("check rule {rule}: params.{key} missing")))
    }

    /// A parameter of a rule, raw.
    pub fn param(&self, rule: &str, key: &str) -> Result<&'static Value> {
        self.spec
            .check_rule(rule)
            .and_then(|r| r.params.get(key))
            .ok_or_else(|| Error::Spec(format!("check rule {rule}: params.{key} missing")))
    }
}

/// The rules of `check.json` this module evaluates (a unit test compares the list with the file).
pub const EVALUATED_RULES: &[&str] = &[
    "adms_library",
    "adms_container_constants",
    "adms_memory_usage",
    "rt_program_versions",
    "rt_struct_version",
    "rt_header_constants",
    "adms_parse",
    "adms_declared_length",
    "adms_end",
    "rt_layout",
    "rt_header_checksum",
    "sd_size",
    "sd_banner_shape",
    "sd_banner_spacing",
    "sd_banner_blank",
    "sd_banner_name",
    "sd_banner_version",
    "sd_crc",
    "sd_kind",
    "sd_body_version",
    "sd_menu_length_field",
    "sd_prefix_model_word",
    "zero_range_nonzero",
    "outside_listed_nonzero",
    "unknown_range_nonzero",
    "enum_member",
    "field_range",
    "bitmap_padding",
    "bitmap_mag_unused",
    "rebuild_equals",
    "rt_country_recorded",
    "ft3185_image_size",
    "ft3185_image_model_code",
    "ft3185_rt_layout",
    "ft3185_rt_header_checksum",
    "ft3185_rt_header_constants",
    "ft3185_rt_program_versions",
    "ft3185_rt_struct_version",
    "ft3185_rt_image_marker",
    "ft3185_wire_start",
    "ft3185_wire_parse",
    "ft3185_wire_frame_checksum",
    "ft3185_wire_frame_range",
    "ft3185_wire_overlap",
    "ft3185_wire_never_sent",
    "ft3185_wire_coverage",
    "ft3185_wire_end",
    "ft3185_wire_trailing",
];

/// Check a file or a radio document (R10). Unrecognised input is an error: there is no format to apply rules of.
pub fn check(bytes: &[u8]) -> Result<Vec<Finding>> {
    check_report(bytes).map(|r| r.findings)
}

/// Like [`check`], with the skipped rules and the identified format.
pub fn check_report(bytes: &[u8]) -> Result<Report> {
    check_with(bytes, &CheckOptions::default())
}

/// Like [`check_report`], with the optional inputs of [`CheckOptions`].
pub fn check_with(bytes: &[u8], options: &CheckOptions) -> Result<Report> {
    let mut ctx = Ctx::new()?;
    // a radio document is a JSON object; anything else (a binary file that happens to start with 0x7B
    // included) is identified by content
    if bytes.trim_ascii_start().first() == Some(&b'{') {
        if let Ok(doc @ Value::Object(_)) = serde_json::from_slice::<Value>(bytes) {
            check_document(&mut ctx, &doc);
            return Ok(finish(ctx, None));
        }
    }
    let format = identify(bytes)?;
    match format.as_str() {
        "ftx1_adms" => adms::check(&mut ctx, bytes)?,
        "ftx1_rt" => rt::check_ftx1(&mut ctx, bytes)?,
        "ftx1_sd" => sd::check(&mut ctx, bytes, options)?,
        "ftx1_image" => ft3185::check_ftx1_image(&mut ctx, bytes)?,
        "ft3185_image" => ft3185::check_image(&mut ctx, bytes)?,
        "ft3185_rt" => rt::check_ft3185(&mut ctx, bytes)?,
        "ft3185_wire" => wire::check(&mut ctx, bytes)?,
        other => return Err(Error::Spec(format!("check has no rules for {other}"))),
    }
    if !ctx.fatal {
        rebuild(&mut ctx, bytes);
    }
    Ok(finish(ctx, Some(format)))
}

/// Sort (offset, `None` last, then code), drop repeats and package.
fn finish(mut ctx: Ctx, format: Option<String>) -> Report {
    ctx.findings.sort_by(|a, b| {
        (a.offset.is_none(), a.offset, &a.code, &a.rule, &a.region).cmp(&(
            b.offset.is_none(),
            b.offset,
            &b.code,
            &b.rule,
            &b.region,
        ))
    });
    ctx.findings.dedup_by(|b, a| {
        a.rule == b.rule && a.offset == b.offset && a.region == b.region && a.path == b.path
    });
    Report {
        format,
        findings: ctx.findings,
        notes: ctx.notes,
    }
}

/// Rule `rt_country_recorded`: a radio document with a `vendor.rtsystems` section must record the RadioCountry.
fn check_document(ctx: &mut Ctx, doc: &Value) {
    let Some(rule) = ctx.spec.check_rule("rt_country_recorded") else {
        return;
    };
    let region = rule.formats.first().cloned().unwrap_or_default();
    let recorded_in = ctx
        .spec
        .normalisation_rule("rt_country")
        .and_then(|r| r["params"]["recorded_in"].as_str())
        .unwrap_or("vendor.rtsystems.conversion.radio_country");
    let has = |path: &str| {
        path.split('.')
            .try_fold(doc, |cur, part| cur.get(part))
            .is_some_and(|v| !v.is_null())
    };
    if has("vendor.rtsystems") && !has(recorded_in) {
        ctx.emit(
            "rt_country_recorded",
            None,
            &region,
            "the document does not record the RadioCountry used for the conversion; name it before importing",
            Some(format!("$.{recorded_in}")),
        );
    }
}

/// Rule `rebuild_equals`: parse, build, compare; skipped (with a note) while the build side of the format is missing.
fn rebuild(ctx: &mut Ctx, bytes: &[u8]) {
    if ctx.findings.iter().any(|f| f.severity == Severity::Error) {
        ctx.notes
            .push("rebuild_equals skipped: the file has errors, it need not rebuild".into());
        return;
    }
    let parsed = match crate::parse(bytes) {
        Ok(p) => p,
        Err(Error::Unsupported(what)) => {
            ctx.notes
                .push(format!("rebuild_equals skipped: {what} is not implemented"));
            return;
        }
        Err(e) => {
            ctx.notes.push(format!(
                "rebuild_equals skipped: the file does not parse: {e}"
            ));
            return;
        }
    };
    match parsed.build() {
        Err(Error::Unsupported(what)) => ctx
            .notes
            .push(format!("rebuild_equals skipped: {what} is not implemented")),
        Err(e) => ctx
            .notes
            .push(format!("rebuild_equals skipped: the build failed: {e}")),
        Ok(built) => {
            // a microSD file whose banner is not the canonical one: the writer emits the canonical banner (rule of
            // `ftx1_sd`, reported by `sd_banner_spacing`); the rest of the file must still be rebuilt exactly
            let banner_only = parsed.detected().format == "ftx1_sd"
                && parsed
                    .detected()
                    .notes
                    .iter()
                    .any(|n| n.contains("canonical"))
                && crate::spec::spec()
                    .and_then(crate::format::ftx1_sd::Codec::load)
                    .is_ok_and(|c| {
                        built.len() == bytes.len()
                            && built[c.banner_size..] == bytes[c.banner_size..]
                    });
            if banner_only {
                ctx.notes.push(
                    "rebuild_equals: the banner is written in its canonical form (the body is rebuilt exactly)".into(),
                );
            } else if built != bytes {
                let at = built
                    .iter()
                    .zip(bytes)
                    .position(|(a, b)| a != b)
                    .unwrap_or(built.len().min(bytes.len()));
                let region = parsed.detected().format.clone();
                ctx.emit(
                    "rebuild_equals",
                    Some(at),
                    &region,
                    "building the parsed file does not give the input: this points at a gap in the spec, not at a damaged file",
                    None,
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------- identification

/// The format key `check` applies. Strict detection first; when it fails, the loose identity tests below (the same
/// facts as the detectors with the *size* conditions relaxed), so that a truncated or padded file still gets the
/// finding of its own format (`sd_size`, `rt_layout`, `ft3185_image_size`, ...) instead of "not a recognised file".
/// Exactly one loose test must succeed.
pub(crate) fn identify(bytes: &[u8]) -> Result<String> {
    match detect(bytes) {
        Ok(Detected { format, .. }) => Ok(format),
        Err(first) => {
            let mut hits = Vec::new();
            for (key, test) in LOOSE {
                if test(bytes) {
                    hits.push(*key);
                }
            }
            match hits.as_slice() {
                [one] => Ok((*one).to_owned()),
                _ => Err(first),
            }
        }
    }
}

type LooseTest = fn(&[u8]) -> bool;

const LOOSE: &[(&str, LooseTest)] = &[
    ("ftx1_rt", loose_ftx1_rt),
    ("ft3185_rt", loose_ft3185_rt),
    ("ft3185_image", loose_ft3185_image),
    ("ftx1_sd", loose_ftx1_sd),
    ("ft3185_wire", loose_ft3185_wire),
];

/// An FTX-1 RT document by a layout marker at its place, whatever the length.
fn loose_ftx1_rt(data: &[u8]) -> bool {
    let Ok(s) = spec() else { return false };
    let Some(rule) = s.normalisation_rule("rt_layout_detection") else {
        return false;
    };
    let markers = marker_list(rule);
    let Some(regions) = rule["params"]["marker_regions"].as_object() else {
        return false;
    };
    regions
        .values()
        .filter_map(Value::as_str)
        .filter_map(|k| s.region(k))
        .any(|r| {
            data.get(r.offset..r.offset + r.size)
                .and_then(|b| std::str::from_utf8(b).ok())
                .is_some_and(|m| markers.contains(&m))
        })
}

pub(crate) fn marker_list(rule: &Value) -> Vec<&str> {
    rule["params"]["markers"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

/// An FT-3185 RT document by its size or by the header size byte and name prefix.
fn loose_ft3185_rt(data: &[u8]) -> bool {
    let Ok(s) = spec() else { return false };
    let Some(rule) = s.normalisation_rule("ft3185_rt_layout_detection") else {
        return false;
    };
    let p = &rule["params"];
    let by_size = p["size"].as_u64().map(|n| n as usize) == Some(data.len());
    let hs = p["header_size_byte"]["offset"].as_u64().map(|n| n as usize);
    let hv = p["header_size_byte"]["value"].as_u64();
    let np = p["name_prefix"]["offset"].as_u64().map(|n| n as usize);
    let nt = p["name_prefix"]["text"].as_str();
    let by_header = match (hs, hv, np, nt) {
        (Some(hs), Some(hv), Some(np), Some(nt)) => {
            data.get(hs).map(|&b| u64::from(b)) == Some(hv)
                && data.get(np..).is_some_and(|d| d.starts_with(nt.as_bytes()))
        }
        _ => false,
    };
    by_size || by_header
}

/// An FT-3185 image by its model code at offset 0, whatever the length.
fn loose_ft3185_image(data: &[u8]) -> bool {
    let Ok(s) = spec() else { return false };
    let Some(rule) = s.check_rule("ft3185_image_model_code") else {
        return false;
    };
    rule.params
        .get("model_code")
        .and_then(Value::as_str)
        .is_some_and(|m| data.starts_with(m.as_bytes()))
}

/// A microSD file by the line ends of the eight blank banner lines (the part of the banner the radio does not
/// examine), whatever the length and whatever line 9 says.
fn loose_ftx1_sd(data: &[u8]) -> bool {
    let Ok(s) = spec() else { return false };
    let Some(b) = s.format("ftx1_sd").and_then(|f| f.codec.get("banner")) else {
        return false;
    };
    let width = b["line_width"].as_u64().unwrap_or(0) as usize;
    let lines = b["lines"].as_u64().unwrap_or(0) as usize;
    let end = crate::format::walker::from_hex(b["line_end_hex"].as_str().unwrap_or(""))
        .unwrap_or_default();
    if width == 0 || lines < 2 || end.is_empty() || data.len() < lines * (width + end.len()) {
        return false;
    }
    (0..lines).all(|i| {
        let at = i * (width + end.len()) + width;
        data.get(at..at + end.len()) == Some(end.as_slice())
    })
}

/// A clone stream by the `bytes_at` rules of its `detect` block: all of them but at most one (a damaged start frame
/// is still a stream, `ft3185_wire_start` reports it).
fn loose_ft3185_wire(data: &[u8]) -> bool {
    spec()
        .ok()
        .and_then(|s| wire_detect_hits(s, data))
        .is_some_and(|(hit, total)| total >= 3 && hit + 1 >= total)
}

/// (rules that hold, number of rules) of the `bytes_at` detect rules of the clone stream.
fn wire_detect_hits(s: &Spec, data: &[u8]) -> Option<(usize, usize)> {
    let fmt = s.format("ft3185_wire")?;
    let rules = fmt.detect.as_ref()?.get("rules")?.as_array()?;
    let mut hit = 0;
    let mut total = 0;
    for r in rules {
        if r.get("kind").and_then(Value::as_str) != Some("bytes_at") {
            continue;
        }
        let want = crate::format::walker::from_hex(r.get("hex")?.as_str()?)?;
        let off = r.get("offset")?.as_u64()? as usize;
        let from_end = r.get("from_end").and_then(Value::as_bool).unwrap_or(false);
        let at = if from_end {
            data.len().checked_sub(off)
        } else {
            Some(off)
        };
        total += 1;
        if at.and_then(|a| data.get(a..a + want.len())) == Some(want.as_slice()) {
            hit += 1;
        }
    }
    Some((hit, total))
}

// ---------------------------------------------------------------------------------------------- shared helpers

/// A hex string of the spec as bytes.
pub(crate) fn hex_bytes(s: &str) -> Result<Vec<u8>> {
    crate::format::walker::from_hex(s).ok_or_else(|| Error::Spec(format!("not hex: {s:?}")))
}

/// Sum of `bytes` modulo 256.
pub(crate) fn sum8(bytes: &[u8]) -> u8 {
    bytes.iter().fold(0u8, |a, &b| a.wrapping_add(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn every_rule_of_check_json_is_evaluated_and_vice_versa() {
        let s = spec().unwrap();
        let in_spec: BTreeSet<&str> = s.check_rules.iter().map(|r| r.key.as_str()).collect();
        let ours: BTreeSet<&str> = EVALUATED_RULES.iter().copied().collect();
        assert_eq!(in_spec, ours);
        assert_eq!(ours.len(), EVALUATED_RULES.len(), "a rule is listed twice");
    }

    #[test]
    fn emit_takes_code_severity_and_fatal_from_the_rule() {
        let mut ctx = Ctx::new().unwrap();
        ctx.emit("zero_range_nonzero", Some(5), "r", "m", None);
        ctx.emit(
            "unknown_range_nonzero",
            Some(6),
            "r",
            "m",
            Some("$.x".into()),
        );
        assert_eq!(ctx.findings[0].code, "unknown-bytes");
        assert_eq!(ctx.findings[0].severity, Severity::Error);
        assert_eq!(ctx.findings[1].code, "known-undecoded");
        assert_eq!(ctx.findings[1].severity, Severity::Warning);
        assert!(!ctx.fatal);
        ctx.emit("sd_size", Some(0), "ftx1_sd", "m", None);
        assert!(ctx.fatal);
        ctx.emit("no_such_rule", None, "r", "m", None);
        assert_eq!(ctx.findings.len(), 3);
        assert!(ctx.notes[0].contains("no_such_rule"));
    }

    #[test]
    fn params_are_read_from_the_rule() {
        let ctx = Ctx::new().unwrap();
        assert_eq!(
            ctx.param_str("ft3185_image_model_code", "model_code")
                .unwrap(),
            "AH087N"
        );
        assert!(ctx.param_str("ft3185_image_model_code", "nope").is_err());
        assert!(ctx.param("rt_struct_version", "known").unwrap().is_array());
        assert!(ctx.param("nope", "x").is_err());
    }

    #[test]
    fn findings_are_ordered_deduplicated_and_counted() {
        let mut ctx = Ctx::new().unwrap();
        ctx.emit("zero_range_nonzero", Some(9), "r", "late", None);
        ctx.emit("rt_country_recorded", None, "ftx1_rt", "doc", None);
        ctx.emit("zero_range_nonzero", Some(3), "r", "early", None);
        ctx.emit("zero_range_nonzero", Some(3), "r", "again", None);
        ctx.emit("unknown_range_nonzero", Some(3), "r", "warn", None);
        let rep = finish(ctx, Some("x".into()));
        let offs: Vec<_> = rep
            .findings
            .iter()
            .map(|f| (f.offset, f.code.as_str()))
            .collect();
        assert_eq!(
            offs,
            [
                (Some(3), "known-undecoded"),
                (Some(3), "unknown-bytes"),
                (Some(9), "unknown-bytes"),
                (None, "missing-country")
            ]
        );
        assert_eq!((rep.errors(), rep.warnings()), (2, 2));
    }

    #[test]
    fn a_document_without_a_country_is_reported_once() {
        let doc = br#"{"vendor": {"rtsystems": {"conversion": {}}}}"#;
        let rep = check_report(doc).unwrap();
        assert_eq!(rep.findings.len(), 1);
        let f = &rep.findings[0];
        assert_eq!(
            (f.rule.as_str(), f.offset, f.region.as_str()),
            ("rt_country_recorded", None, "ftx1_rt")
        );
        assert_eq!(
            f.path.as_deref(),
            Some("$.vendor.rtsystems.conversion.radio_country")
        );
        let ok = br#"  {"vendor": {"rtsystems": {"conversion": {"radio_country": 4}}}}"#;
        assert!(check(ok).unwrap().is_empty());
        let none = br#"{"channels": []}"#;
        assert!(check(none).unwrap().is_empty());
        // text that is no JSON object is identified as a file, and no file format matches
        assert!(check(b"{ not json").is_err());
    }

    #[test]
    fn unrecognised_input_is_an_error() {
        assert!(matches!(check(b"hello"), Err(Error::UnknownFormat(_))));
        assert!(matches!(check(&[]), Err(Error::UnknownFormat(_))));
    }

    #[test]
    fn finding_serialises_without_an_empty_path() {
        let mut ctx = Ctx::new().unwrap();
        ctx.emit("enum_member", Some(1), "r", "m", None);
        ctx.emit("enum_member", Some(2), "r", "m", Some("$.a".into()));
        let v = serde_json::to_value(&ctx.findings).unwrap();
        assert!(v[0].get("path").is_none());
        assert_eq!(v[1]["path"], "$.a");
        assert_eq!(v[0]["severity"], "error");
    }

    #[test]
    fn helpers() {
        assert_eq!(sum8(&[200, 100]), 44);
        assert_eq!(hex_bytes("0aff").unwrap(), [10, 255]);
        assert!(hex_bytes("zz").is_err());
    }
}
