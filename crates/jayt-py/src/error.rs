//! `jayt.JaytError`: one exception type (ADR 0015) with `kind`, `message`, `offset` and `region`.
//!
//! The class is defined in Python (`jayt/errors.py`) so that it is an ordinary, documented exception; this module
//! only builds instances of it, looked up at the time of the error.

use jayt_core::Error;
use pyo3::prelude::*;

/// A `JaytError` of `kind` with a message and, where the core has them, an offset and a region.
pub fn jayt_error(
    py: Python<'_>,
    kind: &str,
    message: String,
    offset: Option<usize>,
    region: Option<String>,
) -> PyErr {
    let built = py
        .import("jayt.errors")
        .and_then(|m| m.getattr("JaytError"))
        .and_then(|class| class.call1((kind, message.as_str(), offset, region)));
    match built {
        Ok(instance) => PyErr::from_value(instance),
        // (the package is half-imported or broken: say what was meant)
        Err(e) => pyo3::exceptions::PyRuntimeError::new_err(format!("{kind}: {message} ({e})")),
    }
}

/// A caller error: the arguments cannot be served as given.
pub fn request(py: Python<'_>, message: impl Into<String>) -> PyErr {
    jayt_error(py, "request", message.into(), None, None)
}

/// The `kind` of a core error.
fn kind_of(e: &Error) -> &'static str {
    match e {
        Error::Parse { .. } => "parse",
        Error::UnknownFormat(_) => "unknown_format",
        Error::Spec(_) => "spec",
        Error::Document(_) => "document",
        Error::Unsupported(_) => "unsupported",
        Error::TemplateRequired(_) => "template_required",
        Error::MissingCountry(_) => "missing_country",
        Error::Request(_) => "request",
        Error::Json(_) => "json",
    }
}

/// A core error as a `JaytError`.
pub fn core_error(py: Python<'_>, e: &Error) -> PyErr {
    let (offset, region) = e
        .location()
        .map_or((None, None), |l| (Some(l.offset), Some(l.region.clone())));
    // (the message of a parse error already names region and offset; the attributes carry them as data)
    jayt_error(py, kind_of(e), e.to_string(), offset, region)
}

/// `Result` of the core to `PyResult`.
pub fn core<T>(py: Python<'_>, r: jayt_core::Result<T>) -> PyResult<T> {
    r.map_err(|e| core_error(py, &e))
}
