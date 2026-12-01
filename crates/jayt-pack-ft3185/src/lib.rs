//! The FT-3185 file-layer pack of the rigpack kit: the formats `ft3185_image` (the radio image), `ft3185_rt` (the RT
//! document, which embeds the image) and `ft3185_wire` (the clone stream as saved in a file).
//!
//! The pack's spec is the FT-3185 subset of the shared dictionaries `spec/dictionary/`, derived by `build.rs`; the
//! settings dictionary of the radio (`menu_ft3185.json`) is pack data. The formats are the ones of the earlier core
//! library, ported onto the kit's codec: a document, a lossless document and the rebuilt bytes of every file are the
//! same as before, which the integration tier proves over `conformance/`.

mod check;
mod detect;
mod error;
mod format;
mod menu;
mod spec;
#[cfg(test)]
mod tests;

use rigpack_codec::{
    CheckRule, Detected, Document, FieldType, Format, ImportOptions, Pack, Parsed, Result, Spec,
};

pub use crate::spec::pack_spec as ft3185_spec;

/// The id of the pack.
pub const PACK_ID: &str = "ft3185";

/// The FT-3185 pack.
#[derive(Debug, Clone, Copy, Default)]
pub struct Ft3185Pack;

/// The pack, for a [`rigpack_codec::Kit`] (`Kit::new(&[&FT3185])`).
pub static FT3185: Ft3185Pack = Ft3185Pack;

/// The generated spec files by name (the pack's spec as the build script derived it).
pub fn spec_files() -> &'static [(&'static str, &'static str)] {
    spec::files()
}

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

    fn check_rules(&self) -> &'static [&'static dyn CheckRule] {
        check::rules()
    }
}

/// Detect a file of the pack by content: exactly one format may match.
pub fn detect(bytes: &[u8]) -> Result<Detected> {
    let mut hits: Vec<Detected> = Vec::new();
    for f in FT3185.formats() {
        if let Some(mut d) = f.detect(bytes) {
            d.pack = PACK_ID.to_owned();
            hits.push(d);
        }
    }
    rigpack_codec::detect::decide(bytes.len(), hits)
}

/// Parse a file of the pack.
pub fn parse(bytes: &[u8]) -> Result<Parsed> {
    let d = detect(bytes)?;
    match d.format.as_str() {
        detect::IMAGE => ImageFormat.parse(d, bytes),
        detect::RT => RtFormat.parse(d, bytes),
        _ => WireFormat.parse(d, bytes),
    }
}

macro_rules! format_impl {
    ($name:ident, $key:expr, $detect:path, $module:ident, $loose:expr) => {
        struct $name;

        impl Format for $name {
            fn key(&self) -> &'static str {
                $key
            }

            fn detect(&self, bytes: &[u8]) -> Option<Detected> {
                $detect(bytes).ok().flatten()
            }

            fn identify_loose(&self, bytes: &[u8]) -> bool {
                detect::loose($key, bytes)
            }

            fn parse(&self, mut detected: Detected, bytes: &[u8]) -> Result<Parsed> {
                detected.pack = PACK_ID.to_owned();
                format::$module::parse(&detected, bytes)
            }

            fn build(&self, parsed: &Parsed) -> Result<Vec<u8>> {
                format::$module::build(parsed)
            }

            fn import(&self, doc: &Document, options: &ImportOptions) -> Result<Vec<u8>> {
                format::$module::import(doc, options.template.as_deref())
            }
        }
    };
}

format_impl!(
    ImageFormat,
    detect::IMAGE,
    detect::image,
    ft3185_image,
    true
);
format_impl!(RtFormat, detect::RT, detect::rt, ft3185_rt, true);
format_impl!(WireFormat, detect::WIRE, detect::wire, ft3185_wire, true);
