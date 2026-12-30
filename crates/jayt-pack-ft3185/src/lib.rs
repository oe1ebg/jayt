//! The FT-3185 file-layer pack of the rigpack kit, for the formats `ft3185_image` (the radio image), `ft3185_rt`
//! (the RT Systems document, which embeds it) and `ft3185_wire` (the clone stream as saved in a file).
//!
//! The pack's spec is the FT-3185 selection of the shared dictionaries `spec/dictionary/`, made by `build.rs` with
//! the code of `select.rs`; the settings dictionary of the radio (`menu_ft3185.json`) is pack data. The formats are
//! those of the earlier core library, ported onto the kit's codec: a document, a lossless document and the rebuilt
//! bytes of every file are the same as before, which the integration tier proves over `conformance/`.

mod check;
mod defaults;
mod detect;
mod dump_codec;
mod error;
mod format;
mod menu;
mod options;
#[cfg(test)]
mod select;
mod spec;
#[cfg(test)]
mod tests;
mod views;

use crate::error::Error;
use rigpack_codec::dump::View;
use rigpack_codec::{
    CheckRule, Codec, Detected, Document, FieldType, Format, ImportOptions, Note, Pack, PackOption,
    Parsed, Result, SeedSource, Spec,
};

pub use crate::spec::pack_spec as ft3185_spec;

/// The id of the pack.
pub const PACK_ID: &str = "ft3185";

/// The FT-3185 pack.
#[derive(Debug, Clone, Copy, Default)]
pub struct Ft3185Pack;

/// The pack, for a [`rigpack_codec::Kit`] (`Kit::new(&[&FT3185])`).
pub static FT3185: Ft3185Pack = Ft3185Pack;

impl Pack for Ft3185Pack {
    fn id(&self) -> &'static str {
        PACK_ID
    }

    fn display_name(&self) -> &'static str {
        "FT-3185"
    }

    fn spec(&self) -> &'static Spec {
        spec::pack_spec()
    }

    fn formats(&self) -> &'static [&'static dyn Format] {
        &[&ImageFormat, &RtFormat, &WireFormat]
    }

    fn field_types(&self) -> &'static [&'static dyn FieldType] {
        &[]
    }

    /// The codec of the readers of the kit: text decoded as the earlier core library did (see `dump_codec`).
    fn codec(&self) -> Codec<'static> {
        dump_codec::codec()
    }

    fn check_rules(&self) -> &'static [&'static dyn CheckRule] {
        check::rules()
    }

    /// The pack option `region` (see `options.rs`).
    fn options(&self) -> &'static [PackOption] {
        options::declared()
    }
}

/// The document, the template and the notes of an import: the template of the options, else the default template of
/// rule `template_free` (with the document completed as the rule says; the option `region` decides the defaults that
/// depend on it).
struct Prepared {
    doc: Document,
    template: Option<Vec<u8>>,
    notes: Vec<String>,
}

fn prepare(format: &str, doc: &Document, options: &ImportOptions) -> Result<Prepared> {
    if options.template.is_some() {
        return Ok(Prepared {
            doc: doc.clone(),
            template: options.template.clone(),
            notes: Vec::new(),
        });
    }
    let region = options.options.get(options::REGION).map(String::as_str);
    Ok(match defaults::template_free(format, doc, region)? {
        Some(d) => Prepared {
            doc: d.document.unwrap_or_else(|| doc.clone()),
            template: Some(d.template),
            notes: d.notes,
        },
        None => Prepared {
            doc: doc.clone(),
            template: None,
            notes: Vec::new(),
        },
    })
}

/// The notes of a builder as notes of the kit: a `rewritten` note names what the builder wrote in another form than the
/// document holds, with the text of the builder.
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
    let hits: Vec<Detected> = FT3185
        .formats()
        .iter()
        .filter_map(|f| f.detect(bytes))
        .map(|mut d| {
            d.pack = PACK_ID.to_owned();
            d
        })
        .collect();
    rigpack_codec::detect::decide(bytes.len(), hits)
}

/// Parse a file of the pack.
pub fn parse(bytes: &[u8]) -> Result<Parsed> {
    let d = detect(bytes)?;
    let format = FT3185
        .formats()
        .iter()
        .find(|f| f.key() == d.format)
        .ok_or_else(|| Error::UnknownFormat(format!("the pack has no format {}", d.format)))?;
    format.parse(d, bytes)
}

/// The format `ft3185_image`.
struct ImageFormat;

impl Format for ImageFormat {
    fn key(&self) -> &'static str {
        detect::IMAGE
    }

    fn views<'a>(&self, parsed: &'a Parsed) -> Result<Vec<View<'a>>> {
        views::views(parsed)
    }

    fn detect(&self, bytes: &[u8]) -> Option<Detected> {
        detect::image(bytes).ok().flatten()
    }

    fn identify_loose(&self, bytes: &[u8]) -> bool {
        detect::loose(detect::IMAGE, bytes)
    }

    fn parse(&self, mut detected: Detected, bytes: &[u8]) -> Result<Parsed> {
        detected.pack = PACK_ID.to_owned();
        format::ft3185_image::parse(&detected, bytes)
    }

    fn build(&self, parsed: &Parsed) -> Result<Vec<u8>> {
        format::ft3185_image::build(parsed)
    }

    fn import(&self, doc: &Document, options: &ImportOptions) -> Result<Vec<u8>> {
        self.import_with_notes(doc, options, None).map(|(b, _)| b)
    }

    fn import_with_notes(
        &self,
        doc: &Document,
        options: &ImportOptions,
        _seeds: Option<&dyn SeedSource>,
    ) -> Result<(Vec<u8>, Vec<Note>)> {
        let p = prepare(detect::IMAGE, doc, options)?;
        let bytes = format::ft3185_image::import(&p.doc, p.template.as_deref())?;
        Ok((bytes, notes_of(p.notes)))
    }
}

/// The format `ft3185_rt`.
struct RtFormat;

impl Format for RtFormat {
    fn key(&self) -> &'static str {
        detect::RT
    }

    fn views<'a>(&self, parsed: &'a Parsed) -> Result<Vec<View<'a>>> {
        views::views(parsed)
    }

    fn detect(&self, bytes: &[u8]) -> Option<Detected> {
        detect::rt(bytes).ok().flatten()
    }

    fn identify_loose(&self, bytes: &[u8]) -> bool {
        detect::loose(detect::RT, bytes)
    }

    fn parse(&self, mut detected: Detected, bytes: &[u8]) -> Result<Parsed> {
        detected.pack = PACK_ID.to_owned();
        format::ft3185_rt::parse(&detected, bytes)
    }

    fn build(&self, parsed: &Parsed) -> Result<Vec<u8>> {
        format::ft3185_rt::build(parsed)
    }

    fn import(&self, doc: &Document, options: &ImportOptions) -> Result<Vec<u8>> {
        self.import_with_notes(doc, options, None).map(|(b, _)| b)
    }

    /// The notes are those of the default template, then those that name the `auto_step` and `bell` values the RT
    /// records cannot store (one note per value).
    fn import_with_notes(
        &self,
        doc: &Document,
        options: &ImportOptions,
        _seeds: Option<&dyn SeedSource>,
    ) -> Result<(Vec<u8>, Vec<Note>)> {
        let p = prepare(detect::RT, doc, options)?;
        let (bytes, built) = format::ft3185_rt::import_noted(&p.doc, p.template.as_deref())?;
        let mut notes = p.notes;
        notes.extend(built);
        Ok((bytes, notes_of(notes)))
    }
}

/// The format `ft3185_wire`.
struct WireFormat;

impl Format for WireFormat {
    fn key(&self) -> &'static str {
        detect::WIRE
    }

    fn views<'a>(&self, parsed: &'a Parsed) -> Result<Vec<View<'a>>> {
        views::views(parsed)
    }

    fn detect(&self, bytes: &[u8]) -> Option<Detected> {
        detect::wire(bytes).ok().flatten()
    }

    fn identify_loose(&self, bytes: &[u8]) -> bool {
        detect::loose(detect::WIRE, bytes)
    }

    fn parse(&self, mut detected: Detected, bytes: &[u8]) -> Result<Parsed> {
        detected.pack = PACK_ID.to_owned();
        format::ft3185_wire::parse(&detected, bytes)
    }

    fn build(&self, parsed: &Parsed) -> Result<Vec<u8>> {
        format::ft3185_wire::build(parsed)
    }

    fn import(&self, doc: &Document, options: &ImportOptions) -> Result<Vec<u8>> {
        self.import_with_notes(doc, options, None).map(|(b, _)| b)
    }

    fn import_with_notes(
        &self,
        doc: &Document,
        options: &ImportOptions,
        _seeds: Option<&dyn SeedSource>,
    ) -> Result<(Vec<u8>, Vec<Note>)> {
        let p = prepare(detect::WIRE, doc, options)?;
        let bytes = format::ft3185_wire::import(&p.doc, p.template.as_deref())?;
        Ok((bytes, notes_of(p.notes)))
    }
}
