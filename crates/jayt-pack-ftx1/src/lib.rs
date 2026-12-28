//! The FTX-1 file-layer pack of the rigpack kit, for the formats `ftx1_image` (the bare radio image, in the layouts
//! `old` and `new`), `ftx1_adms` (the ADMS-19 container around such an image) and `ftx1_sd` (the microSD MEM LIST and
//! MENU files; their plain body `ftx1_sd_body` is a format of the spec but no file) and `ftx1_rt` (the RT Systems
//! document), with the menu codec of the FTX-1.
//!
//! The pack's spec is the FTX-1 selection of the shared dictionaries `spec/dictionary/`, made by `build.rs` with the
//! code of `select.rs`; the menu dictionary of the radio (`menu_ftx1.json`) and `countries.json` are pack data. The
//! format is that of the earlier core library, ported onto the kit's codec, which the integration tier proves over
//! `conformance/`.

mod adms;
mod check;
mod image;
mod menu;
mod normalise;
mod nrbf;
mod options;
mod rt;
mod rt_check;
mod rt_conv;
#[cfg(test)]
mod rt_tests;
mod sd;
mod sd_check;
#[cfg(test)]
mod sd_tests;
#[cfg(test)]
mod select;
mod spec;
#[cfg(test)]
mod tally;
#[cfg(test)]
mod tests;
mod views;

use rigpack_codec::check::CanonicalRange;
use rigpack_codec::dump::View;
use rigpack_codec::{
    CheckRule, Detected, Document, Error, ExportOptions, FieldType, Format, ImportOptions, Note,
    Pack, PackOption, PackOptions, Parsed, Result, SeedSource, Spec,
};

pub use crate::spec::pack_spec as ftx1_spec;

/// The id of the pack.
pub const PACK_ID: &str = "ftx1";

/// The FTX-1 pack.
#[derive(Debug, Clone, Copy, Default)]
pub struct Ftx1Pack;

/// The pack, for a [`rigpack_codec::Kit`] (`Kit::new(&[&FTX1])`).
pub static FTX1: Ftx1Pack = Ftx1Pack;

impl Pack for Ftx1Pack {
    fn id(&self) -> &'static str {
        PACK_ID
    }

    fn display_name(&self) -> &'static str {
        "FTX-1"
    }

    fn spec(&self) -> &'static Spec {
        spec::pack_spec()
    }

    fn formats(&self) -> &'static [&'static dyn Format] {
        &[&ImageFormat, &AdmsFormat, &SdFormat, &RtFormat]
    }

    fn field_types(&self) -> &'static [&'static dyn FieldType] {
        &[]
    }

    fn check_rules(&self) -> &'static [&'static dyn CheckRule] {
        check::rules()
    }

    /// The pack option `country` (see `options.rs`).
    fn options(&self) -> &'static [PackOption] {
        options::declared()
    }
}

/// The document of a parsed file under the option `country`: the derivation of `tx_hz` runs again with the ARS tables
/// of that country. Without a country the document is the one of the parse.
fn export_in_country(
    format: &dyn Format,
    parsed: &Parsed,
    export: ExportOptions,
    given: &PackOptions,
) -> Result<Document> {
    match options::country(given)? {
        None => parsed.export(export),
        Some(c) => {
            let again = options::in_country(Some(c), || {
                format.parse(parsed.detected().clone(), parsed.bytes())
            })?;
            again.export(export)
        }
    }
}

/// The notes of a builder as notes of the kit: a `rewritten` note names what the builder wrote in another form than
/// the document holds, with the text of the builder.
fn notes_of(texts: Vec<String>) -> Vec<Note> {
    texts
        .into_iter()
        .map(|t| {
            Note::new(
                rigpack_codec::notes::code::REWRITTEN,
                "",
                serde_json::Value::Null,
                serde_json::Value::Null,
                t,
            )
        })
        .collect()
}

/// Detect a file of the pack by content.
pub fn detect(bytes: &[u8]) -> Result<Detected> {
    let hits: Vec<Detected> = FTX1
        .formats()
        .iter()
        .filter_map(|f| f.detect(bytes))
        .collect();
    rigpack_codec::detect::decide(bytes.len(), hits)
}

/// Parse a file of the pack.
pub fn parse(bytes: &[u8]) -> Result<Parsed> {
    let detected = detect(bytes)?;
    match detected.format.as_str() {
        adms::FORMAT => AdmsFormat.parse(detected, bytes),
        sd::FORMAT => SdFormat.parse(detected, bytes),
        rt::FORMAT => RtFormat.parse(detected, bytes),
        _ => ImageFormat.parse(detected, bytes),
    }
}

/// The format `ftx1_image`.
struct ImageFormat;

impl Format for ImageFormat {
    fn key(&self) -> &'static str {
        image::FORMAT
    }

    fn detect(&self, bytes: &[u8]) -> Option<Detected> {
        image::detect(bytes)
    }

    /// No loose test exists for this format: the image has no identity other than its size.
    fn identify_loose(&self, _bytes: &[u8]) -> bool {
        false
    }

    fn parse(&self, mut detected: Detected, bytes: &[u8]) -> Result<Parsed> {
        detected.pack = PACK_ID.to_owned();
        image::parse(&detected, bytes)
    }

    fn build(&self, parsed: &Parsed) -> Result<Vec<u8>> {
        let d = parsed
            .decoded()
            .ok_or(Error::Unsupported("build of this format"))?;
        image::encode(&d.plain)
    }

    fn export_with_options(
        &self,
        parsed: &Parsed,
        export: ExportOptions,
        options: &PackOptions,
    ) -> Result<Document> {
        export_in_country(self, parsed, export, options)
    }

    fn import(&self, doc: &Document, options: &ImportOptions) -> Result<Vec<u8>> {
        refuse_template(options, image::FORMAT)?;
        image::encode(doc)
    }
}

/// The pack reads no template and has no built-in defaults (rule `template_free`).
fn refuse_template(options: &ImportOptions, format: &str) -> Result<()> {
    if options.template.is_some() {
        return Err(Error::Document(format!(
            "this pack does not support a template for the format {format}"
        )));
    }
    Ok(())
}

/// The format `ftx1_adms`.
struct AdmsFormat;

impl Format for AdmsFormat {
    fn key(&self) -> &'static str {
        adms::FORMAT
    }

    fn views<'a>(&self, parsed: &'a Parsed) -> Result<Vec<View<'a>>> {
        views::views(parsed)
    }

    fn detect(&self, bytes: &[u8]) -> Option<Detected> {
        adms::detect(bytes)
    }

    /// No loose test: the detection already accepts a truncated container.
    fn identify_loose(&self, _bytes: &[u8]) -> bool {
        false
    }

    fn parse(&self, mut detected: Detected, bytes: &[u8]) -> Result<Parsed> {
        detected.pack = PACK_ID.to_owned();
        adms::parse(&detected, bytes)
    }

    fn export_with_options(
        &self,
        parsed: &Parsed,
        export: ExportOptions,
        options: &PackOptions,
    ) -> Result<Document> {
        export_in_country(self, parsed, export, options)
    }

    fn import(&self, doc: &Document, options: &ImportOptions) -> Result<Vec<u8>> {
        refuse_template(options, adms::FORMAT)?;
        adms::encode(doc)
    }
}

/// The format `ftx1_sd`.
struct SdFormat;

impl Format for SdFormat {
    fn key(&self) -> &'static str {
        sd::FORMAT
    }

    fn views<'a>(&self, parsed: &'a Parsed) -> Result<Vec<View<'a>>> {
        views::views(parsed)
    }

    fn detect(&self, bytes: &[u8]) -> Option<Detected> {
        sd::detect(bytes)
    }

    fn identify_loose(&self, bytes: &[u8]) -> bool {
        sd::identify_loose(bytes)
    }

    fn parse(&self, mut detected: Detected, bytes: &[u8]) -> Result<Parsed> {
        detected.pack = PACK_ID.to_owned();
        sd::parse(&detected, bytes)
    }

    /// Parse then build keeps the length field and the prefix of a MENU file and writes the canonical banner.
    fn build(&self, parsed: &Parsed) -> Result<Vec<u8>> {
        sd::build(parsed)
    }

    fn export_with_options(
        &self,
        parsed: &Parsed,
        export: ExportOptions,
        options: &PackOptions,
    ) -> Result<Document> {
        export_in_country(self, parsed, export, options)
    }

    /// The banner is written in canonical form: two spellings of it parse as equal (kit finding K8, closed).
    fn canonical_ranges(&self, parsed: &Parsed) -> Vec<CanonicalRange> {
        sd::canonical_ranges(parsed)
    }

    fn import(&self, doc: &Document, options: &ImportOptions) -> Result<Vec<u8>> {
        refuse_template(options, sd::FORMAT)?;
        sd::compose(doc, sd::Mode::Import).map(|b| b.bytes)
    }

    /// Import always writes the length field `00 00 10 63` of a MENU file; the note says when the document held another
    /// (kit finding K7, closed).
    fn import_with_notes(
        &self,
        doc: &Document,
        options: &ImportOptions,
        _seeds: Option<&dyn SeedSource>,
    ) -> Result<(Vec<u8>, Vec<Note>)> {
        refuse_template(options, sd::FORMAT)?;
        let b = sd::compose(doc, sd::Mode::Import)?;
        Ok((b.bytes, notes_of(b.notes)))
    }
}

/// The format `ftx1_rt`: the pack parses, builds and imports it.
struct RtFormat;

impl Format for RtFormat {
    fn key(&self) -> &'static str {
        rt::FORMAT
    }

    fn views<'a>(&self, parsed: &'a Parsed) -> Result<Vec<View<'a>>> {
        views::views(parsed)
    }

    fn detect(&self, bytes: &[u8]) -> Option<Detected> {
        rt::detect(bytes)
    }

    fn identify_loose(&self, bytes: &[u8]) -> bool {
        rt::identify_loose(bytes)
    }

    fn parse(&self, mut detected: Detected, bytes: &[u8]) -> Result<Parsed> {
        detected.pack = PACK_ID.to_owned();
        rt::parse(&detected, bytes)
    }

    /// Parse then build returns the bytes of the file.
    fn build(&self, parsed: &Parsed) -> Result<Vec<u8>> {
        rt::build(parsed)
    }

    fn export_with_options(
        &self,
        parsed: &Parsed,
        export: ExportOptions,
        options: &PackOptions,
    ) -> Result<Document> {
        export_in_country(self, parsed, export, options)
    }

    /// Import needs the whole `vendor.rtsystems` section (the kit's template merge supplies it) and refuses a template
    /// of its own. The country is the one named by the option `country`, else the recorded one.
    fn import(&self, doc: &Document, options: &ImportOptions) -> Result<Vec<u8>> {
        self.import_with_notes(doc, options, None).map(|(b, _)| b)
    }

    /// The notes are those of rule `rt_filter_limits` (kit finding K7, closed).
    fn import_with_notes(
        &self,
        doc: &Document,
        options: &ImportOptions,
        _seeds: Option<&dyn SeedSource>,
    ) -> Result<(Vec<u8>, Vec<Note>)> {
        refuse_template(options, rt::FORMAT)?;
        let (bytes, notes) = rt::import_noted(doc, options::country(&options.options)?)?;
        Ok((bytes, notes_of(notes)))
    }
}
