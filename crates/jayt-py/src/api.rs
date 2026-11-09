//! The free functions of the `jayt` package (ADR 0015): bytes in, bytes out, documents as plain data.
//!
//! Each function converts its arguments, calls the one function of `jayt_core::api` that does the work and converts the
//! result. `jayt_core::api` is the implementation both language bindings share; its contract is
//! `spec/dictionary/binding_api.json`, which the tests of this package check.

use std::borrow::Cow;

use jayt_core::api::{self, BuildOptions, Built, ConvertOptions, Template};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict};
use serde_json::Value;

use crate::convert::{from_py, to_py};
use crate::error::{request, run};

type Obj<'py> = Bound<'py, PyAny>;

/// A JSON value as a Python object (the result of an API function).
fn plain<'py>(py: Python<'py>, r: api::ApiResult<Value>) -> PyResult<Obj<'py>> {
    to_py(py, &run(py, r)?)
}

/// The document argument: a dict (any JSON value is accepted here; the core refuses what is not a document).
fn document(arg: &Obj<'_>) -> PyResult<Value> {
    from_py(arg, "document")
}

/// The format of `data` (by content).
#[pyfunction]
pub fn detect<'py>(py: Python<'py>, data: Cow<'_, [u8]>) -> PyResult<Obj<'py>> {
    plain(py, api::detect(&data))
}

/// The findings of the check rules for `data`.
#[pyfunction]
#[pyo3(signature = (data, strict=false))]
pub fn check<'py>(py: Python<'py>, data: Cow<'_, [u8]>, strict: bool) -> PyResult<Obj<'py>> {
    plain(py, api::check(&data, strict))
}

/// The facts of a file.
#[pyfunction]
pub fn info<'py>(py: Python<'py>, data: Cow<'_, [u8]>) -> PyResult<Obj<'py>> {
    plain(py, api::info(&data))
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
    plain(py, api::export_document(&data, lossless, country))
}

/// A template argument: the bytes of a file, or a radio document.
fn template_arg(template: Option<&Obj<'_>>) -> PyResult<Option<Template>> {
    let Some(t) = template.filter(|t| !t.is_none()) else {
        return Ok(None);
    };
    if let Ok(b) = t.extract::<Cow<'_, [u8]>>() {
        return Ok(Some(Template::Bytes(b.into_owned())));
    }
    from_py(t, "template").map(|d| Some(Template::Document(d)))
}

/// A built file: the facts of its check and the bytes under `data`.
fn built<'py>(py: Python<'py>, b: &Built) -> PyResult<Obj<'py>> {
    let out = to_py(py, &b.facts)?;
    out.cast::<PyDict>()?
        .set_item("data", PyBytes::new(py, &b.bytes))?;
    Ok(out)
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
    let doc = self::document(document)?;
    let options = BuildOptions {
        template: template_arg(template)?,
        to: to.map(str::to_owned),
        country: country.map(str::to_owned),
        region: region.map(str::to_owned),
        force,
    };
    built(py, &run(py, api::build(&doc, &options))?)
}

/// Convert a radio document to the other radio; with `to` also build it as a file.
#[pyfunction]
#[pyo3(signature = (document, to_radio, template=None, region=None, to=None, force=false))]
pub fn convert<'py>(
    py: Python<'py>,
    document: &Obj<'py>,
    to_radio: &str,
    template: Option<&Obj<'py>>,
    region: Option<&str>,
    to: Option<&str>,
    force: bool,
) -> PyResult<Obj<'py>> {
    let doc = self::document(document)?;
    let options = ConvertOptions {
        template: template_arg(template)?,
        region: region.map(str::to_owned),
        to: to.map(str::to_owned),
        force,
    };
    let c = run(py, api::convert(&doc, to_radio, &options))?;
    let out = PyDict::new(py);
    out.set_item("document", to_py(py, &c.document)?)?;
    out.set_item("notes", &c.notes)?;
    if let Some(b) = &c.built {
        out.set_item("file", built(py, b)?)?;
    }
    Ok(out.into_any())
}

/// The differences of two files.
#[pyfunction]
pub fn diff<'py>(py: Python<'py>, old: Cow<'_, [u8]>, new: Cow<'_, [u8]>) -> PyResult<Obj<'py>> {
    plain(py, api::diff(&old, &new))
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
    plain(py, api::dump_region(&data, region, decoded))
}

/// The regions of a file: key, name, kind, place, parent and offset space of each.
#[pyfunction]
pub fn regions<'py>(py: Python<'py>, data: Cow<'_, [u8]>) -> PyResult<Obj<'py>> {
    plain(py, api::regions(&data))
}

/// The YAML text of a radio document.
#[pyfunction]
pub fn document_to_yaml(document: &Obj<'_>) -> PyResult<String> {
    Ok(api::document_to_yaml(&self::document(document)?))
}

/// The radio document of a YAML text (JSON is YAML).
#[pyfunction]
pub fn document_from_yaml<'py>(py: Python<'py>, text: &str) -> PyResult<Obj<'py>> {
    plain(py, api::document_from_yaml(text))
}

/// The version of the embedded spec.
#[pyfunction]
pub fn spec_version<'py>(py: Python<'py>) -> PyResult<Obj<'py>> {
    plain(py, api::spec_version())
}

/// The dictionary entries with the key `key`.
#[pyfunction]
#[pyo3(signature = (key, limit=None))]
pub fn dict_lookup<'py>(py: Python<'py>, key: &str, limit: Option<i64>) -> PyResult<Obj<'py>> {
    plain(py, api::dict_lookup(key, limit))
}

/// The dictionary entries that match every word of `query`.
#[pyfunction]
#[pyo3(signature = (query, limit=None))]
pub fn dict_search<'py>(py: Python<'py>, query: &str, limit: Option<i64>) -> PyResult<Obj<'py>> {
    plain(py, api::dict_search(query, limit))
}

/// What a CAT command means.
#[pyfunction]
#[pyo3(signature = (command, radio="FTX-1"))]
pub fn cat_describe<'py>(py: Python<'py>, command: &str, radio: &str) -> PyResult<Obj<'py>> {
    plain(py, api::cat_describe(command, Some(radio)))
}

/// The CTCSS and DCS tone tables.
#[pyfunction]
#[pyo3(signature = (radio=None))]
pub fn tones<'py>(py: Python<'py>, radio: Option<&str>) -> PyResult<Obj<'py>> {
    plain(py, api::tones(radio))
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
    let doc = self::document(document)?;
    let wanted = slots
        .filter(|s| !s.is_none())
        .map(|s| self::slots(py, s))
        .transpose()?;
    plain(py, api::channels_get(&doc, Some(list), wanted.as_deref()))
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
    let doc = self::document(document)?;
    let Value::Object(fields) = from_py(fields, "fields")? else {
        return Err(request(py, "fields must be a dict"));
    };
    plain(py, api::channels_set(&doc, Some(list), slot, &fields))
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
    let doc = self::document(document)?;
    let wanted = self::slots(py, slots)?;
    plain(py, api::channels_delete(&doc, Some(list), &wanted))
}

/// The settings of a document, or one setting at a dotted path.
#[pyfunction]
#[pyo3(signature = (document, setting=None))]
pub fn settings_get<'py>(
    py: Python<'py>,
    document: &Obj<'py>,
    setting: Option<&str>,
) -> PyResult<Obj<'py>> {
    plain(py, api::settings_get(&self::document(document)?, setting))
}

/// Set one setting; returns the old and the new value and the edited document.
#[pyfunction]
pub fn settings_set<'py>(
    py: Python<'py>,
    document: &Obj<'py>,
    setting: &str,
    value: &Obj<'py>,
) -> PyResult<Obj<'py>> {
    let new = from_py(value, "value")?;
    plain(
        py,
        api::settings_set(&self::document(document)?, setting, &new),
    )
}

/// Classify described serial ports: which can be a radio's programming port (pure; opens nothing).
#[pyfunction]
pub fn classify_ports<'py>(py: Python<'py>, ports: &Obj<'py>) -> PyResult<Obj<'py>> {
    plain(py, api::classify_ports(&from_py(ports, "ports")?))
}

/// The lists of a radio's (`"ftx1"` or `"ft3185"`) document that `channels_*` address, from the document schema.
#[pyfunction]
pub fn channel_lists<'py>(py: Python<'py>, radio: &str) -> PyResult<Obj<'py>> {
    plain(py, api::channel_lists(radio))
}

/// The serial settings of a radio (`"ftx1"` or `"ft3185"`) from the embedded spec, for a transport to open its port with.
#[pyfunction]
pub fn link_settings<'py>(py: Python<'py>, radio: &str) -> PyResult<Obj<'py>> {
    plain(py, api::link_settings(radio))
}

/// The error kinds of the contract (`error_kinds` of `spec/dictionary/binding_api.json`), from the embedded spec.
#[pyfunction]
pub fn error_kinds(py: Python<'_>) -> PyResult<Vec<String>> {
    run(py, api::error_kinds())
}
