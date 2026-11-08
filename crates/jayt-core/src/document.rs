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
}

/// A parsed file: the detection result and the bytes it came from. Walker output (regions, decoded values) will hang
/// off this type; the fields are private so that adding them is not a breaking change.
#[derive(Debug, Clone)]
pub struct Parsed {
    detected: Detected,
    bytes: Vec<u8>,
}

impl Parsed {
    pub fn new(detected: Detected, bytes: Vec<u8>) -> Self {
        Parsed { detected, bytes }
    }

    pub fn detected(&self) -> &Detected {
        &self.detected
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}
