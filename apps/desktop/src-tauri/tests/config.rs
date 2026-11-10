//! The permission configuration of the desktop application (SPEC R17; data-free, unit tier): the commands the Rust side
//! registers, the commands the build manifest declares and the permissions the one capability grants are the same list;
//! none of them writes to a radio; the window has a strict Content-Security-Policy and no plugin permission.

use std::path::Path;

use serde_json::Value;

const READ_COMMANDS: [&str; 5] = ["list_ports", "identify", "read", "open_file", "save_file"];

fn file(rel: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(rel)).expect(rel)
}

fn json(rel: &str) -> Value {
    serde_json::from_str(&file(rel)).expect(rel)
}

/// The identifiers between `open` and the closing `]` of the first list after it.
fn list_after(text: &str, open: &str) -> Vec<String> {
    let start = text
        .find(open)
        .unwrap_or_else(|| panic!("{open} not found"))
        + open.len();
    let end = start + text[start..].find(']').expect("closing bracket");
    text[start..end]
        .split(',')
        .map(|s| s.trim().trim_matches('"').to_owned())
        .filter(|s| !s.is_empty())
        .collect()
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

fn expected() -> Vec<String> {
    sorted(READ_COMMANDS.iter().map(|s| (*s).to_owned()).collect())
}

#[test]
fn registered_declared_and_permitted_commands_are_the_same_list() {
    let registered = sorted(list_after(&file("src/lib.rs"), "tauri::generate_handler!["));
    assert_eq!(registered, expected(), "invoke_handler of src/lib.rs");
    let declared = sorted(list_after(
        &file("build.rs"),
        "const COMMANDS: &[&str] = &[",
    ));
    assert_eq!(declared, expected(), "COMMANDS of build.rs");
    let cap = json("capabilities/main.json");
    let granted = sorted(
        cap["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                p.as_str()
                    .unwrap()
                    .strip_prefix("allow-")
                    .unwrap_or_else(|| panic!("{p}: only allow-<command> permissions"))
                    .replace('-', "_")
            })
            .collect(),
    );
    assert_eq!(granted, expected(), "permissions of capabilities/main.json");
}

#[test]
fn no_command_or_permission_writes_to_a_radio() {
    for text in [file("src/lib.rs"), file("capabilities/main.json")] {
        // the lib.rs prose names the missing commands; the code and the capability must not contain a write
        let code: String = text
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!code.contains("fn write"), "a write command function");
        assert!(!code.contains("allow-write"), "a write permission");
    }
    assert!(!READ_COMMANDS.iter().any(|c| c.contains("write")));
}

/// The core library contains the write machines (they are tested there, over the scripted transport only), so a name search
/// of the executable cannot prove their absence; what can be proved is that nothing in this crate names or builds one.
#[test]
fn nothing_in_this_crate_builds_a_write_machine() {
    for rel in ["src/lib.rs", "src/commands.rs", "src/main.rs", "build.rs"] {
        let code: String = file(rel)
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .collect::<Vec<_>>()
            .join("\n");
        for name in [
            "Ftx1Write",
            "Ft3185Write",
            "Path::Write",
            "Gate::load",
            "BackupDir",
            "KeySource",
            "write_set",
        ] {
            assert!(!code.contains(name), "{rel} mentions {name}");
        }
    }
}

#[test]
fn the_capability_grants_the_main_window_these_commands_and_nothing_else() {
    let cap = json("capabilities/main.json");
    assert_eq!(cap["windows"], serde_json::json!(["main"]));
    assert!(
        cap.get("remote").is_none(),
        "no remote (non-local) URL may use the commands"
    );
    for p in cap["permissions"].as_array().unwrap() {
        let p = p.as_str().unwrap();
        assert!(
            !p.contains(':'),
            "{p}: no core or plugin permission is granted"
        );
    }
    // exactly one capability file
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
    let files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(files, ["main.json"]);
    // the dialog plugin is registered for Rust's own use; the file-system plugin is not used at all
    let manifest = file("Cargo.toml");
    assert!(manifest.contains("tauri-plugin-dialog"));
    assert!(!manifest.contains("tauri-plugin-fs"));
    assert!(!file("src/lib.rs").contains("tauri_plugin_fs"));
}

#[test]
fn the_content_security_policy_is_strict() {
    let conf = json("tauri.conf.json");
    let csp = &conf["app"]["security"]["csp"];
    assert!(csp.is_object(), "a CSP is set");
    let get = |k: &str| {
        csp[k]
            .as_str()
            .unwrap_or_else(|| panic!("{k} missing"))
            .to_owned()
    };
    assert_eq!(get("default-src"), "'self'");
    let script = get("script-src");
    assert!(
        script.contains("'self'") && script.contains("'wasm-unsafe-eval'"),
        "{script}"
    );
    for (k, v) in csp.as_object().unwrap() {
        let v = v.as_str().unwrap();
        assert!(!v.contains("'unsafe-eval'"), "{k}: unsafe-eval");
        assert!(!v.contains('*'), "{k}: wildcard");
        if k != "style-src-attr" {
            assert!(!v.contains("'unsafe-inline'"), "{k}: unsafe-inline");
        }
        assert!(
            !v.contains("http://") || v.contains("http://ipc.localhost"),
            "{k}: {v}"
        );
        assert!(!v.contains("https:"), "{k}: {v}");
    }
    assert_eq!(get("object-src"), "'none'");
    assert!(get("connect-src").contains("ipc:"));
    assert_eq!(conf["app"]["withGlobalTauri"], false);
    assert_eq!(conf["app"]["security"]["freezePrototype"], true);
    assert_eq!(conf["app"]["security"]["assetProtocol"]["enable"], false);
    let windows = conf["app"]["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0]["label"], "main");
    // no window loads anything on its own: no `url` to a remote page
    assert!(windows[0].get("url").is_none());
}

#[test]
fn the_application_opens_nothing_at_start_up() {
    // `run()` registers the commands and runs the window; the serial radio is only used from inside a command
    let lib = file("src/lib.rs");
    let run = &lib[lib.find("pub fn run()").expect("run")..];
    assert!(
        !run.contains("list_ports()") && !run.contains(".read(") && !run.contains(".identify(")
    );
    assert!(!run.contains(".setup("), "no start-up hook");
}
