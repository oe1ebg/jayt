//! The protocol machines of `jayt_core::api::machine` as opaque Python objects (ADR 0004, 0005, 0015).
//!
//! A machine is made only by `jayt_core::api::machine`, from a gate loaded out of the embedded spec: the read machines
//! with a READ-path gate, the write machines (`Ftx1Write`, `Ft3185Write`) with a WRITE-path gate and the opt-ins the
//! caller names (the core refuses a key the write path does not know). A write machine is a dry run unless `live` is
//! set. The methods return lists of plain action dicts; nothing in this module builds a `send` action: they all come
//! out of the core's machine, which has run the frame through its gate. These objects do no I/O; `jayt.serial` refuses
//! to run a write-path machine on a real port.

use std::collections::BTreeMap;

use jayt_core::api::machine::{
    BaudArg, Ft3185WriteOptions, Ftx1WriteOptions, Machine, ReadOptions, Record,
};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyList};

use crate::convert::to_py;
use crate::error::{request, run};

/// One action as a plain dict.
fn record<'py>(py: Python<'py>, r: &Record) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    match r {
        Record::Send { frame, entry } => {
            d.set_item("type", "send")?;
            d.set_item("frame", PyBytes::new(py, frame))?;
            d.set_item("entry", entry)?;
        }
        Record::Wait { seconds } => {
            d.set_item("type", "wait")?;
            d.set_item("seconds", seconds)?;
        }
        Record::SetBaud { baud } => {
            d.set_item("type", "set_baud")?;
            d.set_item("baud", baud)?;
        }
        Record::SaveBackup {
            image,
            ex,
            cat,
            identity,
        } => {
            // (only the FTX-1 write machine asks for one)
            d.set_item("type", "save_backup")?;
            d.set_item("image", PyBytes::new(py, image))?;
            d.set_item("ex", to_py(py, ex)?)?;
            d.set_item("cat", to_py(py, cat)?)?;
            d.set_item("identity", to_py(py, identity)?)?;
        }
        Record::Progress {
            phase,
            unit,
            done,
            total,
        } => {
            d.set_item("type", "progress")?;
            d.set_item("phase", phase)?;
            d.set_item("unit", unit)?;
            d.set_item("done", done)?;
            d.set_item("total", total)?;
        }
        Record::Done {
            status,
            image,
            details,
        } => {
            d.set_item("type", "done")?;
            d.set_item("status", status)?;
            d.set_item("image", image.as_deref().map(|i| PyBytes::new(py, i)))?;
            d.set_item("details", to_py(py, details)?)?;
        }
        Record::Failed {
            status,
            reason,
            gate,
            message,
            details,
        } => {
            d.set_item("type", "failed")?;
            d.set_item("status", status)?;
            d.set_item("reason", reason)?;
            d.set_item("gate", gate)?;
            d.set_item("message", message)?;
            d.set_item("details", to_py(py, details)?)?;
        }
    }
    Ok(d)
}

fn records<'py>(py: Python<'py>, list: &[Record]) -> PyResult<Bound<'py, PyList>> {
    let out = PyList::empty(py);
    for r in list {
        out.append(record(py, r)?)?;
    }
    Ok(out)
}

/// The `baud` argument: none or `"default"`, `"auto"`, or a rate (checked against the radio's rates by the core).
fn baud_arg(py: Python<'_>, baud: Option<&Bound<'_, PyAny>>) -> PyResult<BaudArg> {
    let bad = || request(py, "baud: \"default\", \"auto\" or a rate");
    let Some(b) = baud.filter(|b| !b.is_none()) else {
        return Ok(BaudArg::Default);
    };
    if let Ok(text) = b.extract::<String>() {
        return match text.as_str() {
            "default" => Ok(BaudArg::Default),
            "auto" => Ok(BaudArg::Auto),
            _ => Err(bad()),
        };
    }
    if b.is_instance_of::<PyBool>() {
        return Err(bad());
    }
    b.extract::<u32>().map(BaudArg::Fixed).map_err(|_| bad())
}

/// A machine class: the constructor given, plus `radio`, `open_baud`, `path` and the five event methods of the machine
/// held in `m`. (One `#[pymethods]` block per class: no `multiple-pymethods` feature.)
macro_rules! machine_class {
    ($t:ident, $name:literal, $doc:literal, { $($ctor:tt)* }) => {
        #[doc = $doc]
        #[pyclass(name = $name, module = "jayt", unsendable)]
        pub struct $t {
            m: Machine,
        }

        #[pymethods]
        impl $t {
            $($ctor)*

            /// Begin the sequence; returns the actions that follow.
            fn start<'py>(&mut self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
                records(py, &self.m.start())
            }
            /// Bytes arrived from the radio.
            fn feed<'py>(
                &mut self,
                py: Python<'py>,
                data: std::borrow::Cow<'_, [u8]>,
            ) -> PyResult<Bound<'py, PyList>> {
                records(py, &self.m.feed(&data))
            }
            /// `seconds` have passed since the previous call into the machine.
            fn tick<'py>(&mut self, py: Python<'py>, seconds: f64) -> PyResult<Bound<'py, PyList>> {
                records(py, &run(py, self.m.tick(seconds))?)
            }
            /// The radio has gone.
            fn disconnected<'py>(&mut self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
                records(py, &self.m.disconnected())
            }
            /// The caller stored the backup of a `save_backup` action (only `Ftx1Write` asks for one).
            fn backup_saved<'py>(&mut self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
                records(py, &self.m.backup_saved())
            }
            /// `"ftx1"` or `"ft3185"`.
            #[getter]
            fn radio(&self) -> String {
                self.m.radio().to_owned()
            }
            /// The serial rate to open the port at.
            #[getter]
            fn open_baud(&self) -> u32 {
                self.m.open_baud()
            }
            /// The gate path of the machine: `"read"` or `"write"`.
            #[getter]
            fn path(&self) -> String {
                self.m.path().to_owned()
            }
        }
    };
}

machine_class!(
    PyFtx1Identify,
    "Ftx1Identify",
    "FTX-1 identification: the optional baud search, `ID;`, `VE0;`..`VE5;` and the identity reads.",
    {
        #[new]
        #[pyo3(signature = (baud=None))]
        fn new(py: Python<'_>, baud: Option<&Bound<'_, PyAny>>) -> PyResult<Self> {
            let m = run(py, Machine::ftx1_identify(baud_arg(py, baud)?))?;
            Ok(Self { m })
        }
    }
);

machine_class!(
    PyFtx1Read,
    "Ftx1Read",
    "FTX-1 read: identity, the image (plan `rt`, `adms` or `none`) and the optional EX / CAT / P1 05 reads.",
    {
        #[new]
        #[pyo3(signature = (baud=None, plan="rt", ex_keys=None, opt_ins=None, cat=None, p105=None))]
        fn new(
            py: Python<'_>,
            baud: Option<&Bound<'_, PyAny>>,
            plan: &str,
            ex_keys: Option<Vec<String>>,
            opt_ins: Option<Vec<String>>,
            cat: Option<bool>,
            p105: Option<bool>,
        ) -> PyResult<Self> {
            let options = ReadOptions {
                baud: baud_arg(py, baud)?,
                plan: Some(plan.to_owned()),
                ex_keys: ex_keys.unwrap_or_default(),
                opt_ins: opt_ins.unwrap_or_default(),
                cat,
                p105,
            };
            let m = run(py, Machine::ftx1_read(&options))?;
            Ok(Self { m })
        }
    }
);

machine_class!(
    PyFt3185Read,
    "Ft3185Read",
    "FT-3185 read: the clone receive.",
    {
        #[new]
        fn new(py: Python<'_>) -> PyResult<Self> {
            let m = run(py, Machine::ft3185_read())?;
            Ok(Self { m })
        }
    }
);

machine_class!(
    PyFtx1Write,
    "Ftx1Write",
    "FTX-1 write: a dry run unless `live`; a live write identifies the radio, hands over a full backup (`save_backup`), writes the blocks that differ, restarts the radio, reads back and compares, then sets the EX and CAT items.",
    {
        #[new]
        #[pyo3(signature = (target, *, live=false, backup_dir_given=false, all_blocks=false, pmg=false, opt_ins=None, ex_target=None, cat_target=None, backup_ve0=None, restart_wait=None, restart_limit=None, keys=None, key_seed=None))]
        #[allow(clippy::too_many_arguments)]
        fn new(
            py: Python<'_>,
            target: std::borrow::Cow<'_, [u8]>,
            live: bool,
            backup_dir_given: bool,
            all_blocks: bool,
            pmg: bool,
            opt_ins: Option<Vec<String>>,
            ex_target: Option<BTreeMap<String, String>>,
            cat_target: Option<Vec<String>>,
            backup_ve0: Option<String>,
            restart_wait: Option<f64>,
            restart_limit: Option<f64>,
            keys: Option<Vec<i64>>,
            key_seed: Option<u64>,
        ) -> PyResult<Self> {
            let options = Ftx1WriteOptions {
                target: target.into_owned(),
                live,
                backup_dir_given,
                all_blocks,
                pmg,
                opt_ins: opt_ins.unwrap_or_default(),
                ex_target: ex_target.unwrap_or_default(),
                cat_target: cat_target.unwrap_or_default(),
                backup_ve0,
                restart_wait,
                restart_limit,
                keys: keys.unwrap_or_default(),
                key_seed,
            };
            let m = run(py, Machine::ftx1_write(&options))?;
            Ok(Self { m })
        }
    }
);

machine_class!(
    PyFt3185Write,
    "Ft3185Write",
    "FT-3185 clone write: a dry run unless `live`; refuses a target or backup of the wrong size or model, then answers the radio's requests with slices of the target.",
    {
        #[new]
        #[pyo3(signature = (target, *, live=false, backup=None))]
        fn new(
            py: Python<'_>,
            target: std::borrow::Cow<'_, [u8]>,
            live: bool,
            backup: Option<std::borrow::Cow<'_, [u8]>>,
        ) -> PyResult<Self> {
            let options = Ft3185WriteOptions {
                target: target.into_owned(),
                live,
                backup: backup.map(std::borrow::Cow::into_owned),
            };
            let m = run(py, Machine::ft3185_write(&options))?;
            Ok(Self { m })
        }
    }
);
