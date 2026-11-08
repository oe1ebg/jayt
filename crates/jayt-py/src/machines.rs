//! The read-path protocol machines of `jayt-core` as opaque Python objects (ADR 0004, 0005, 0015).
//!
//! A machine is made only here, from a gate loaded for the READ path out of the embedded spec; no write machine is
//! exposed in this build (the write path arrives with M5 and the owner's go). The methods return lists of plain action
//! dicts; nothing in this module builds a `send` action: they all come out of the core's machine, which has run the
//! frame through its gate.

use std::collections::BTreeSet;
use std::time::Duration;

use jayt_core::protocol::gate::{Gate, Path};
use jayt_core::protocol::session::{
    Action, BaudMode, Ft3185Read, Ftx1Identify, Ftx1Read, Ftx1ReadConfig, Machine, ReadPlan,
};
use jayt_serial::link::{Link, Radio};
use jayt_serial::live::{parse_baud, ReadRequest, Request};
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyDict, PyList};

use crate::convert::to_py;
use crate::error::{core, jayt_error, request};

/// One action as a plain dict.
fn action<'py>(py: Python<'py>, a: &Action) -> PyResult<Bound<'py, PyDict>> {
    let d = PyDict::new(py);
    match a {
        Action::Send(s) => {
            d.set_item("type", "send")?;
            d.set_item("frame", PyBytes::new(py, s.frame()))?;
            d.set_item("entry", s.entry())?;
        }
        Action::Wait(t) => {
            d.set_item("type", "wait")?;
            d.set_item("seconds", t.as_secs_f64())?;
        }
        Action::SetBaud(rate) => {
            d.set_item("type", "set_baud")?;
            d.set_item("baud", rate)?;
        }
        Action::SaveBackup(b) => {
            // (only a write machine asks for one; no machine of this build does)
            d.set_item("type", "save_backup")?;
            d.set_item("image", PyBytes::new(py, &b.image))?;
            d.set_item("ex", &b.ex)?;
            d.set_item("cat", &b.cat)?;
            d.set_item("identity", to_py(py, &b.identity.to_value())?)?;
        }
        Action::Progress(p) => {
            d.set_item("type", "progress")?;
            d.set_item("phase", p.phase)?;
            d.set_item("unit", p.unit)?;
            d.set_item("done", p.done)?;
            d.set_item("total", p.total)?;
        }
        Action::Done(done) => {
            d.set_item("type", "done")?;
            d.set_item("status", done.status.as_str())?;
            d.set_item("image", done.image.as_deref().map(|i| PyBytes::new(py, i)))?;
            d.set_item("details", to_py(py, &done.details.to_value())?)?;
        }
        Action::Failed(f) => {
            d.set_item("type", "failed")?;
            d.set_item("status", f.failure.status())?;
            d.set_item("reason", f.failure.reason())?;
            let gate = match &f.failure {
                jayt_core::protocol::session::Failure::Refused { gate: Some(g), .. } => {
                    Some(g.to_string())
                }
                _ => None,
            };
            d.set_item("gate", gate)?;
            d.set_item("details", to_py(py, &f.details.to_value())?)?;
        }
    }
    Ok(d)
}

fn actions<'py>(py: Python<'py>, list: Vec<Action>) -> PyResult<Bound<'py, PyList>> {
    let out = PyList::empty(py);
    for a in &list {
        out.append(action(py, a)?)?;
    }
    Ok(out)
}

/// The seconds of a `tick` as a duration (finite and not negative).
pub(crate) fn seconds(py: Python<'_>, s: f64) -> PyResult<Duration> {
    if s.is_finite() && s >= 0.0 {
        Ok(Duration::from_secs_f64(s))
    } else {
        Err(request(
            py,
            "tick(seconds): a finite, non-negative time is needed",
        ))
    }
}

/// The baud mode of the `baud` argument: `"default"`, `"auto"`, or a rate the radio offers.
fn baud_mode(py: Python<'_>, radio: Radio, baud: &Bound<'_, PyAny>) -> PyResult<BaudMode> {
    let link =
        Link::for_radio(radio).map_err(|e| jayt_error(py, "spec", e.to_string(), None, None))?;
    let bad = |e: String| request(py, e);
    if let Ok(text) = baud.extract::<String>() {
        return if text == "default" {
            Ok(BaudMode::Default)
        } else {
            parse_baud(&text, &link).map_err(|e| bad(e.to_string()))
        };
    }
    let rate = baud
        .extract::<u32>()
        .map_err(|_| bad("baud: \"default\", \"auto\" or a rate".to_owned()))?;
    link.check_baud(rate)
        .map(BaudMode::Fixed)
        .map_err(|e| bad(e.to_string()))
}

fn read_gate(py: Python<'_>, radio: &str, opt_ins: &BTreeSet<String>) -> PyResult<Gate> {
    Gate::load(radio, Path::Read, opt_ins, None)
        .map_err(|e| jayt_error(py, "refused", e.to_string(), None, None))
}

/// A machine class: the constructor given, plus `start`, `feed`, `tick`, `disconnected`, `backup_saved` and `path`
/// of the machine held in `m`. (One `#[pymethods]` block per class: no `multiple-pymethods` feature.)
macro_rules! machine_class {
    ($t:ident, $name:literal, $doc:literal, { $($ctor:tt)* }) => {
        #[doc = $doc]
        #[pyclass(name = $name, module = "jayt", unsendable)]
        pub struct $t {
            m: Box<dyn Machine>,
        }

        #[pymethods]
        impl $t {
            $($ctor)*

            /// Begin the sequence; returns the actions that follow.
            fn start<'py>(&mut self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
                actions(py, self.m.start())
            }
            /// Bytes arrived from the radio.
            fn feed<'py>(
                &mut self,
                py: Python<'py>,
                data: std::borrow::Cow<'_, [u8]>,
            ) -> PyResult<Bound<'py, PyList>> {
                actions(py, self.m.feed(&data))
            }
            /// `seconds` have passed since the previous call into the machine.
            fn tick<'py>(&mut self, py: Python<'py>, seconds: f64) -> PyResult<Bound<'py, PyList>> {
                let elapsed = crate::machines::seconds(py, seconds)?;
                actions(py, self.m.tick(elapsed))
            }
            /// The radio has gone.
            fn disconnected<'py>(&mut self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
                actions(py, self.m.disconnected())
            }
            /// The caller stored a backup it was handed (read machines never ask for one).
            fn backup_saved<'py>(&mut self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
                actions(py, self.m.backup_saved())
            }
            /// `"read"` for every machine of this build.
            #[getter]
            fn path(&self) -> String {
                self.m.path().to_string()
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
            let mode = match baud {
                Some(b) => baud_mode(py, Radio::Ftx1, b)?,
                None => BaudMode::Default,
            };
            let gate = read_gate(py, "ftx1", &BTreeSet::new())?;
            let m = core(py, Ftx1Identify::new(gate, mode))?;
            Ok(Self { m: Box::new(m) })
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
            let mode = match baud {
                Some(b) => baud_mode(py, Radio::Ftx1, b)?,
                None => BaudMode::Default,
            };
            let plan_value = match plan {
                "rt" => ReadPlan::Rt,
                "adms" => ReadPlan::Adms,
                "none" => ReadPlan::None,
                other => {
                    return Err(request(
                        py,
                        format!("plan {other:?}: expected \"rt\", \"adms\" or \"none\""),
                    ))
                }
            };
            let ex_keys = ex_keys.unwrap_or_default();
            let opt_ins: BTreeSet<String> = opt_ins.unwrap_or_default().into_iter().collect();
            // only opt-ins of the read path (the core's own check of a read request)
            Request::Read(ReadRequest {
                radio: Radio::Ftx1,
                baud: mode,
                plan: plan_value,
                ex_keys: ex_keys.clone(),
                opt_ins: opt_ins.clone(),
            })
            .validate()
            .map_err(|e| request(py, e.to_string()))?;
            let gate = read_gate(py, "ftx1", &opt_ins)?;
            // (the reads follow the opt-ins unless the caller asks for a read the gate will then refuse)
            let config = Ftx1ReadConfig {
                baud: mode,
                plan: plan_value,
                ex_keys,
                cat: cat.unwrap_or_else(|| opt_ins.contains("cat_settings")),
                p105: p105.unwrap_or_else(|| opt_ins.contains("p105")),
            };
            let m = core(py, Ftx1Read::new(gate, config))?;
            Ok(Self { m: Box::new(m) })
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
            let gate = read_gate(py, "ft3185", &BTreeSet::new())?;
            let m = core(py, Ft3185Read::new(gate))?;
            Ok(Self { m: Box::new(m) })
        }
    }
);
