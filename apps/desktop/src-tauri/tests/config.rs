//! The permission configuration of the desktop application (SPEC R17; data-free, unit tier): the commands the Rust side
//! registers, the commands the build manifest declares and the permissions the one capability grants are the same list;
//! the write commands exist but the write is refused on a real port (no switch in this crate, the scripted radio is the only
//! one that says yes); the window has a strict Content-Security-Policy and no plugin permission.

use std::path::Path;

use serde_json::Value;

const COMMANDS: [&str; 8] = [
    "list_ports",
    "identify",
    "read",
    "open_file",
    "save_file",
    "choose_backup_dir",
    "write_plan",
    "write",
];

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
    sorted(COMMANDS.iter().map(|s| (*s).to_owned()).collect())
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

/// The source of a file without its comment lines.
fn code(rel: &str) -> String {
    file(rel)
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn the_write_commands_are_exactly_two_and_no_other_command_or_permission_writes() {
    let cap = json("capabilities/main.json");
    let granted: Vec<&str> = cap["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    let writing: Vec<&&str> = granted.iter().filter(|p| p.contains("write")).collect();
    assert_eq!(writing, [&"allow-write-plan", &"allow-write"]);
    let writing: Vec<&&str> = COMMANDS.iter().filter(|c| c.contains("write")).collect();
    assert_eq!(writing, [&"write_plan", &"write"]);
    // the web view hands over no path, port or bytes of an image to a write: `write_plan` and `choose_backup_dir` use the
    // native dialogs, `write` takes a plan id and the typed confirmation
    let args = file("src/commands/write.rs");
    let write_args = &args[args.find("pub struct WriteArgs").expect("WriteArgs")..];
    let write_args = &write_args[..write_args.find('}').unwrap()];
    assert!(
        write_args.contains("plan_id") && write_args.contains("confirmation"),
        "{write_args}"
    );
    assert!(
        !write_args.contains("port")
            && !write_args.contains("path")
            && !write_args.contains("bytes"),
        "{write_args}"
    );
    let plan_args = &args[args
        .find("pub struct WritePlanArgs")
        .expect("WritePlanArgs")..];
    let plan_args: String = plan_args[..plan_args.find("\n}\n").unwrap()]
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect();
    assert!(
        !plan_args.contains("path") && !plan_args.contains("bytes") && !plan_args.contains("file"),
        "{plan_args}"
    );
}

/// There is no switch in this crate for real writes: the trait's default asks the comms library (`live_writes_allowed`,
/// `LIVE_WRITE_RADIOS` in `jayt-core`), its default `run_write` is the `jayt-serial` entry that asks the same list again,
/// the serial radio overrides neither, and the only `true` is inside the scripted radio, which exists in test builds only.
#[test]
fn nothing_in_this_crate_can_turn_live_writes_on_for_a_real_port() {
    let commands = code("src/commands.rs");
    let trait_at = commands.find("pub trait Radios").expect("trait");
    let serial_at = commands
        .find("impl Radios for SerialRadios")
        .expect("serial radio");
    let scripted_at = commands.find("mod scripted").expect("scripted radios");
    // the default of the trait is the comms library's answer, nothing of its own
    let default = &commands[commands[trait_at..].find("fn writes_enabled").unwrap() + trait_at..];
    let default = &default[..default.find('}').unwrap()];
    assert!(default.contains("jayt_core::protocol::live_writes_allowed(Some(radio))"));
    assert!(!default.contains("true") && !default.contains("false"));
    // the default `run_write` is the jayt-serial entry that checks LIVE_WRITE_RADIOS before it opens a port
    let run_write =
        &commands[commands[trait_at..].find("fn run_write").unwrap() + trait_at..serial_at];
    assert!(run_write.contains("live::run_on_port_with_sink(request, port, save_backup, progress)"));
    // the serial radio overrides neither `writes_enabled` nor `run_write`
    let serial = &commands[serial_at..scripted_at];
    assert!(!serial.contains("writes_enabled") && !serial.contains("run_write"));
    // every `writes_enabled` that says true comes after the scripted module opens
    for (at, _) in commands.match_indices("fn writes_enabled") {
        let body = &commands[at..at + commands[at..].find('}').unwrap()];
        assert!(
            !body.contains("true") || at > scripted_at,
            "a writes_enabled that says true outside the scripted radio"
        );
    }
    // and that module is cfg-gated
    let text = file("src/commands.rs");
    let gate = &text[..text.find("mod scripted {").unwrap()];
    assert!(
        gate.trim_end()
            .ends_with("#[cfg(any(test, feature = \"integration\"))]"),
        "the scripted module is cfg-gated"
    );
    // no other source file has a say
    for rel in [
        "src/lib.rs",
        "src/main.rs",
        "build.rs",
        "src/commands/write.rs",
    ] {
        let text = code(rel);
        assert!(
            !text.contains("fn writes_enabled") && !text.contains("fn run_write"),
            "{rel}"
        );
    }
    // behaviour: the serial radio gives the comms library's answer for every radio
    use jayt_desktop_lib::commands::{Radios, SerialRadios};
    use jayt_serial::Radio;
    for radio in [Radio::Ft3185, Radio::Ftx1] {
        assert_eq!(
            SerialRadios.writes_enabled(radio),
            jayt_core::protocol::live_writes_allowed(Some(radio))
        );
    }
}

/// The core library contains the write machines (tested there, over the scripted transport only), so a name search of the
/// executable cannot prove their absence; what can be proved is that nothing in this crate names or builds one. The write
/// flow builds a `WriteRequest` (`commands/write.rs`) and nothing more: the machine and its gate are `jayt_serial::live`'s.
#[test]
fn nothing_in_this_crate_builds_a_write_machine_or_a_gate() {
    for rel in [
        "src/lib.rs",
        "src/commands.rs",
        "src/commands/write.rs",
        "src/main.rs",
        "build.rs",
    ] {
        let code = code(rel);
        for name in [
            "Ftx1Write",
            "Ft3185Write",
            "Path::Write",
            "Gate::load",
            "KeySource",
            "write_set",
            "SerialTransport",
        ] {
            assert!(!code.contains(name), "{rel} mentions {name}");
        }
    }
    // only the write flow builds a write request, and only from an image the user picked
    for rel in ["src/lib.rs", "src/commands.rs", "src/main.rs", "build.rs"] {
        assert!(!code(rel).contains("WriteRequest"), "{rel}");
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
    // two capability files: `main.json` and the end-to-end one, which `build.rs` embeds only with the `e2e` feature
    // (`tests/e2e_config.rs` proves that part)
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    files.sort();
    assert_eq!(files, ["e2e.json", "main.json"]);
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
