//! The radio document (R9): the format-independent description of a radio's data, serde-serialised to JSON/YAML.
//! Its types will be generated from `spec/schema/radio.schema.json` (ADR 0013, codegen crate pending the owner's OK);
//! until then the document is a `serde_json::Value` in the shape of the schema.

use serde_json::Value;

use crate::detect::Detected;

/// A radio document as JSON, shaped like `radio.schema.json`.
pub type Document = Value;

/// What `export` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportMode {
    /// Everything the format holds that the document can express, with unknown ranges as `unknown_hex`.
    #[default]
    Lossless,
    /// The plain document: decoded values only.
    Plain,
    /// Plain document plus every vendor field (`all`).
    All,
}

/// Options of `Parsed::export`.
#[derive(Debug, Clone, Default)]
pub struct ExportOptions {
    pub mode: ExportMode,
    /// RadioCountry whose ARS table derives `tx_hz` of an ADMS-19 document (not stored in the file); `None` = the
    /// default of rule `tx_derivation`.
    pub country: Option<i64>,
}

/// Options of `import` (R9): which format to build and how to merge.
#[derive(Debug, Clone, Default)]
pub struct ImportOptions {
    /// Format key to build (`ftx1_rt`, `ft3185_image`, ...). Required.
    pub to: Option<String>,
    /// Existing file (bytes) whose content the document is merged into.
    pub template: Option<Vec<u8>>,
    /// RT Systems `RadioCountry` for the ARS tables (not stored in the file).
    pub country: Option<u32>,
    /// Region of an FT-3185 (`USA`, `Asia`, `Europe`; rule `template_free`) whose factory defaults a build without a
    /// template uses where they depend on it. Required then, never defaulted silently.
    pub region: Option<String>,
}

/// What a format module decoded: the plain document, the keys only a lossless export adds (dotted path, value) and
/// the `info` facts.
#[derive(Debug, Clone)]
pub struct Decoded {
    pub plain: Document,
    pub lossless_extra: Vec<(String, Value)>,
    pub info: Value,
    /// The stored RPT SHIFT settings of the image for `tx_hz` (`None`: factory shifts); the entries get `tx_hz` on
    /// export, because the country is named then.
    pub shifts: Option<[i64; 4]>,
}

/// A parsed file: the detection result, the bytes it came from and, for formats with a module, the decoded document.
#[derive(Debug, Clone)]
pub struct Parsed {
    detected: Detected,
    bytes: Vec<u8>,
    decoded: Option<Decoded>,
}

impl Parsed {
    pub fn new(detected: Detected, bytes: Vec<u8>) -> Self {
        Parsed {
            detected,
            bytes,
            decoded: None,
        }
    }

    pub(crate) fn with_decoded(mut self, d: Decoded) -> Self {
        self.decoded = Some(d);
        self
    }

    pub fn detected(&self) -> &Detected {
        &self.detected
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub(crate) fn decoded(&self) -> Option<&Decoded> {
        self.decoded.as_ref()
    }
}
