//! Build script of the FTX-1 pack: selects the pack's spec from the shared dictionaries (`spec/dictionary/`, which
//! stay unchanged and keep serving every other product) with the code of `src/select.rs`, and writes it into
//! `OUT_DIR/spec`. The pack embeds the files with `embed_spec!`. `countries.json` and the
//! menu dictionary of the FTX-1 (`menu_ftx1.json`, for the stored band shifts) are pack data the kit has no schema
//! for.

#[allow(dead_code)]
#[path = "src/select.rs"]
mod select;

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The kit schema each selected file follows.
const SCHEMAS: [(&str, &str); 6] = [
    ("fields.json", "fields.schema.json"),
    ("enums.json", "enums.schema.json"),
    ("undecoded.json", "undecoded.schema.json"),
    ("check.json", "check.schema.json"),
    ("normalisation.json", "normalisation.schema.json"),
    ("version.json", "version.schema.json"),
];
/// The pack data that is copied as it is.
const COPIED: [&str; 1] = ["menu_ftx1.json"];

fn main() {
    if let Err(e) = run() {
        panic!("{e}");
    }
}

fn run() -> Result<(), String> {
    let dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").map_err(|e| e.to_string())?)
        .join("..")
        .join("..")
        .join("spec")
        .join("dictionary");
    let out = PathBuf::from(env::var("OUT_DIR").map_err(|e| e.to_string())?).join("spec");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/select.rs");
    fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    for name in select::SOURCES.iter().chain(COPIED.iter()) {
        println!("cargo:rerun-if-changed={}", dir.join(name).display());
    }

    let mut sources = Vec::new();
    for name in select::SOURCES {
        sources.push(read(&dir, name)?);
    }
    let selection = select::select(&sources)?;
    let countries = serde_json::to_string_pretty(&selection.countries)
        .map_err(|e| format!("countries.json: {e}"))?;
    fs::write(out.join("countries.json"), countries).map_err(|e| format!("countries.json: {e}"))?;
    for ((name, mut v), (_, schema)) in selection.files.into_iter().zip(SCHEMAS) {
        let obj = v
            .as_object_mut()
            .ok_or_else(|| format!("{name}: not an object"))?;
        obj.remove("$schema");
        let version =
            rigpack_spec::schema::schema_version(schema).map_err(|e| format!("{schema}: {e}"))?;
        obj.insert("schema_version".into(), version.into());
        let text = serde_json::to_string_pretty(&v).map_err(|e| format!("{name}: {e}"))?;
        fs::write(out.join(name), text).map_err(|e| format!("{name}: {e}"))?;
    }
    for name in COPIED {
        fs::copy(dir.join(name), out.join(name)).map_err(|e| format!("{name}: {e}"))?;
    }
    Ok(())
}

fn read(dir: &Path, name: &str) -> Result<Value, String> {
    let text = fs::read_to_string(dir.join(name)).map_err(|e| format!("{name}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("{name}: {e}"))
}
