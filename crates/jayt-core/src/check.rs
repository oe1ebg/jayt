//! `check` (R10): the rules of `spec/dictionary/check.json` applied to a file. The finding type is final; the rule
//! evaluation is a later builder's task.

use serde::Serialize;

use crate::error::{Error, Result};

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
}

/// Check a file. Unrecognised input yields a single `structure` finding... once the rules exist; today the whole
/// check is not implemented and reports it through the error.
pub fn check(_data: &[u8]) -> Result<Vec<Finding>> {
    Err(Error::Unsupported("check"))
}
