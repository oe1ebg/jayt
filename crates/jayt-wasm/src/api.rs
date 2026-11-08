//! The functions of the JavaScript package (ADR 0015) without any JavaScript type: bytes and JSON values in, JSON values
//! and bytes out, errors as [`ApiError`]. `lib.rs` converts them to and from `JsValue`. Nothing here decides anything
//! the core does not decide; this file only gathers what the command-line tool does around the core calls (the check of
//! a built file, the `ok` of a check, the notes) so that every language gets the same answer.

use jayt_core::{
    check_with, convert as core_convert, diff as core_diff, dump, edit, lookup, normalise, yaml,
    CheckOptions, ExportMode, ExportOptions, ImportOptions, Parsed, Report, Severity,
};
use serde_json::{json, Map, Value};

/// An error as the JavaScript `JaytError` carries it: a kind, the message and, where the core has them, the offset and
/// the region of a parse error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub kind: &'static str,
    pub message: String,
    pub offset: Option<usize>,
    pub region: Option<String>,
}

pub type ApiResult<T> = Result<T, ApiError>;

impl ApiError {
    pub fn new(kind: &'static str, message: impl Into<String>) -> ApiError {
        ApiError {
            kind,
            message: message.into(),
            offset: None,
            region: None,
        }
    }

    /// A request the binding cannot serve as asked (a wrong argument).
    pub fn request(message: impl Into<String>) -> ApiError {
        ApiError::new("request", message)
    }
}

impl From<jayt_core::Error> for ApiError {
    fn from(e: jayt_core::Error) -> ApiError {
        use jayt_core::Error as E;
        let kind = match &e {
            E::Parse { .. } => "parse",
            E::UnknownFormat(_) => "unknown_format",
            E::Spec(_) => "spec",
            E::Document(_) => "document",
            E::Unsupported(_) => "unsupported",
            E::TemplateRequired(_) => "template_required",
            E::MissingCountry(_) => "missing_country",
            E::Request(_) => "request",
            E::Json(_) => "json",
        };
        let (offset, region) = match e.location() {
            Some(l) => (Some(l.offset), Some(l.region.clone())),
            None => (None, None),
        };
        // the message of a parse error is the Display text, which already names the region and the offset
        ApiError {
            kind,
            message: e.to_string(),
            offset,
            region,
        }
    }
}

impl From<jayt_core::protocol::GateError> for ApiError {
    fn from(e: jayt_core::protocol::GateError) -> ApiError {
        use jayt_core::protocol::GateError as G;
        let kind = match &e {
            G::UnknownRadio(_) | G::UnknownOptIn(..) => "request",
            _ => "spec",
        };
        ApiError::new(kind, e.to_string())
    }
}

fn to_value<T: serde::Serialize>(v: &T) -> ApiResult<Value> {
    serde_json::to_value(v).map_err(|e| ApiError::new("json", e.to_string()))
}

// ---- files -------------------------------------------------------------------------------------------------------------

/// `detect(bytes)`: the `Detected` record (`format`, `layout`, `radio`, `size`, `image_state`, `sd_kind`, `notes`).
pub fn detect(bytes: &[u8]) -> ApiResult<Value> {
    to_value(&jayt_core::detect(bytes)?)
}

/// `check(bytes, strict)`: the report of the check (`format`, `findings`, `notes`) and `ok` (no error finding; with
/// `strict`, no finding at all). Findings are data: a file with errors is not an `Err`.
pub fn check(bytes: &[u8], strict: bool) -> ApiResult<Value> {
    let report = check_with(bytes, &CheckOptions::default())?;
    let ok = report.errors() == 0 && !(strict && !report.findings.is_empty());
    let mut v = to_value(&report)?;
    v["ok"] = ok.into();
    Ok(v)
}

fn parse(bytes: &[u8]) -> ApiResult<Parsed> {
    Ok(jayt_core::parse(bytes)?)
}

/// `info(bytes)`: the facts of the file.
pub fn info(bytes: &[u8]) -> ApiResult<Value> {
    Ok(parse(bytes)?.info()?)
}

fn country(name: Option<&str>) -> ApiResult<Option<i64>> {
    Ok(name.map(normalise::country_by_name).transpose()?)
}

/// `export(bytes, lossless, country)`: the radio document of a file.
pub fn export_document(
    bytes: &[u8],
    lossless: bool,
    country_name: Option<&str>,
) -> ApiResult<Value> {
    let mode = if lossless {
        ExportMode::Lossless
    } else {
        ExportMode::Plain
    };
    let country = country(country_name)?;
    Ok(parse(bytes)?.export(ExportOptions { mode, country })?)
}

/// `dump(bytes, region, decoded)`: the region as `{region, name, kind, format, offset, size, note, hex}`, or with
/// `decoded` the decoded values of the region.
pub fn dump_region(bytes: &[u8], region: &str, decoded: bool) -> ApiResult<Value> {
    let p = parse(bytes)?;
    if decoded {
        return Ok(dump::decoded(&p, region)?);
    }
    Ok(dump::dump_json(&dump::find_region(&p, region)?))
}

/// `diff(old, new)`: the report of the comparison with `differs`.
pub fn diff(old: &[u8], new: &[u8]) -> ApiResult<Value> {
    let report = core_diff::diff(&parse(old)?, &parse(new)?)?;
    let mut v = to_value(&report)?;
    v["differs"] = report.differs().into();
    Ok(v)
}

// ---- build and convert ---------------------------------------------------------------------------------------------------

/// The options of `build`.
#[derive(Debug, Clone, Default)]
pub struct BuildOptions {
    pub template: Option<Vec<u8>>,
    pub to: Option<String>,
    pub country: Option<String>,
    pub region: Option<String>,
    pub force: bool,
}

/// A built file: the bytes and the facts the command-line tool reports with `--json`.
#[derive(Debug, Clone, PartialEq)]
pub struct Built {
    pub bytes: Vec<u8>,
    /// `{errors, warnings, notes, findings}` and, when the check could not run on the built bytes, `check_failed`.
    pub facts: Value,
}

fn error_lines(report: &Report) -> String {
    report
        .findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .map(|f| {
            let at = f
                .offset
                .map_or_else(String::new, |o| format!(" at offset {o}"));
            format!("{} [{}]{at} in {}: {}", f.code, f.rule, f.region, f.message)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The R10 gate of a built file, as `jayt import` applies it: the bytes are checked; errors, or a check that cannot
/// run, refuse the result unless `force`.
pub(crate) fn gate_built(
    bytes: Vec<u8>,
    notes: Vec<String>,
    force: bool,
    checked: jayt_core::Result<Report>,
) -> ApiResult<Built> {
    let (report, check_failed) = match checked {
        Ok(r) => (r, None),
        Err(e) => (Report::default(), Some(e.to_string())),
    };
    if let Some(msg) = &check_failed {
        if !force {
            return Err(ApiError::new(
                "refused",
                format!(
                    "the built file could not be checked ({msg}); nothing was returned (force to return it anyway)"
                ),
            ));
        }
    }
    if report.errors() > 0 && !force {
        return Err(ApiError::new(
            "refused",
            format!(
                "the built file has {} check error(s); nothing was returned (force to return it anyway):\n{}",
                report.errors(),
                error_lines(&report)
            ),
        ));
    }
    let mut facts = json!({
        "errors": report.errors() + usize::from(check_failed.is_some()),
        "warnings": report.warnings(),
        "notes": notes,
        "findings": to_value(&report.findings)?,
    });
    if let Some(msg) = check_failed {
        facts["check_failed"] = Value::String(msg);
    }
    Ok(Built { bytes, facts })
}

pub(crate) fn import_options(o: &BuildOptions) -> ApiResult<ImportOptions> {
    let country = country(o.country.as_deref())?
        .map(|c| {
            u32::try_from(c).map_err(|_| ApiError::request(format!("country {c} is out of range")))
        })
        .transpose()?;
    Ok(ImportOptions {
        to: o.to.clone(),
        template: o.template.clone(),
        country,
        region: o.region.clone(),
    })
}

/// `build(document, options)`: the file of a radio document (the CLI's `import`), checked before it is returned.
pub fn build(document: &Value, options: &BuildOptions) -> ApiResult<Built> {
    let (bytes, notes) = jayt_core::import_with_notes(document, import_options(options)?)?;
    let checked = jayt_core::check_report(&bytes);
    gate_built(bytes, notes, options.force, checked)
}

/// A template of `convert`: a radio document, or the bytes of a file (or serialised document) jayt can read.
#[derive(Debug, Clone)]
pub enum Template {
    Document(Value),
    Bytes(Vec<u8>),
}

/// The document of some bytes: a radio document (JSON or YAML, recognised by content) is its own document, any other
/// file is exported (lossless).
pub fn document_of(bytes: &[u8]) -> ApiResult<Value> {
    if let Some(doc) = yaml::sniff_document(bytes) {
        return Ok(doc?);
    }
    Ok(parse(bytes)?.export(ExportOptions {
        mode: ExportMode::Lossless,
        country: None,
    })?)
}

/// The result of `convert`: the converted document, its notes and, with `to`, the built file.
#[derive(Debug, Clone, PartialEq)]
pub struct Converted {
    pub document: Value,
    pub notes: Vec<String>,
    pub built: Option<Built>,
}

/// The options of `convert`.
#[derive(Debug, Clone, Default)]
pub struct ConvertOptions {
    pub template: Option<Template>,
    pub region: Option<String>,
    /// Also build the converted document as a file of this format (`ft3185_image`, ...).
    pub to: Option<String>,
    pub force: bool,
}

/// `convert(document, to_radio, options)`: cross-radio conversion of a radio document.
pub fn convert(document: &Value, to_radio: &str, options: &ConvertOptions) -> ApiResult<Converted> {
    let template_doc = match &options.template {
        None => None,
        Some(Template::Document(d)) => Some(d.clone()),
        Some(Template::Bytes(b)) => Some(document_of(b)?),
    };
    let result = core_convert::convert(document, to_radio, template_doc.as_ref())?;
    let built = match &options.to {
        None => None,
        Some(to) => {
            // the template (a file) also supplies the bytes the converted document lacks
            let template = match &options.template {
                Some(Template::Bytes(b)) => Some(b.clone()),
                _ => None,
            };
            let (bytes, build_notes) = jayt_core::import_with_notes(
                &result.fragment,
                ImportOptions {
                    to: Some(to.clone()),
                    template,
                    country: None,
                    region: options.region.clone(),
                },
            )?;
            let notes: Vec<String> = result.notes.iter().chain(&build_notes).cloned().collect();
            let checked = jayt_core::check_report(&bytes);
            Some(gate_built(bytes, notes, options.force, checked)?)
        }
    };
    Ok(Converted {
        document: result.fragment,
        notes: result.notes,
        built,
    })
}

// ---- YAML ----------------------------------------------------------------------------------------------------------------

pub fn document_to_yaml(document: &Value) -> String {
    yaml::document_to_yaml(document)
}

pub fn document_from_yaml(text: &str) -> ApiResult<Value> {
    Ok(yaml::document_from_yaml(text)?)
}

// ---- the lookups of the MCP server -----------------------------------------------------------------------------------------

const DEFAULT_LIMIT: usize = 20;
const MAX_LIMIT: usize = 200;

fn clamp(limit: Option<u32>) -> usize {
    limit.map_or(DEFAULT_LIMIT, |n| (n as usize).clamp(1, MAX_LIMIT))
}

pub fn spec_version() -> ApiResult<Value> {
    Ok(lookup::spec_version()?)
}

pub fn dict_lookup(key: &str, limit: Option<u32>) -> ApiResult<Value> {
    let hits = lookup::dict_lookup(key, clamp(limit))?;
    Ok(json!({"count": hits.len(), "entries": hits}))
}

pub fn dict_search(query: &str, limit: Option<u32>) -> ApiResult<Value> {
    let s = lookup::dict_search(query, clamp(limit))?;
    Ok(json!({"total": s.total, "shown": s.hits.len(), "hits": s.hits}))
}

pub fn cat_describe(command: &str, radio: Option<&str>) -> ApiResult<Value> {
    Ok(lookup::cat_describe(command, radio.unwrap_or("FTX-1"))?)
}

pub fn tones(radio: Option<&str>) -> ApiResult<Value> {
    Ok(lookup::tones(radio)?)
}

// ---- the edits of a document ---------------------------------------------------------------------------------------------------

fn list_name(list: Option<&str>) -> &str {
    list.unwrap_or("channels")
}

/// `channelsGet(document, list, slots)`: `{radio, list, count, entries}`.
pub fn channels_get(
    document: &Value,
    list: Option<&str>,
    slots: Option<&[i64]>,
) -> ApiResult<Value> {
    let list = list_name(list);
    let entries = edit::channels_get(document, list, slots)?;
    Ok(
        json!({"radio": document["radio"], "list": list, "count": entries.len(), "entries": entries}),
    )
}

/// `channelsSet(document, slot, fields, list)`: the edited document and `{created, changed}`.
pub fn channels_set(
    document: &Value,
    list: Option<&str>,
    slot: i64,
    fields: &Map<String, Value>,
) -> ApiResult<Value> {
    let list = list_name(list);
    let mut doc = document.clone();
    let o = edit::channels_set(&mut doc, list, slot, fields)?;
    Ok(
        json!({"document": doc, "list": list, "slot": slot, "created": o.created, "changed": o.changed}),
    )
}

/// `channelsDelete(document, slots, list)`: the edited document and the number of entries removed.
pub fn channels_delete(document: &Value, list: Option<&str>, slots: &[i64]) -> ApiResult<Value> {
    let list = list_name(list);
    let mut doc = document.clone();
    let gone = edit::channels_delete(&mut doc, list, slots)?;
    Ok(json!({"document": doc, "list": list, "removed": gone.len(), "slots": slots}))
}

/// `settingsGet(document, setting)`: `{radio, setting, value}`.
pub fn settings_get(document: &Value, setting: Option<&str>) -> ApiResult<Value> {
    let value = edit::settings_get(document, setting)?;
    Ok(json!({"radio": document["radio"], "setting": setting, "value": value}))
}

/// `settingsSet(document, setting, value)`: the edited document, the old and the new value.
pub fn settings_set(document: &Value, setting: &str, value: &Value) -> ApiResult<Value> {
    let mut doc = document.clone();
    let old = edit::settings_set(&mut doc, setting, value)?;
    Ok(json!({"document": doc, "setting": setting, "old": old, "new": value}))
}

// ---- the link of a radio ---------------------------------------------------------------------------------------------------------

/// `linkSettings(radio)`: the serial settings of a radio from `link.serial` of its protocol dictionary, which a transport
/// needs to open a port: `{radio, baud, allowed_bauds, data_bits, parity, stop_bits, flow_control, assert_dtr_rts}`.
pub fn link_settings(radio: &str) -> ApiResult<Value> {
    let spec = jayt_core::spec::spec()?;
    let doc = match radio {
        "ftx1" => &spec.protocol_ftx1,
        "ft3185" => &spec.protocol_ft3185,
        other => {
            return Err(ApiError::request(format!(
                "unknown radio {other:?} (ftx1, ft3185)"
            )))
        }
    };
    let at = |p: &str| {
        doc.pointer(p)
            .cloned()
            .ok_or_else(|| ApiError::new("spec", format!("protocol dictionary: no {p}")))
    };
    Ok(json!({
        "radio": radio,
        "baud": at("/link/serial/baud/default")?,
        "allowed_bauds": at("/link/serial/baud/allowed")?,
        "data_bits": at("/link/serial/data_bits")?,
        "parity": at("/link/serial/parity")?,
        "stop_bits": at("/link/serial/stop_bits/default")?,
        "flow_control": at("/link/serial/flow_control")?,
        "assert_dtr_rts": doc
            .pointer("/link/serial/rts_dtr")
            .and_then(Value::as_str)
            .is_some_and(|t| t.contains("set high")),
    }))
}
