//! The free functions of the `jayt` package (ADR 0015): bytes in, bytes out, documents as plain data.
//!
//! Each function converts its arguments, calls the one function of `jayt-core` that does the work and converts the
//! result; the shape of a result is the one the CLI's `--json` output (and the MCP tool of the same name) carries. The
//! only decision made here is the one the CLI makes in `write_checked`: a built file with check errors is refused
//! unless `force` (R10).

use std::borrow::Cow;

use jayt_core::{ExportMode, ExportOptions, ImportOptions, Severity};
use pyo3::prelude::*;
use pyo3::types::PyBytes;
use serde_json::{json, Map, Value};

use crate::convert::{from_py, to_py};
use crate::error::{core, jayt_error, request};

type Obj<'py> = Bound<'py, PyAny>;

/// A serialisable core value as a Python object.
fn plain<'py, T: serde::Serialize>(py: Python<'py>, v: &T) -> PyResult<Obj<'py>> {
    let value =
        serde_json::to_value(v).map_err(|e| jayt_error(py, "json", e.to_string(), None, None))?;
    to_py(py, &value)
}

fn country_number(py: Python<'_>, country: Option<&str>) -> PyResult<Option<i64>> {
    country
        .map(|c| core(py, jayt_core::normalise::country_by_name(c)))
        .transpose()
}

/// The format of `data` (by content).
#[pyfunction]
pub fn detect<'py>(py: Python<'py>, data: Cow<'_, [u8]>) -> PyResult<Obj<'py>> {
    let d = core(py, jayt_core::detect(&data))?;
    plain(py, &d)
}

/// The findings of the check rules for `data`.
#[pyfunction]
#[pyo3(signature = (data, strict=false))]
pub fn check<'py>(py: Python<'py>, data: Cow<'_, [u8]>, strict: bool) -> PyResult<Obj<'py>> {
    let report = core(py, jayt_core::check_report(&data))?;
    let mut v = serde_json::to_value(&report)
        .map_err(|e| jayt_error(py, "json", e.to_string(), None, None))?;
    // `ok` is the CLI's exit status 0: no error finding (with `strict`, no finding at all)
    let ok = report.errors() == 0 && !(strict && !report.findings.is_empty());
    v["ok"] = Value::Bool(ok);
    to_py(py, &v)
}

/// The facts of a file.
#[pyfunction]
pub fn info<'py>(py: Python<'py>, data: Cow<'_, [u8]>) -> PyResult<Obj<'py>> {
    let facts = core(py, jayt_core::parse(&data).and_then(|p| p.info()))?;
    to_py(py, &facts)
}

/// The radio document of a file.
#[pyfunction]
#[pyo3(signature = (data, lossless=false, country=None))]
pub fn export<'py>(
    py: Python<'py>,
    data: Cow<'_, [u8]>,
    lossless: bool,
    country: Option<&str>,
) -> PyResult<Obj<'py>> {
    let country = country_number(py, country)?;
    let mode = if lossless {
        ExportMode::Lossless
    } else {
        ExportMode::Plain
    };
    let doc = core(
        py,
        jayt_core::parse(&data).and_then(|p| p.export(ExportOptions { mode, country })),
    )?;
    to_py(py, &doc)
}

/// A template argument: the bytes of a file, or a radio document (as its JSON text).
fn template_bytes(py: Python<'_>, template: Option<&Obj<'_>>) -> PyResult<Option<Vec<u8>>> {
    let Some(t) = template.filter(|t| !t.is_none()) else {
        return Ok(None);
    };
    if let Ok(b) = t.extract::<Cow<'_, [u8]>>() {
        return Ok(Some(b.into_owned()));
    }
    let doc = from_py(t, "template")?;
    serde_json::to_vec(&doc)
        .map(Some)
        .map_err(|e| jayt_error(py, "json", e.to_string(), None, None))
}

/// Build the bytes of a file from a document; the result is checked and refused on errors unless `force`.
#[pyfunction]
#[pyo3(signature = (document, template=None, to=None, country=None, region=None, force=false))]
pub fn build<'py>(
    py: Python<'py>,
    document: &Obj<'py>,
    template: Option<&Obj<'py>>,
    to: Option<&str>,
    country: Option<&str>,
    region: Option<&str>,
    force: bool,
) -> PyResult<Obj<'py>> {
    let doc = from_py(document, "document")?;
    let country = country_number(py, country)?.and_then(|c| u32::try_from(c).ok());
    let options = ImportOptions {
        to: to.map(str::to_owned),
        template: template_bytes(py, template)?,
        country,
        region: region.map(str::to_owned),
    };
    let (bytes, notes) = core(py, jayt_core::import_with_notes(&doc, options))?;
    built(py, bytes, notes, force)
}

/// The R10 gate on a built file, then the result record (`data`, `bytes`, `errors`, `warnings`, `notes`).
fn built<'py>(
    py: Python<'py>,
    bytes: Vec<u8>,
    notes: Vec<String>,
    force: bool,
) -> PyResult<Obj<'py>> {
    let (report, check_failed) = match jayt_core::check_report(&bytes) {
        Ok(r) => (r, None),
        Err(e) => (jayt_core::Report::default(), Some(e.to_string())),
    };
    if let Some(msg) = &check_failed {
        if !force {
            return Err(jayt_error(
                py,
                "refused",
                format!(
                    "the built file could not be checked ({msg}); pass force=True to get it anyway"
                ),
                None,
                None,
            ));
        }
    }
    if report.errors() > 0 && !force {
        let lines: Vec<String> = report
            .findings
            .iter()
            .filter(|f| f.severity == Severity::Error)
            .map(|f| format!("{} [{}] in {}: {}", f.code, f.rule, f.region, f.message))
            .collect();
        return Err(jayt_error(
            py,
            "refused",
            format!(
                "the built file has {} check error(s); pass force=True to get it anyway:\n{}",
                report.errors(),
                lines.join("\n")
            ),
            None,
            None,
        ));
    }
    let out = pyo3::types::PyDict::new(py);
    out.set_item("data", PyBytes::new(py, &bytes))?;
    out.set_item("bytes", bytes.len())?;
    out.set_item(
        "errors",
        report.errors() + usize::from(check_failed.is_some()),
    )?;
    out.set_item("warnings", report.warnings())?;
    out.set_item("notes", &notes)?;
    if let Some(msg) = check_failed {
        out.set_item("check_failed", msg)?;
    }
    Ok(out.into_any())
}

/// A template of `convert`: a radio document, or the bytes of any file jayt can export (taken as its lossless document).
fn convert_template(py: Python<'_>, template: Option<&Obj<'_>>) -> PyResult<Option<Value>> {
    let Some(t) = template.filter(|t| !t.is_none()) else {
        return Ok(None);
    };
    let Ok(bytes) = t.extract::<Cow<'_, [u8]>>() else {
        return from_py(t, "template").map(Some);
    };
    match jayt_core::yaml::sniff_document(&bytes) {
        Some(Ok(v)) if v.get("radio").is_some() => return Ok(Some(v)),
        Some(Err(e)) => return Err(crate::error::core_error(py, &e)),
        _ => {}
    }
    let doc = core(
        py,
        jayt_core::parse(&bytes).and_then(|p| {
            p.export(ExportOptions {
                mode: ExportMode::Lossless,
                country: None,
            })
        }),
    )?;
    Ok(Some(doc))
}

/// Convert a radio document to the other radio.
#[pyfunction]
#[pyo3(signature = (document, to_radio, template=None, region=None))]
pub fn convert<'py>(
    py: Python<'py>,
    document: &Obj<'py>,
    to_radio: &str,
    template: Option<&Obj<'py>>,
    region: Option<&str>,
) -> PyResult<Obj<'py>> {
    let doc = from_py(document, "document")?;
    if let Some(r) = region {
        core(py, jayt_core::defaults::region_name(r))?;
    }
    let tpl = convert_template(py, template)?;
    let c = core(
        py,
        jayt_core::convert::convert(&doc, to_radio, tpl.as_ref()),
    )?;
    to_py(py, &json!({"document": c.fragment, "notes": c.notes}))
}

/// The differences of two files.
#[pyfunction]
pub fn diff<'py>(py: Python<'py>, old: Cow<'_, [u8]>, new: Cow<'_, [u8]>) -> PyResult<Obj<'py>> {
    let (a, b) = (
        core(py, jayt_core::parse(&old))?,
        core(py, jayt_core::parse(&new))?,
    );
    let report = core(py, jayt_core::diff::diff(&a, &b))?;
    let mut v = serde_json::to_value(&report)
        .map_err(|e| jayt_error(py, "json", e.to_string(), None, None))?;
    v["differs"] = report.differs().into();
    to_py(py, &v)
}

/// One region of a file: its bytes as hex, or its decoded fields.
#[pyfunction]
#[pyo3(signature = (data, region, decoded=false))]
pub fn dump<'py>(
    py: Python<'py>,
    data: Cow<'_, [u8]>,
    region: &str,
    decoded: bool,
) -> PyResult<Obj<'py>> {
    let parsed = core(py, jayt_core::parse(&data))?;
    let v = if decoded {
        core(py, jayt_core::dump::decoded(&parsed, region))?
    } else {
        let d = core(py, jayt_core::dump::find_region(&parsed, region))?;
        jayt_core::dump::dump_json(&d)
    };
    to_py(py, &v)
}

/// The YAML text of a radio document.
#[pyfunction]
pub fn document_to_yaml(document: &Obj<'_>) -> PyResult<String> {
    let doc = from_py(document, "document")?;
    Ok(jayt_core::yaml::document_to_yaml(&doc))
}

/// The radio document of a YAML text (JSON is YAML).
#[pyfunction]
pub fn document_from_yaml<'py>(py: Python<'py>, text: &str) -> PyResult<Obj<'py>> {
    let doc = core(py, jayt_core::yaml::document_from_yaml(text))?;
    to_py(py, &doc)
}

/// The version of the embedded spec.
#[pyfunction]
pub fn spec_version<'py>(py: Python<'py>) -> PyResult<Obj<'py>> {
    to_py(py, &core(py, jayt_core::lookup::spec_version())?)
}

/// The shared limit of the look-ups: 20 by default, between 1 and 200 (as the MCP tools).
fn limit(n: Option<i64>) -> usize {
    n.map_or(20, |n| usize::try_from(n).unwrap_or(200).clamp(1, 200))
}

/// The dictionary entries with the key `key`.
#[pyfunction]
#[pyo3(signature = (key, limit=None))]
pub fn dict_lookup<'py>(py: Python<'py>, key: &str, limit: Option<i64>) -> PyResult<Obj<'py>> {
    let hits = core(py, jayt_core::lookup::dict_lookup(key, self::limit(limit)))?;
    to_py(py, &json!({"count": hits.len(), "entries": hits}))
}

/// The dictionary entries that match every word of `query`.
#[pyfunction]
#[pyo3(signature = (query, limit=None))]
pub fn dict_search<'py>(py: Python<'py>, query: &str, limit: Option<i64>) -> PyResult<Obj<'py>> {
    let s = core(
        py,
        jayt_core::lookup::dict_search(query, self::limit(limit)),
    )?;
    to_py(
        py,
        &json!({"total": s.total, "shown": s.hits.len(), "hits": s.hits}),
    )
}

/// What a CAT command means.
#[pyfunction]
#[pyo3(signature = (command, radio="FTX-1"))]
pub fn cat_describe<'py>(py: Python<'py>, command: &str, radio: &str) -> PyResult<Obj<'py>> {
    to_py(
        py,
        &core(py, jayt_core::lookup::cat_describe(command, radio))?,
    )
}

/// The CTCSS and DCS tone tables.
#[pyfunction]
#[pyo3(signature = (radio=None))]
pub fn tones<'py>(py: Python<'py>, radio: Option<&str>) -> PyResult<Obj<'py>> {
    to_py(py, &core(py, jayt_core::lookup::tones(radio))?)
}

fn slots(py: Python<'_>, slots: &Obj<'_>) -> PyResult<Vec<i64>> {
    slots
        .try_iter()
        .and_then(|it| it.map(|s| s.and_then(|s| s.extract::<i64>())).collect())
        .map_err(|_| request(py, "slots must be a list of integers"))
}

/// The entries of a channel list (all, or those in `slots`).
#[pyfunction]
#[pyo3(signature = (document, list="channels", slots=None))]
pub fn channels_get<'py>(
    py: Python<'py>,
    document: &Obj<'py>,
    list: &str,
    slots: Option<&Obj<'py>>,
) -> PyResult<Obj<'py>> {
    let doc = from_py(document, "document")?;
    let wanted = slots
        .filter(|s| !s.is_none())
        .map(|s| self::slots(py, s))
        .transpose()?;
    let entries = core(
        py,
        jayt_core::edit::channels_get(&doc, list, wanted.as_deref()),
    )?;
    to_py(
        py,
        &json!({"radio": doc["radio"], "list": list, "count": entries.len(), "entries": entries}),
    )
}

/// Set fields of the entry in `slot`; returns what changed and the edited document.
#[pyfunction]
#[pyo3(signature = (document, slot, fields, list="channels"))]
pub fn channels_set<'py>(
    py: Python<'py>,
    document: &Obj<'py>,
    slot: i64,
    fields: &Obj<'py>,
    list: &str,
) -> PyResult<Obj<'py>> {
    let mut doc = from_py(document, "document")?;
    let Value::Object(fields) = from_py(fields, "fields")? else {
        return Err(request(py, "fields must be a dict"));
    };
    let o = core(
        py,
        jayt_core::edit::channels_set(&mut doc, list, slot, &fields),
    )?;
    to_py(
        py,
        &json!({"list": list, "slot": slot, "created": o.created, "changed": o.changed, "document": doc}),
    )
}

/// Remove the entries in `slots`; returns how many and the edited document.
#[pyfunction]
#[pyo3(signature = (document, slots, list="channels"))]
pub fn channels_delete<'py>(
    py: Python<'py>,
    document: &Obj<'py>,
    slots: &Obj<'py>,
    list: &str,
) -> PyResult<Obj<'py>> {
    let mut doc = from_py(document, "document")?;
    let wanted = self::slots(py, slots)?;
    let gone = core(
        py,
        jayt_core::edit::channels_delete(&mut doc, list, &wanted),
    )?;
    to_py(
        py,
        &json!({"list": list, "removed": gone.len(), "slots": wanted, "document": doc}),
    )
}

/// The settings of a document, or one setting at a dotted path.
#[pyfunction]
#[pyo3(signature = (document, setting=None))]
pub fn settings_get<'py>(
    py: Python<'py>,
    document: &Obj<'py>,
    setting: Option<&str>,
) -> PyResult<Obj<'py>> {
    let doc = from_py(document, "document")?;
    let value = core(py, jayt_core::edit::settings_get(&doc, setting))?;
    to_py(
        py,
        &json!({"radio": doc["radio"], "setting": setting, "value": value}),
    )
}

/// Set one setting; returns the old and the new value and the edited document.
#[pyfunction]
pub fn settings_set<'py>(
    py: Python<'py>,
    document: &Obj<'py>,
    setting: &str,
    value: &Obj<'py>,
) -> PyResult<Obj<'py>> {
    let mut doc = from_py(document, "document")?;
    let new = from_py(value, "value")?;
    let old = core(py, jayt_core::edit::settings_set(&mut doc, setting, &new))?;
    to_py(
        py,
        &json!({"setting": setting, "old": old, "new": new, "document": doc}),
    )
}

/// The field of a port description, `None` when absent.
fn field<'a>(port: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    port.get(key).filter(|v| !v.is_null())
}

/// Classify enumerated serial ports: which can be a radio's programming port (pure; opens nothing).
#[pyfunction]
pub fn classify_ports<'py>(py: Python<'py>, ports: &Obj<'py>) -> PyResult<Obj<'py>> {
    let Value::Array(list) = from_py(ports, "ports")? else {
        return Err(request(py, "ports must be a list of dicts"));
    };
    let links: Vec<jayt_serial::link::Link> = jayt_serial::link::Radio::ALL
        .into_iter()
        .filter_map(|r| jayt_serial::link::Link::for_radio(r).ok())
        .collect();
    let mut infos = Vec::new();
    for p in &list {
        let Some(p) = p.as_object() else {
            return Err(request(py, "ports must be a list of dicts"));
        };
        let num = |k: &str| field(p, k).and_then(Value::as_u64);
        let text = |k: &str| field(p, k).and_then(Value::as_str).map(str::to_owned);
        let (vid, pid) = (
            num("vid").and_then(|n| u16::try_from(n).ok()),
            num("pid").and_then(|n| u16::try_from(n).ok()),
        );
        infos.push(jayt_serial::PortInfo {
            name: text("name").ok_or_else(|| request(py, "a port needs a name"))?,
            kind: match field(p, "kind").and_then(Value::as_str) {
                Some("usb") => "usb",
                Some("pci") => "pci",
                Some("bluetooth") => "bluetooth",
                _ => "unknown",
            },
            vid,
            pid,
            manufacturer: text("manufacturer"),
            product: text("product"),
            interface: num("interface").and_then(|n| u8::try_from(n).ok()),
            radios: links
                .iter()
                .filter(|l| Some(l.vid) == vid && Some(l.pid) == pid)
                .map(|l| l.radio.key())
                .collect(),
        });
    }
    let out: Vec<Value> = jayt_serial::classify::classify(infos, &links)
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
        .collect();
    to_py(py, &Value::Array(out))
}

/// The serial settings of a radio (`"ftx1"` or `"ft3185"`) from the embedded spec, for a transport to open its port with.
#[pyfunction]
pub fn link_settings<'py>(py: Python<'py>, radio: &str) -> PyResult<Obj<'py>> {
    use jayt_serial::link::{FlowControl, Link, Parity, Radio};
    let r = Radio::parse(radio)
        .ok_or_else(|| request(py, format!("unknown radio {radio:?} (ftx1, ft3185)")))?;
    let l = Link::for_radio(r).map_err(|e| jayt_error(py, "spec", e.to_string(), None, None))?;
    to_py(
        py,
        &json!({
            "radio": r.key(),
            "radio_name": l.radio_name,
            "default_baud": l.default_baud,
            "allowed_bauds": l.allowed_bauds,
            "data_bits": l.data_bits,
            "parity": match l.parity { Parity::None => "none", Parity::Even => "even", Parity::Odd => "odd" },
            "stop_bits": l.stop_bits,
            "flow_control": match l.flow_control {
                FlowControl::None => "none",
                FlowControl::Software => "software",
                FlowControl::Hardware => "hardware",
            },
            "assert_dtr_rts": l.assert_dtr_rts,
        }),
    )
}
