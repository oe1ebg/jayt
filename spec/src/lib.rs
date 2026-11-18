//! The spec files, embedded (ADR 0013). This crate sits in `spec/` so that the paths below stay inside its own package
//! root and an sdist of a crate that depends on it is self-contained. Every file named here is also in the `include`
//! list of `spec/Cargo.toml`; a unit test keeps the two equal.

/// Every file of `spec/dictionary/` as (file name, text). A test in jayt-core fails when the directory holds a file
/// that is not listed.
pub static DICTIONARY_FILES: &[(&str, &str)] = &[
    ("binding_api.json", BINDING_API),
    ("check.json", CHECK),
    ("enums.json", ENUMS),
    ("fields.json", FIELDS),
    ("menu_ft3185.json", MENU_FT3185),
    ("menu_ftx1.json", MENU_FTX1),
    ("normalisation.json", NORMALISATION),
    ("protocol_ft3185.json", PROTOCOL_FT3185),
    ("protocol_ftx1.json", PROTOCOL_FTX1),
    ("undecoded.json", UNDECODED),
    ("version.json", VERSION),
];

/// The JSON Schema of the radio document.
pub static RADIO_SCHEMA: &str = include_str!("../schema/radio.schema.json");

// Statics, not consts: a const is inlined at each use and would copy the text into the build several times.
pub static BINDING_API: &str = include_str!("../dictionary/binding_api.json");
pub static CHECK: &str = include_str!("../dictionary/check.json");
pub static ENUMS: &str = include_str!("../dictionary/enums.json");
pub static FIELDS: &str = include_str!("../dictionary/fields.json");
pub static MENU_FT3185: &str = include_str!("../dictionary/menu_ft3185.json");
pub static MENU_FTX1: &str = include_str!("../dictionary/menu_ftx1.json");
pub static NORMALISATION: &str = include_str!("../dictionary/normalisation.json");
pub static PROTOCOL_FT3185: &str = include_str!("../dictionary/protocol_ft3185.json");
pub static PROTOCOL_FTX1: &str = include_str!("../dictionary/protocol_ftx1.json");
pub static UNDECODED: &str = include_str!("../dictionary/undecoded.json");
pub static VERSION: &str = include_str!("../dictionary/version.json");

#[cfg(test)]
mod tests {
    use std::path::Path;

    const SOURCE: &str = include_str!("lib.rs");
    const MANIFEST: &str = include_str!("../Cargo.toml");

    /// The `include_str!("...")` paths of `source`, resolved from `src/` to the package root.
    fn embedded_paths(source: &str) -> Vec<String> {
        let mut out = Vec::new();
        // the non-test part only: the test module embeds lib.rs and Cargo.toml itself
        let code = source.split("#[cfg(test)]").next().unwrap_or(source);
        for line in code.lines() {
            let line = line.trim_start();
            if line.starts_with("//") {
                continue;
            }
            let Some(at) = line.find("include_str!(\"") else {
                continue;
            };
            let rest = &line[at + "include_str!(\"".len()..];
            let Some(end) = rest.find('"') else { continue };
            let path = &rest[..end];
            if let Some(stripped) = path.strip_prefix("../") {
                out.push(stripped.to_string());
            } else {
                out.push(format!("src/{path}"));
            }
        }
        out
    }

    /// The entries of the `include = [...]` array of a manifest.
    fn include_list(manifest: &str) -> Vec<String> {
        let start = manifest.find("include = [").expect("include array");
        let rest = &manifest[start..];
        let end = rest.find(']').expect("end of include array");
        rest[..end]
            .lines()
            .filter_map(|l| {
                let l = l.trim();
                let l = l.strip_prefix('"')?;
                Some(l[..l.find('"')?].to_string())
            })
            .collect()
    }

    /// Errors found: an embedded path missing from the include list, or an entry that is not a file under `root`.
    fn problems(source: &str, include: &[String], root: &Path) -> Vec<String> {
        let mut out = Vec::new();
        for path in embedded_paths(source) {
            if !include.contains(&path) {
                out.push(format!("embedded but not in include: {path}"));
            }
        }
        for entry in include {
            if entry.contains("..") || Path::new(entry).is_absolute() {
                out.push(format!("bad include entry: {entry}"));
            } else if !root.join(entry).is_file() {
                out.push(format!("include entry is not a file: {entry}"));
            }
        }
        out
    }

    fn root() -> &'static Path {
        Path::new(env!("CARGO_MANIFEST_DIR"))
    }

    #[test]
    fn include_list_and_embedded_files_agree() {
        let include = include_list(MANIFEST);
        assert_eq!(include.len(), 14, "{include:?}");
        assert_eq!(embedded_paths(SOURCE).len(), 12);
        assert_eq!(problems(SOURCE, &include, root()), Vec::<String>::new());
    }

    #[test]
    fn removing_an_include_entry_is_found() {
        let mut include = include_list(MANIFEST);
        include.retain(|e| e != "dictionary/check.json");
        let found = problems(SOURCE, &include, root());
        assert_eq!(
            found,
            vec!["embedded but not in include: dictionary/check.json"]
        );
    }

    #[test]
    fn a_missing_file_is_found() {
        let mut include = include_list(MANIFEST);
        include.push("dictionary/nope.json".to_string());
        let found = problems(SOURCE, &include, root());
        assert_eq!(
            found,
            vec!["include entry is not a file: dictionary/nope.json"]
        );
    }

    /// The named static of each dictionary file, in `DICTIONARY_FILES` order.
    fn named_statics() -> Vec<(&'static str, &'static str)> {
        vec![
            ("binding_api.json", crate::BINDING_API),
            ("check.json", crate::CHECK),
            ("enums.json", crate::ENUMS),
            ("fields.json", crate::FIELDS),
            ("menu_ft3185.json", crate::MENU_FT3185),
            ("menu_ftx1.json", crate::MENU_FTX1),
            ("normalisation.json", crate::NORMALISATION),
            ("protocol_ft3185.json", crate::PROTOCOL_FT3185),
            ("protocol_ftx1.json", crate::PROTOCOL_FTX1),
            ("undecoded.json", crate::UNDECODED),
            ("version.json", crate::VERSION),
        ]
    }

    #[test]
    fn table_entries_share_the_address_of_the_static() {
        let named = named_statics();
        assert_eq!(named.len(), crate::DICTIONARY_FILES.len());
        for ((name, text), (table_name, table_text)) in named.iter().zip(crate::DICTIONARY_FILES) {
            assert_eq!(name, table_name);
            assert_eq!(text.as_ptr(), table_text.as_ptr(), "{name} is copied");
        }
    }

    #[test]
    fn a_separate_copy_has_another_address() {
        let copy: &str = include_str!("../dictionary/check.json");
        assert_eq!(copy, crate::CHECK);
        // the pointer test must tell a table entry holding its own copy from the static; a local copy of the
        // same bytes is not guaranteed another address, so compare a heap copy
        let owned = crate::CHECK.to_string();
        assert_ne!(owned.as_ptr(), crate::CHECK.as_ptr());
    }

    #[test]
    fn a_parent_path_is_found() {
        let include = vec!["../x.json".to_string()];
        let found = problems("", &include, root());
        assert_eq!(found, vec!["bad include entry: ../x.json"]);
    }
}
