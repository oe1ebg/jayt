//! The end-to-end test hook must not reach a bundle (SPEC R22; data-free, unit tier, plain `cargo test`, no features): the
//! `e2e` and `integration` features are in no default feature, not in `custom-protocol`, not in the Tauri configuration
//! files, and the capability file of the main window is untouched. The e2e command line adds `custom-protocol` by hand: it
//! is passed only on the e2e build command line (package.json `build:e2e`) and is never part of `default` or of `e2e`.
//! The plugin is not needed to compile this file: it reads the manifest and the configuration as text.

use std::path::Path;

use serde_json::Value;

fn file(rel: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)).expect(rel)
}

/// The lines of the `[features]` table of Cargo.toml, comments removed, as `name = value`.
fn features() -> Vec<(String, String)> {
    let manifest = file("Cargo.toml");
    let table = &manifest[manifest.find("[features]").expect("[features]") + "[features]".len()..];
    let table = &table[..table.find("\n[").unwrap_or(table.len())];
    table
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect()
}

fn names_a_test_feature(text: &str) -> bool {
    text.contains("e2e") || text.contains("integration")
}

#[test]
fn no_default_feature_and_not_custom_protocol_turns_the_test_hook_on() {
    let features = features();
    // `custom-protocol` is added to the e2e build by hand (package.json `build:e2e`), never through `default` or `e2e`
    // control: the parser sees the three features this crate has
    for name in ["custom-protocol", "integration", "e2e"] {
        assert!(features.iter().any(|(k, _)| k == name), "{name} not found");
    }
    for (name, value) in &features {
        if name == "default" || name == "custom-protocol" {
            assert!(
                !names_a_test_feature(value),
                "{name} = {value} turns a test feature on"
            );
        }
    }
    // no other feature that is on by default pulls the plugin in
    for (name, value) in &features {
        if name != "e2e" {
            assert!(
                !value.contains("wdio"),
                "{name} = {value} pulls in the WebDriver plugin"
            );
        }
    }
    // the plugin dependency is optional: only `e2e` can compile it in
    let manifest = file("Cargo.toml");
    let dep = manifest
        .lines()
        .find(|l| l.starts_with("tauri-plugin-wdio-webdriver"))
        .expect("the plugin dependency");
    assert!(dep.contains("optional = true"), "{dep}");
}

/// The e2e binary must serve `frontendDist`, not `devUrl`: only the e2e build command line carries `custom-protocol`.
#[test]
fn the_e2e_build_command_adds_custom_protocol_and_no_feature_does() {
    let package = file("../package.json");
    let script = package
        .lines()
        .find(|l| l.contains("\"build:e2e\""))
        .expect("the build:e2e script");
    assert!(script.contains("custom-protocol"), "{script}");
    for (name, value) in features() {
        if name == "e2e" {
            assert!(
                !value.contains("custom-protocol"),
                "{name} = {value} names custom-protocol"
            );
        }
        if name == "default" {
            assert!(
                !value.contains("custom-protocol"),
                "{name} = {value} names custom-protocol"
            );
        }
    }
}

#[test]
fn the_tauri_configuration_files_do_not_mention_the_test_features() {
    for rel in ["tauri.conf.json", "tauri.release.conf.json"] {
        let text = file(rel);
        assert!(!names_a_test_feature(&text), "{rel} names a test feature");
        assert!(!text.contains("wdio"), "{rel} names the WebDriver plugin");
        let conf: Value = serde_json::from_str(&text).expect(rel);
        if let Some(cmd) = conf["build"].get("beforeBuildCommand") {
            assert_eq!(cmd, "pnpm build", "{rel}: beforeBuildCommand");
        }
        // the capabilities are chosen by build.rs, not listed in the configuration
        assert!(conf["app"]["security"].get("capabilities").is_none());
        // a bundle carries no test fixtures
        assert!(!conf["bundle"].to_string().contains("conformance"), "{rel}");
    }
    assert_eq!(
        serde_json::from_str::<Value>(&file("tauri.conf.json")).unwrap()["build"]
            ["beforeBuildCommand"],
        "pnpm build"
    );
}

#[test]
fn the_main_capability_is_the_eight_permissions_and_the_e2e_one_is_only_the_driver() {
    let main: Value = serde_json::from_str(&file("capabilities/main.json")).unwrap();
    assert_eq!(
        main["permissions"],
        serde_json::json!([
            "allow-list-ports",
            "allow-identify",
            "allow-read",
            "allow-open-file",
            "allow-save-file",
            "allow-choose-backup-dir",
            "allow-write-plan",
            "allow-write"
        ])
    );
    assert_eq!(main["windows"], serde_json::json!(["main"]));
    let e2e: Value = serde_json::from_str(&file("capabilities/e2e.json")).unwrap();
    assert_eq!(e2e["identifier"], "e2e");
    assert_eq!(e2e["windows"], serde_json::json!(["main"]));
    assert_eq!(
        e2e["permissions"],
        serde_json::json!(["wdio-webdriver:default"])
    );
    assert!(e2e.get("remote").is_none());
}

/// A default build embeds `capabilities/main.json` only: the e2e capability names a permission of a plugin that a default
/// build does not have, and it must not be loaded there.
#[test]
fn build_rs_embeds_the_e2e_capability_only_for_the_e2e_feature() {
    let build = file("build.rs");
    assert!(build.contains("CARGO_FEATURE_E2E"));
    assert!(build.contains("\"./capabilities/main.json\""));
    assert!(build.contains("\"./capabilities/*.json\""));
    // the plugin is registered only inside a cfg of the `e2e` feature
    let lib = file("src/lib.rs");
    let at = lib
        .find("tauri_plugin_wdio_webdriver::init()")
        .expect("plugin registration");
    let before = &lib[..at];
    let attr = before
        .rfind("#[cfg(")
        .expect("a cfg before the registration");
    assert!(
        before[attr..].starts_with("#[cfg(feature = \"e2e\")]"),
        "the plugin is registered outside #[cfg(feature = \"e2e\")]"
    );
    assert_eq!(lib.matches("tauri_plugin_wdio_webdriver").count(), 1);
    // the hook module and its use are gated by `integration` (and `e2e`)
    assert!(lib.contains("#[cfg(feature = \"integration\")]\npub mod e2e_hook;"));
    let production =
        "#[cfg(not(all(feature = \"e2e\", feature = \"integration\")))]\nfn app_service()";
    assert!(lib.contains(production));
}
