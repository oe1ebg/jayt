//! The permission manifest of the application's own commands. With a manifest every command needs an `allow-<name>`
//! permission in a capability file; a command that is not listed here cannot be invoked by the web view at all.
//!
//! `write_plan` and `write` of SPEC R17 are declared; `write` is refused on every real port in this build (see `src/lib.rs`).

const COMMANDS: &[&str] = &[
    "list_ports",
    "identify",
    "read",
    "open_file",
    "save_file",
    "choose_backup_dir",
    "write_plan",
    "write",
];

/// Which capability files a build embeds. Tauri embeds every file it finds by the pattern, so the choice is made here,
/// not in `tauri.conf.json`: a default build names `capabilities/main.json` only and never sees `capabilities/e2e.json`
/// (its permission belongs to the WebDriver plugin, which only the `e2e` feature compiles in); the `e2e` feature adds it.
fn capabilities_pattern() -> &'static str {
    if std::env::var_os("CARGO_FEATURE_E2E").is_some() {
        "./capabilities/*.json"
    } else {
        "./capabilities/main.json"
    }
}

fn main() {
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .capabilities_path_pattern(capabilities_pattern())
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("tauri build configuration");
}
