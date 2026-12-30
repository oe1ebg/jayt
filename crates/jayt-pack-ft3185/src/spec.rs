//! The spec of the pack: the FT-3185 selection of the shared dictionaries, which the build script wrote into
//! `OUT_DIR/spec`, embedded at compile time and loaded once.

use std::sync::OnceLock;

pub use rigpack_spec::{Field, Region, Spec};

use crate::error::Result;

/// The pack spec from its embedded files.
fn load() -> Spec {
    rigpack_spec::embed_spec!(
        concat!(env!("OUT_DIR"), "/spec"),
        [
            "fields.json",
            "enums.json",
            "undecoded.json",
            "check.json",
            "normalisation.json",
            "version.json",
            "menu_ft3185.json"
        ]
    )
    .expect("the generated FT-3185 spec follows the kit schemas")
}

/// The spec of the pack. The files are selected from the shared spec at build time and a unit test loads them, so a
/// failure here is a defect of the build script.
pub fn pack_spec() -> &'static Spec {
    static SPEC: OnceLock<Spec> = OnceLock::new();
    SPEC.get_or_init(load)
}

/// The spec of the readers of the kit (`Pack::codec`): the pack spec with the text fields reshaped as
/// `dump_codec::reshape` says. The formats of the pack never read it.
pub(crate) fn dump_spec() -> &'static Spec {
    static SPEC: OnceLock<Spec> = OnceLock::new();
    SPEC.get_or_init(|| {
        let mut s = load();
        crate::dump_codec::reshape(&mut s.fields);
        s
    })
}

/// The spec as the format modules ask for it.
pub fn spec() -> Result<&'static Spec> {
    Ok(pack_spec())
}
