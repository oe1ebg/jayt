//! `jayt-core`: the sans-IO core of jayt (R9). No sockets, no serial port, no async, no `unsafe`.
//!
//! Layout (see docs/ARCHITECTURE.md):
//!
//! * [`spec`]: the embedded spec (`spec/dictionary`, `spec/schema`), parsed once.
//! * [`detect`]: content-based format detection, driven by the spec.
//! * [`format`]: one module per format plus the generic [`format::walker`].
//! * [`document`]: the radio document, export and import options.
//! * [`check`], [`menu`], [`normalise`]: the check rules, the menu codec, the nearest-value rules.
//! * [`protocol`]: the frame codecs and the protocol gate of the radio protocols.
//! * [`edit`]: document-level edits of channels and settings (R12).
//! * [`lookup`]: look-ups in the embedded spec (R12).
//! * [`api`]: the plain-data API both language bindings are built on (contract: `spec/dictionary/binding_api.json`).
//! * [`link`], [`ports`]: the serial settings of a radio and the classification of enumerated ports (sans-IO).
//! * [`yaml`]: the YAML form of the radio document (writer, reader, detection by content).
//! * [`error`]: errors that carry offset and region name.

pub mod api;
pub mod check;
pub mod convert;
pub mod defaults;
pub mod detect;
pub mod diff;
pub mod document;
pub mod dump;
pub mod edit;
pub mod error;
pub mod format;
pub mod link;
pub mod lookup;
pub mod menu;
pub mod normalise;
pub mod ports;
pub mod protocol;
pub mod spec;
pub mod yaml;

pub use check::{check_report, check_with, CheckOptions, Finding, Report, Severity};
pub use detect::{detect, Detected};
pub use document::{Decoded, Document, ExportMode, ExportOptions, ImportOptions, Parsed};
pub use error::{Error, Location, Result};
use serde_json::Value;

/// Detect the format of `bytes` and parse it.
pub fn parse(bytes: &[u8]) -> Result<Parsed> {
    let detected = detect(bytes)?;
    format::parse(&detected, bytes)
}

/// Build the bytes of a file from a radio document (R9 import). `options.to` names the format (default: the
/// `source.format` of the document); `options.template` is the bytes of a template file (or a lossless document) that
/// supplies what the document lacks. `options.country` names the RadioCountry of an RT Systems import (else the one the
/// document records; without either the import is refused, `Error::MissingCountry`); `tx_hz` is derived on export and
/// ignored on input.
pub fn import(document: &Document, options: ImportOptions) -> Result<Vec<u8>> {
    import_with_notes(document, options).map(|(bytes, _)| bytes)
}

/// [`import`] and the notes of the builder: what it changed or defaulted that the caller should tell the user (for
/// example a MENU file whose source held another length field than `00 00 10 63`, which is written canonical).
pub fn import_with_notes(
    document: &Document,
    options: ImportOptions,
) -> Result<(Vec<u8>, Vec<String>)> {
    let to = options
        .to
        .clone()
        .or_else(|| {
            document
                .pointer("/source/format")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .ok_or_else(|| {
            Error::Document(
                "import needs the target format (to) or a document with source.format".into(),
            )
        })?;
    // rule template_free: without a template an incomplete document is merged into the defaults of the spec, or
    // refused where the defaults do not suffice (the FTX-1 RT and MENU files)
    // (an RT file without a country is a usage error the builder names first)
    let country_first = to == "ftx1_rt" && options.country.is_none();
    let defaulted = if options.template.is_none() && !country_first {
        defaults::template_free(&to, document, options.region.as_deref())?
    } else {
        None
    };
    let (template, completed, mut notes) = match defaulted {
        Some(d) => (Some(d.template), d.document, d.notes),
        None => (options.template, None, Vec::new()),
    };
    let template = template.as_deref();
    let document = completed.as_ref().unwrap_or(document);
    let (bytes, built_notes) = match to.as_str() {
        "ftx1_adms" => format::ftx1_adms::import(document, template).map(|b| (b, Vec::new()))?,
        "ftx1_image" => format::ftx1_image::import(document, template).map(|b| (b, Vec::new()))?,
        "ftx1_sd" => {
            let b = format::ftx1_sd::import_noted(document, template)?;
            (b.bytes, b.notes)
        }
        "ft3185_image" => {
            format::ft3185_image::import(document, template).map(|b| (b, Vec::new()))?
        }
        "ft3185_wire" => {
            format::ft3185_wire::import(document, template).map(|b| (b, Vec::new()))?
        }
        "ft3185_rt" => format::ft3185_rt::import(document, template).map(|b| (b, Vec::new()))?,
        "ftx1_rt" => {
            let bytes = format::ftx1_rt::import(document, template, options.country)?;
            // rule rt_filter_limits: what an RT file built from a document without an RT section had to change
            let notes = format::ftx1_rt::filter_limit_notes(document).unwrap_or_default();
            (bytes, notes)
        }
        _ => return Err(Error::Unsupported("import to this format")),
    };
    notes.extend(built_notes);
    Ok((bytes, notes))
}

/// Check a file against the rules of `spec/dictionary/check.json` (R10).
pub fn check(bytes: &[u8]) -> Result<Vec<Finding>> {
    check::check(bytes)
}

impl Parsed {
    /// Export the radio document (R9). `Lossless` and `All` add the keys only a lossless export holds; `Plain` is the
    /// document without them.
    pub fn export(&self, options: ExportOptions) -> Result<Document> {
        if self.detected().format == "ftx1_rt" {
            return format::ftx1_rt::export(self, &options);
        }
        let d = self
            .decoded()
            .ok_or(Error::Unsupported("export of this format"))?;
        let mut doc = d.plain.clone();
        let country = match options.country {
            Some(c) => c,
            None => normalise::default_country()?,
        };
        // an FT-3185 document carries `tx_hz` from the parse: its offset is stored in the entry (rule
        // `tx_derivation.params.ft3185`), there is no country or band-shift table to apply
        if doc.get("radio").and_then(Value::as_str) != Some("FT-3185") {
            normalise::apply_tx(&mut doc, d.shifts.as_ref(), country)?;
        }
        if options.mode != ExportMode::Plain {
            for (path, value) in &d.lossless_extra {
                if let Some((parent, key)) = path.rsplit_once('.') {
                    if let Some(Value::Object(m)) = format::walker::get_path_mut(&mut doc, parent) {
                        m.insert(key.to_owned(), value.clone());
                    }
                }
            }
        }
        Ok(doc)
    }

    /// The `info` facts of the file (R11 `info`).
    pub fn info(&self) -> Result<Value> {
        self.decoded()
            .map(|d| d.info.clone())
            .ok_or(Error::Unsupported("info of this format"))
    }

    /// Build the file bytes back (parse then build is byte-identical, R8).
    pub fn build(&self) -> Result<Vec<u8>> {
        match self.detected().format.as_str() {
            "ftx1_adms" => format::ftx1_adms::build(self),
            "ftx1_image" => format::ftx1_image::build(self),
            "ftx1_sd" => format::ftx1_sd::build(self),
            "ft3185_image" => format::ft3185_image::build(self),
            "ft3185_wire" => format::ft3185_wire::build(self),
            "ft3185_rt" => format::ft3185_rt::build(self),
            "ftx1_rt" => format::ftx1_rt::build(self),
            _ => Err(Error::Unsupported("build")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_stubs_report_unsupported() {
        assert!(matches!(
            import(&Document::Null, ImportOptions::default()),
            Err(Error::Document(_))
        ));
        assert!(matches!(
            import(
                &Document::Null,
                ImportOptions {
                    to: Some("no_such_format".into()),
                    ..ImportOptions::default()
                }
            ),
            Err(Error::Unsupported(_))
        ));
        assert!(matches!(check(&[]), Err(Error::UnknownFormat(_))));
        assert!(matches!(parse(&[0u8; 3]), Err(Error::UnknownFormat(_))));
        let ftx1_image = vec![0u8; 129_011];
        assert!(parse(&ftx1_image).is_ok());
        let d = detect(&ftx1_image).unwrap();
        let p = Parsed::new(d.clone(), ftx1_image.clone());
        assert_eq!(p.detected(), &d);
        assert_eq!(p.bytes().len(), 129_011);
        assert!(matches!(
            p.export(ExportOptions::default()),
            Err(Error::Unsupported(_))
        ));
        assert!(matches!(p.build(), Err(Error::Unsupported(_))));
    }
}
