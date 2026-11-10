//! The permission manifest of the application's own commands. With a manifest every command needs an `allow-<name>`
//! permission in a capability file; a command that is not listed here cannot be invoked by the web view at all.
//!
//! `write_plan` and `write` of SPEC R17 are deliberately absent: they come with M5 (see `src/lib.rs`).

const COMMANDS: &[&str] = &["list_ports", "identify", "read", "open_file", "save_file"];

fn main() {
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(COMMANDS)),
    )
    .expect("tauri build configuration");
}
