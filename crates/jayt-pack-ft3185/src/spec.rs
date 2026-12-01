//! The spec of the pack: the FT-3185 subset of the shared dictionaries, derived by the build script, loaded once.

use std::sync::OnceLock;

pub use rigpack_spec::{Field, Region, Spec};

use crate::error::Result;

/// The generated dictionaries, in the form `Spec::new` takes.
static FILES: [(&str, &str); 6] = [
    (
        "fields.json",
        include_str!(concat!(env!("OUT_DIR"), "/fields.json")),
    ),
    (
        "enums.json",
        include_str!(concat!(env!("OUT_DIR"), "/enums.json")),
    ),
    (
        "undecoded.json",
        include_str!(concat!(env!("OUT_DIR"), "/undecoded.json")),
    ),
    (
        "check.json",
        include_str!(concat!(env!("OUT_DIR"), "/check.json")),
    ),
    (
        "normalisation.json",
        include_str!(concat!(env!("OUT_DIR"), "/normalisation.json")),
    ),
    (
        "version.json",
        include_str!(concat!(env!("OUT_DIR"), "/version.json")),
    ),
];

/// The generated dictionaries by file name (the unit tests validate each of them).
pub fn files() -> &'static [(&'static str, &'static str)] {
    &FILES
}

/// The spec of the pack. The files are generated from the shared spec at build time and a unit test loads them, so a
/// failure here is a defect of the build script.
pub fn pack_spec() -> &'static Spec {
    static SPEC: OnceLock<Spec> = OnceLock::new();
    SPEC.get_or_init(|| {
        Spec::new(&FILES).expect("the generated FT-3185 spec follows the kit schemas")
    })
}

/// The spec as the ported format modules ask for it.
pub fn spec() -> Result<&'static Spec> {
    Ok(pack_spec())
}
