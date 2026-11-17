//! The plain-data API of the language bindings (ADR 0015, `spec/dictionary/binding_api.json`): bytes and JSON values in,
//! JSON values and bytes out, errors as [`ApiError`].
//!
//! This is the one implementation behind the Python package and the JavaScript package; each binding only converts its
//! language's values to and from the types here. Nothing here decides anything the core does not decide: the module
//! gathers what the command-line tool does around the core calls (the check of a built file and its refusal, the `ok` of
//! a check, the notes, the limits of the look-ups) so that every language gets the same answer. The contract of the API
//! (function names, arguments, result keys, error kinds) is the spec file named above, which both bindings' tests check.
//!
//! [`machine`] holds the read-path protocol machines in the same plain form. Nothing in this module opens a port.

pub mod machine;

#[cfg(test)]
mod tests;

use serde_json::{json, Map, Value};

use crate::link::{Link, Radio};
use crate::ports::{self, PortInfo};
use crate::{
    check_with, convert as core_convert, diff as core_diff, dump, edit, lookup, normalise, yaml,
    CheckOptions, ExportMode, ExportOptions, ImportOptions, Parsed, Report, Severity,
};

/// An error as the bindings carry it: a kind (one of `error_kinds` of the contract), the message and, where the core has
/// them, the offset and the region of a parse error.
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

impl From<crate::Error> for ApiError {
    fn from(e: crate::Error) -> ApiError {
        use crate::Error as E;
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

impl From<crate::protocol::GateError> for ApiError {
    fn from(e: crate::protocol::GateError) -> ApiError {
        use crate::protocol::GateError as G;
        let kind = match &e {
            G::UnknownRadio(_) | G::UnknownOptIn(..) => "request",
            _ => "spec",
        };
        ApiError::new(kind, e.to_string())
    }
}

impl From<crate::link::LinkError> for ApiError {
    fn from(e: crate::link::LinkError) -> ApiError {
        use crate::link::LinkError as L;
        match e {
            L::Spec(_) => ApiError::new("spec", e.to_string()),
            L::Baud(..) => ApiError::request(e.to_string()),
        }
    }
}

fn to_value<T: serde::Serialize>(v: &T) -> ApiResult<Value> {
    serde_json::to_value(v).map_err(|e| ApiError::new("json", e.to_string()))
}

/// The error kinds of the contract (`error_kinds` of `binding_api.json`).
pub fn error_kinds() -> ApiResult<Vec<String>> {
    Ok(crate::spec::dictionary("binding_api.json")?
        .get("error_kinds")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|k| k.get("name").and_then(Value::as_str).map(str::to_owned))
        .collect())
}

// ---- files -------------------------------------------------------------------------------------------------------------

/// `detect(data)`: the `Detected` record (`format`, `layout`, `radio`, `size`, `image_state`, `sd_kind`, `notes`).
pub fn detect(bytes: &[u8]) -> ApiResult<Value> {
    to_value(&crate::detect(bytes)?)
}

/// `check(data, strict)`: the report of the check (`format`, `findings`, `notes`) and `ok` (no error finding; with
/// `strict`, no finding at all). Findings are data: a file with errors is not an `Err`.
pub fn check(bytes: &[u8], strict: bool) -> ApiResult<Value> {
    let report = check_with(bytes, &CheckOptions::default())?;
    let ok = report.errors() == 0 && !(strict && !report.findings.is_empty());
    let mut v = to_value(&report)?;
    v["ok"] = ok.into();
    Ok(v)
}

fn parse(bytes: &[u8]) -> ApiResult<Parsed> {
    Ok(crate::parse(bytes)?)
}

/// `info(data)`: the facts of the file.
pub fn info(bytes: &[u8]) -> ApiResult<Value> {
    Ok(parse(bytes)?.info()?)
}

fn country(name: Option<&str>) -> ApiResult<Option<i64>> {
    Ok(name.map(normalise::country_by_name).transpose()?)
}

/// `export(data, lossless, country)`: the radio document of a file.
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

/// `dump(data, region, decoded)`: the region as `{region, name, kind, format, offset, size, note, hex}`, or with
/// `decoded` the decoded values of the region.
pub fn dump_region(bytes: &[u8], region: &str, decoded: bool) -> ApiResult<Value> {
    let p = parse(bytes)?;
    if decoded {
        return Ok(dump::decoded(&p, region)?);
    }
    Ok(dump::dump_json(&dump::find_region(&p, region)?))
}

/// `regions(data)`: the regions of the file (`key`, `name`, `kind`, `format`, `offset`, `size`, `parent`, `space`, `note`).
pub fn regions(bytes: &[u8]) -> ApiResult<Value> {
    Ok(dump::regions_json(&parse(bytes)?)?)
}

/// `diff(old, new)`: the report of the comparison with `differs`.
pub fn diff(old: &[u8], new: &[u8]) -> ApiResult<Value> {
    let report = core_diff::diff(&parse(old)?, &parse(new)?)?;
    let mut v = to_value(&report)?;
    v["differs"] = report.differs().into();
    Ok(v)
}

// ---- build and convert ---------------------------------------------------------------------------------------------------

/// A template: the bytes of a file (or of a serialised document), or a radio document.
#[derive(Debug, Clone)]
pub enum Template {
    Document(Value),
    Bytes(Vec<u8>),
}

impl Template {
    /// The bytes a build takes as its template: a file as it is, a document as its JSON text.
    fn build_bytes(&self) -> ApiResult<Vec<u8>> {
        match self {
            Template::Bytes(b) => Ok(b.clone()),
            Template::Document(d) => serde_json::to_vec(d).map_err(ApiError::from),
        }
    }
}

impl From<serde_json::Error> for ApiError {
    fn from(e: serde_json::Error) -> ApiError {
        ApiError::new("json", e.to_string())
    }
}

/// The options of `build`.
#[derive(Debug, Clone, Default)]
pub struct BuildOptions {
    pub template: Option<Template>,
    pub to: Option<String>,
    pub country: Option<String>,
    pub region: Option<String>,
    pub force: bool,
}

/// A built file: the bytes and the facts of its check.
#[derive(Debug, Clone, PartialEq)]
pub struct Built {
    pub bytes: Vec<u8>,
    /// `{bytes, errors, warnings, notes, findings}` and, when the check could not run on the built bytes,
    /// `check_failed`. The bytes themselves (`data` of the contract) are added by the binding.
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
    checked: crate::Result<Report>,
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
        "bytes": bytes.len(),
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
        template: o.template.as_ref().map(Template::build_bytes).transpose()?,
        country,
        region: o.region.clone(),
    })
}

/// `build(document, ...)`: the file of a radio document (the CLI's `import`), checked before it is returned.
pub fn build(document: &Value, options: &BuildOptions) -> ApiResult<Built> {
    let (bytes, notes) = crate::import_with_notes(document, import_options(options)?)?;
    let checked = crate::check_report(&bytes);
    gate_built(bytes, notes, options.force, checked)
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

/// `convert(document, to_radio, ...)`: cross-radio conversion of a radio document; with `to` also the built file.
pub fn convert(document: &Value, to_radio: &str, options: &ConvertOptions) -> ApiResult<Converted> {
    if let Some(r) = &options.region {
        crate::defaults::region_name(r)?;
    }
    let template_doc = match &options.template {
        None => None,
        Some(Template::Document(d)) => Some(d.clone()),
        Some(Template::Bytes(b)) => Some(document_of(b)?),
    };
    let result = core_convert::convert(document, to_radio, template_doc.as_ref())?;
    let built = match &options.to {
        None => None,
        Some(to) => {
            // the template (a file or a document) also supplies what the converted document lacks
            let (bytes, build_notes) = crate::import_with_notes(
                &result.fragment,
                ImportOptions {
                    to: Some(to.clone()),
                    template: options
                        .template
                        .as_ref()
                        .map(Template::build_bytes)
                        .transpose()?,
                    country: None,
                    region: options.region.clone(),
                },
            )?;
            let notes: Vec<String> = result.notes.iter().chain(&build_notes).cloned().collect();
            let checked = crate::check_report(&bytes);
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

/// The shared limit of the look-ups: an integer clamped to 1 to 200, 20 when absent (as the MCP tools).
fn clamp(limit: Option<i64>) -> usize {
    limit.map_or(DEFAULT_LIMIT, |n| {
        usize::try_from(n.clamp(1, MAX_LIMIT as i64)).unwrap_or(MAX_LIMIT)
    })
}

pub fn spec_version() -> ApiResult<Value> {
    Ok(lookup::spec_version()?)
}

pub fn dict_lookup(key: &str, limit: Option<i64>) -> ApiResult<Value> {
    let hits = lookup::dict_lookup(key, clamp(limit))?;
    Ok(json!({"count": hits.len(), "entries": hits}))
}

pub fn dict_search(query: &str, limit: Option<i64>) -> ApiResult<Value> {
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

/// `channel_lists(radio)`: the lists of a radio's document whose entries `channels_*` can read and edit, from the schema.
pub fn channel_lists(radio: &str) -> ApiResult<Value> {
    let r = radio_of(radio)?;
    let radio = Link::for_radio(r)?.radio_name;
    let lists: Vec<Value> = edit::lists(&radio)?
        .iter()
        .map(|l| {
            json!({"list": l.name, "address": l.address.name(), "fixed_size": l.fixed_size,
                   "create": l.create, "delete": l.delete})
        })
        .collect();
    Ok(json!({"radio": radio, "lists": lists}))
}

/// `channels_get(document, list, slots)`: `{radio, list, count, entries}`.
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

/// `channels_set(document, slot, fields, list)`: the edited document and `{created, changed}`.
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

/// `channels_delete(document, slots, list)`: the edited document and the number of entries removed.
pub fn channels_delete(document: &Value, list: Option<&str>, slots: &[i64]) -> ApiResult<Value> {
    let list = list_name(list);
    let mut doc = document.clone();
    let gone = edit::channels_delete(&mut doc, list, slots)?;
    Ok(json!({"document": doc, "list": list, "removed": gone.len(), "slots": slots}))
}

/// `settings_get(document, setting)`: `{radio, setting, value}`.
pub fn settings_get(document: &Value, setting: Option<&str>) -> ApiResult<Value> {
    let value = edit::settings_get(document, setting)?;
    Ok(json!({"radio": document["radio"], "setting": setting, "value": value}))
}

/// `settings_set(document, setting, value)`: the edited document, the old and the new value.
pub fn settings_set(document: &Value, setting: &str, value: &Value) -> ApiResult<Value> {
    let mut doc = document.clone();
    let old = edit::settings_set(&mut doc, setting, value)?;
    Ok(json!({"document": doc, "setting": setting, "old": old, "new": value}))
}

// ---- the link of a radio and the serial ports ----------------------------------------------------------------------------------------

/// The radio of a `ftx1` / `ft3185` key.
pub fn radio_of(key: &str) -> ApiResult<Radio> {
    Radio::parse(key)
        .ok_or_else(|| ApiError::request(format!("unknown radio {key:?} (ftx1, ft3185)")))
}

/// `link_settings(radio)`: the serial settings of a radio from `link.serial` of its protocol dictionary, which a
/// transport needs to open a port, and `usb_ids` (`{vid, pid}`, from `link.transport`) to filter a port dialog by.
pub fn link_settings(radio: &str) -> ApiResult<Value> {
    let r = radio_of(radio)?;
    let l = Link::for_radio(r)?;
    Ok(json!({
        "radio": r.key(),
        "radio_name": l.radio_name,
        "default_baud": l.default_baud,
        "allowed_bauds": l.allowed_bauds,
        "data_bits": l.data_bits,
        "parity": l.parity.key(),
        "stop_bits": l.stop_bits,
        "flow_control": l.flow_control.key(),
        "assert_dtr_rts": l.assert_dtr_rts,
        "usb_ids": {"vid": l.vid, "pid": l.pid},
    }))
}

/// A port description of the caller: an object with a `name` and, where known, `kind`, `vid`, `pid`, `manufacturer`,
/// `product` and `interface`.
fn port_of(v: &Value, links: &[Link]) -> ApiResult<PortInfo> {
    let bad = || ApiError::request("ports must be a list of objects with a name");
    let p = v.as_object().ok_or_else(bad)?;
    let field = |k: &str| p.get(k).filter(|v| !v.is_null());
    let number = |k: &str| field(k).and_then(Value::as_u64);
    let text = |k: &str| field(k).and_then(Value::as_str).map(str::to_owned);
    let (vid, pid) = (
        number("vid").and_then(|n| u16::try_from(n).ok()),
        number("pid").and_then(|n| u16::try_from(n).ok()),
    );
    Ok(PortInfo {
        name: text("name").ok_or_else(bad)?,
        kind: match field("kind").and_then(Value::as_str) {
            Some("usb") => "usb",
            Some("pci") => "pci",
            Some("bluetooth") => "bluetooth",
            _ => "unknown",
        },
        vid,
        pid,
        manufacturer: text("manufacturer"),
        product: text("product"),
        interface: number("interface").and_then(|n| u8::try_from(n).ok()),
        radios: ports::radios_of(links, vid, pid),
    })
}

/// `classify_ports(ports)`: which of the described serial ports can be a radio's programming port (pure: opens
/// nothing).
pub fn classify_ports(list: &Value) -> ApiResult<Value> {
    let Some(list) = list.as_array() else {
        return Err(ApiError::request(
            "ports must be a list of objects with a name",
        ));
    };
    let links = ports::all_links();
    let infos = list
        .iter()
        .map(|p| port_of(p, &links))
        .collect::<ApiResult<Vec<_>>>()?;
    Ok(Value::Array(
        ports::classify(infos, &links)
            .into_iter()
            .map(|c| {
                json!({
                    "name": c.port.name,
                    "kind": c.port.kind,
                    "vid": c.port.vid,
                    "pid": c.port.pid,
                    "manufacturer": c.port.manufacturer,
                    "product": c.port.product,
                    "interface": c.port.interface,
                    "radios": c.port.radios,
                    "class": c.class.key(),
                    "offered": c.class.is_offered(),
                    "radio": c.radio.map(|r| r.key()),
                    "radio_name": c.radio_name,
                    "role": c.role,
                    "role_text": c.role_text(),
                    "reason": c.reason,
                })
            })
            .collect(),
    ))
}
