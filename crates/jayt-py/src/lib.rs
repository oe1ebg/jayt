//! `jayt._jayt`: the native half of the Python package `jayt` (SPEC R13, ADR 0002, 0015).
//!
//! This crate converts types and nothing else: documents between `serde_json::Value` and Python dicts and lists, bytes
//! in and out, errors to `jayt.JaytError`, and the protocol machines of `jayt-core` (read and write path) as opaque
//! objects. The
//! functions are the plain-data API of `jayt_core::api` (contract: `spec/dictionary/binding_api.json`). Every
//! decision (what a file is, what a check finds, which frames a machine may send) is taken in `jayt-core`, from the
//! embedded spec. The package `jayt` (pure Python, `python/jayt/`) re-exports these functions with docstrings and type
//! hints and adds the optional serial transport on `pyserial`.
//!
//! No serial port is opened here. The write machines are dry runs unless `live`, are built only by the core (write-path
//! gate from the embedded spec) and run on a real port nowhere (AGENTS.md "Radio safety").

mod api;
mod convert;
mod error;
mod machines;

use pyo3::prelude::*;

/// The native module of the `jayt` package; import `jayt`, not this module.
#[pymodule]
fn _jayt(m: &Bound<'_, PyModule>) -> PyResult<()> {
    macro_rules! functions {
        ($($f:ident),* $(,)?) => {
            $(m.add_function(wrap_pyfunction!(api::$f, m)?)?;)*
        };
    }
    functions!(
        detect,
        check,
        info,
        export,
        build,
        convert,
        diff,
        dump,
        regions,
        document_to_yaml,
        document_from_yaml,
        spec_version,
        dict_lookup,
        dict_search,
        cat_describe,
        tones,
        channel_lists,
        channels_get,
        channels_set,
        channels_delete,
        settings_get,
        settings_set,
        classify_ports,
        link_settings,
        error_kinds,
    );
    m.add_class::<machines::PyFtx1Identify>()?;
    m.add_class::<machines::PyFtx1Read>()?;
    m.add_class::<machines::PyFt3185Read>()?;
    m.add_class::<machines::PyFtx1Write>()?;
    m.add_class::<machines::PyFt3185Write>()?;
    Ok(())
}
