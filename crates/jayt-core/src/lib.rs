//! `jayt-core`: the sans-IO core of jayt (R9). No sockets, no serial port, no async, no `unsafe`.
//!
//! Layout (see docs/ARCHITECTURE.md):
//!
//! * [`spec`]: the embedded spec (`spec/dictionary`, `spec/schema`), parsed once.
//! * [`detect`]: content-based format detection, driven by the spec.
//! * [`format`]: one module per format plus the generic [`format::walker`].
//! * [`document`]: the radio document, export and import options.
//! * [`check`], [`menu`], [`normalise`]: the check rules, the menu codec, the nearest-value rules.
//! * [`error`]: errors that carry offset and region name.

pub mod check;
pub mod detect;
pub mod document;
pub mod error;
pub mod format;
pub mod menu;
pub mod normalise;
pub mod spec;

pub use check::{Finding, Severity};
pub use detect::{detect, Detected};
pub use document::{Document, ExportMode, ExportOptions, ImportOptions, Parsed};
pub use error::{Error, Location, Result};

/// Detect the format of `bytes` and parse it.
pub fn parse(bytes: &[u8]) -> Result<Parsed> {
    let detected = detect(bytes)?;
    format::parse(&detected, bytes)
}

/// Build the bytes of a file from a radio document (R9 import).
pub fn import(_document: &Document, _options: ImportOptions) -> Result<Vec<u8>> {
    Err(Error::Unsupported("import"))
}

/// Check a file against the rules of `spec/dictionary/check.json` (R10).
pub fn check(bytes: &[u8]) -> Result<Vec<Finding>> {
    check::check(bytes)
}

impl Parsed {
    /// Export the radio document (R9).
    pub fn export(&self, _options: ExportOptions) -> Result<Document> {
        Err(Error::Unsupported("export"))
    }

    /// Build the file bytes back (parse then build is byte-identical, R8).
    pub fn build(&self) -> Result<Vec<u8>> {
        Err(Error::Unsupported("build"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_stubs_report_unsupported() {
        assert!(matches!(
            import(&Document::Null, ImportOptions::default()),
            Err(Error::Unsupported(_))
        ));
        assert!(matches!(check(&[]), Err(Error::Unsupported(_))));
        assert!(matches!(parse(&[0u8; 3]), Err(Error::UnknownFormat(_))));
        let ft3185_image = {
            let mut v = vec![0u8; 6356];
            v[..6].copy_from_slice(b"AH087N");
            v
        };
        assert!(matches!(parse(&ft3185_image), Err(Error::Unsupported(_))));
        let d = detect(&ft3185_image).unwrap();
        let p = Parsed::new(d.clone(), ft3185_image.clone());
        assert_eq!(p.detected(), &d);
        assert_eq!(p.bytes().len(), 6356);
        assert!(matches!(
            p.export(ExportOptions::default()),
            Err(Error::Unsupported(_))
        ));
        assert!(matches!(p.build(), Err(Error::Unsupported(_))));
    }
}
