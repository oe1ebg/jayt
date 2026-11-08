//! `jayt.JaytError`: one exception type (ADR 0015) with `kind`, `message`, `offset` and `region`.
//!
//! The class is defined in Python (`jayt/errors.py`) so that it is an ordinary, documented exception; this module
//! only builds instances of it, looked up at the time of the error.

use jayt_core::api::{ApiError, ApiResult};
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

/// An error of `jayt_core::api` as a `JaytError` (the message of a parse error already names region and offset; the
/// attributes carry them as data).
pub fn api_error(py: Python<'_>, e: ApiError) -> PyErr {
    jayt_error(py, e.kind, e.message, e.offset, e.region)
}

/// `ApiResult` to `PyResult`.
pub fn run<T>(py: Python<'_>, r: ApiResult<T>) -> PyResult<T> {
    r.map_err(|e| api_error(py, e))
}
