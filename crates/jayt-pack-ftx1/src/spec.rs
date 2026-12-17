//! The spec of the pack: the FTX-1 selection of the shared dictionaries, which the build script wrote into
//! `OUT_DIR/spec`, embedded at compile time and loaded once.

use std::sync::OnceLock;

pub use rigpack_spec::{Field, Region, Spec};

/// The spec of the pack. The files are selected from the shared spec at build time and a unit test loads them, so a
/// failure here is a defect of the build script.
pub fn pack_spec() -> &'static Spec {
    static SPEC: OnceLock<Spec> = OnceLock::new();
    SPEC.get_or_init(|| {
        rigpack_spec::embed_spec!(
            concat!(env!("OUT_DIR"), "/spec"),
            [
                "fields.json",
                "enums.json",
                "undecoded.json",
                "check.json",
                "normalisation.json",
                "version.json",
                "countries.json",
                "menu_ftx1.json"
            ]
        )
        .expect("the generated FTX-1 spec follows the kit schemas")
    })
}
