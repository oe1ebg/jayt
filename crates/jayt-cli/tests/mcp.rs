//! `jayt mcp` end to end (SPEC R12, R22 integration tier): the built binary is started, the MCP handshake is done over
//! stdio, and the tools are called on the conformance fixtures; the radio tools run over the scripted transport
//! selected by the test-only `--test-ports` option (which exists only in builds with the `integration` feature; see
//! `no_test_hook.rs`).
#![cfg(feature = "integration")]

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use base64::Engine;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn conformance() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance")
}

fn file(name: &str) -> String {
    conformance().join("files").join(name).display().to_string()
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jayt-mcp-it-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn p(dir: &Path, name: &str) -> String {
    dir.join(name).display().to_string()
}

fn sha256(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// A running `jayt mcp` and the client side of its stdio.
struct Mcp {
    child: Child,
    stdin: ChildStdin,
    out: BufReader<ChildStdout>,
    next: u64,
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Mcp {
    /// Start `jayt <global> mcp` and do the initialize handshake.
    fn start(global: &[&str]) -> Mcp {
        let mut child = Command::new(env!("CARGO_BIN_EXE_jayt"))
            .args(global)
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start jayt mcp");
        let stdin = child.stdin.take().unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        let mut m = Mcp {
            child,
            stdin,
            out,
            next: 1,
        };
        let init = m.request(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {},
                   "clientInfo": {"name": "jayt-test", "version": "0"}}),
        );
        assert_eq!(init["result"]["serverInfo"]["name"], "jayt", "{init}");
        assert!(
            init["result"]["capabilities"]["tools"].is_object(),
            "{init}"
        );
        m.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        m
    }

    fn send(&mut self, v: &Value) {
        writeln!(self.stdin, "{v}").unwrap();
        self.stdin.flush().unwrap();
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next;
        self.next += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let mut line = String::new();
            let n = self.out.read_line(&mut line).unwrap();
            assert!(n > 0, "the server closed stdout");
            let v: Value = serde_json::from_str(line.trim()).unwrap();
            if v["id"] == id {
                return v;
            }
        }
    }

    /// Call a tool: `(is_error, text)`.
    fn call(&mut self, name: &str, args: Value) -> (bool, String) {
        let r = self.request("tools/call", json!({"name": name, "arguments": args}));
        assert!(r.get("error").is_none(), "{name}: protocol error {r}");
        let text = r["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .to_owned();
        (r["result"]["isError"] == true, text)
    }

    fn ok(&mut self, name: &str, args: Value) -> Value {
        let (is_error, text) = self.call(name, args);
        assert!(!is_error, "{name}: {text}");
        serde_json::from_str(&text).unwrap_or(Value::String(text))
    }

    fn fail(&mut self, name: &str, args: Value) -> String {
        let (is_error, text) = self.call(name, args);
        assert!(is_error, "{name} should fail: {text}");
        text
    }
}

fn jayt(args: &[&str]) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_jayt"))
        .args(args)
        .output()
        .unwrap();
    (
        o.status.code().unwrap(),
        String::from_utf8(o.stdout).unwrap(),
        String::from_utf8(o.stderr).unwrap(),
    )
}

const TOOLS: [&str; 23] = [
    "file_detect",
    "file_check",
    "file_info",
    "file_export",
    "file_import",
    "file_diff",
    "file_dump",
    "channels_get",
    "channels_set",
    "channels_delete",
    "settings_get",
    "settings_set",
    "convert",
    "dict_lookup",
    "dict_search",
    "cat_describe",
    "tones",
    "spec_version",
    "radio_list_ports",
    "radio_identify",
    "radio_read",
    "radio_get_setting",
    "radio_get_channel",
];

#[test]
fn the_handshake_lists_exactly_the_read_only_tools_with_their_tiers() {
    let mut m = Mcp::start(&[]);
    let r = m.request("tools/list", json!({}));
    let tools = r["result"]["tools"].as_array().unwrap();
    let names: BTreeSet<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, TOOLS.iter().copied().collect::<BTreeSet<_>>());
    for t in tools {
        let name = t["name"].as_str().unwrap();
        let d = t["description"].as_str().unwrap();
        assert!(d.starts_with("[read-only, "), "{name}: {d}");
        assert_eq!(
            d.starts_with("[read-only, radio]"),
            name.starts_with("radio_"),
            "{name}: {d}"
        );
        assert!(
            !name.contains("write") && !name.starts_with("radio_set"),
            "{name} is a write tool"
        );
        assert_eq!(t["inputSchema"]["type"], "object", "{name}");
        assert!(!d.to_lowercase().contains("allow-write"), "{d}");
    }
    // a write tool is not merely hidden: calling one is an error of the protocol
    for name in [
        "radio_write",
        "radio_write_plan",
        "radio_set_setting",
        "radio_set_channels",
    ] {
        let r = m.request("tools/call", json!({"name": name, "arguments": {}}));
        assert!(r.get("error").is_some(), "{name}: {r}");
    }
    // a tool refuses arguments it does not declare, so there is no argument that opens another tier
    for extra in ["allow_write", "backup_dir", "allow_operate"] {
        let e = m.fail("spec_version", json!({ extra: true }));
        assert!(e.contains("unknown argument"), "{e}");
    }
}

#[test]
fn the_write_and_operate_tiers_are_refused_at_the_command_line() {
    for args in [
        &["mcp", "--allow-write", "--backup-dir", "/tmp/x"][..],
        &["mcp", "--allow-write"],
        &["mcp", "--backup-dir", "/tmp/x"],
    ] {
        let (code, out, err) = jayt(args);
        assert_eq!(code, 2, "{args:?}");
        assert!(out.is_empty());
        assert!(
            err.contains("the write tier is not enabled in this build"),
            "{err}"
        );
    }
    let (code, out, err) = jayt(&["mcp", "--allow-operate"]);
    assert_eq!(code, 2);
    assert!(out.is_empty());
    assert!(err.contains("operate tier is reserved"), "{err}");
}

#[test]
fn file_tools_pass_the_conformance_fixtures() {
    let dir = scratch("files");
    let mut m = Mcp::start(&[]);
    for name in [
        "synthetic_ftx1_adms_basic.FTX-1",
        "synthetic_ftx1_image_basic.bin",
        "synthetic_ftx1_sd_memlist_basic.dat",
        "synthetic_ftx1_rt_basic_new.FTX1",
        "synthetic_ftx1_sd_menu_settings.dat",
        "synthetic_ft3185_image_basic.bin",
        "synthetic_ft3185_rt_basic.FT3185",
        "synthetic_ft3185_wire_basic.bin",
    ] {
        let path = file(name);
        let detected = m.ok("file_detect", json!({"path": path}));
        assert!(detected["format"].is_string(), "{name}: {detected}");
        // the same facts as the command
        let (_, cli, _) = jayt(&["--json", "detect", &path]);
        assert_eq!(
            detected,
            serde_json::from_str::<Value>(cli.trim()).unwrap(),
            "{name}"
        );
        let info = m.ok("file_info", json!({"path": path}));
        let expected_info = std::fs::read(
            conformance()
                .join("files")
                .join(format!("{}.info.json", name.rsplit_once('.').unwrap().0)),
        )
        .unwrap();
        assert_eq!(
            info,
            serde_json::from_slice::<Value>(&expected_info).unwrap(),
            "{name}"
        );
        let check = m.ok("file_check", json!({"path": path}));
        assert_eq!(check["ok"], true, "{name}: {check}");
        // export (lossless) -> import with the file as template -> the same bytes
        let doc = p(&dir, &format!("{name}.json"));
        let rebuilt = p(&dir, &format!("{name}.rebuilt"));
        m.ok(
            "file_export",
            json!({"path": path, "output": doc, "lossless": true}),
        );
        m.ok(
            "file_import",
            json!({"document": doc, "output": rebuilt, "template": path}),
        );
        assert_eq!(
            std::fs::read(&rebuilt).unwrap(),
            std::fs::read(&path).unwrap(),
            "{name}: export -> import is not byte-identical"
        );
        let diff = m.ok("file_diff", json!({"old": path, "new": rebuilt}));
        assert_eq!(diff["differs"], false, "{name}");
    }
    // a file with a known fault: the findings of the conformance corpus
    let bad = conformance()
        .join("check/ft3185_image_field_range.bin")
        .display()
        .to_string();
    let findings: Value = serde_json::from_slice(
        &std::fs::read(conformance().join("check/ft3185_image_field_range.findings.json")).unwrap(),
    )
    .unwrap();
    let check = m.ok("file_check", json!({"path": bad}));
    assert_eq!(check["ok"], false);
    assert!(!check["findings"].as_array().unwrap().is_empty());
    assert!(
        findings
            .to_string()
            .contains(check["findings"][0]["rule"].as_str().unwrap()),
        "{check} vs {findings}"
    );
    // diff of two different files, a dump of a region
    let d = m.ok(
        "file_diff",
        json!({"old": file("synthetic_ft3185_image_basic.bin"), "new": file("synthetic_ft3185_image_values.bin")}),
    );
    assert_eq!(d["differs"], true);
    let e = m.fail(
        "file_dump",
        json!({"path": file("synthetic_ft3185_image_basic.bin"), "region": "nope"}),
    );
    let key = e
        .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
        .find(|w| w.starts_with("ft3185_image."))
        .map(str::to_owned)
        .unwrap_or_else(|| panic!("the error lists region keys: {e}"));
    let dump = m.ok(
        "file_dump",
        json!({"path": file("synthetic_ft3185_image_basic.bin"), "region": key}),
    );
    assert!(dump.is_object(), "{dump}");
    // convert a document to the other radio
    let converted = p(&dir, "ftx1.json");
    m.ok(
        "file_export",
        json!({"path": file("synthetic_ft3185_image_basic.bin"), "output": p(&dir, "ft.json")}),
    );
    let r = m.ok(
        "convert",
        json!({"document": p(&dir, "ft.json"), "to_radio": "FTX-1", "output": converted}),
    );
    assert!(r["notes"].is_array());
    // errors come back as tool errors with the command's text
    let e = m.fail("file_detect", json!({"path": p(&dir, "missing")}));
    assert!(e.contains("missing"), "{e}");
}

#[test]
fn yaml_documents_go_through_the_file_tools_over_stdio() {
    let dir = scratch("yaml");
    let mut m = Mcp::start(&[]);
    for name in [
        "synthetic_ftx1_adms_basic.FTX-1",
        "synthetic_ftx1_image_basic.bin",
        "synthetic_ft3185_image_basic.bin",
        "synthetic_ft3185_wire_basic.bin",
    ] {
        let path = file(name);
        // YAML out (the name says json, the content is YAML), then in again with the file as template and without
        let doc = p(&dir, &format!("{name}.json"));
        m.ok(
            "file_export",
            json!({"path": path, "output": doc, "lossless": true, "format": "yaml"}),
        );
        let text = std::fs::read_to_string(&doc).unwrap();
        assert!(!text.starts_with('{'), "{name}");
        let inline = m.ok(
            "file_export",
            json!({"path": path, "lossless": true, "format": "yaml"}),
        );
        assert_eq!(inline["text"].as_str().unwrap(), text, "{name}");
        for template in [Some(path.clone()), None] {
            let rebuilt = p(&dir, &format!("{name}.rebuilt{}", template.is_some()));
            let mut args = json!({"document": doc, "output": rebuilt});
            if let Some(t) = template {
                args["template"] = t.into();
            }
            m.ok("file_import", args);
            assert_eq!(
                std::fs::read(&rebuilt).unwrap(),
                std::fs::read(&path).unwrap(),
                "{name}: YAML export -> import is not byte-identical"
            );
        }
        // the document tools and check read the YAML file by content
        let check = m.ok("file_check", json!({"path": doc}));
        assert_eq!(check["ok"], true, "{name}: {check}");
        let from_doc = m.ok("channels_get", json!({"path": doc}));
        let from_file = m.ok("channels_get", json!({"path": path}));
        assert_eq!(from_doc, from_file, "{name}");
    }
    let e = m.fail(
        "file_export",
        json!({"path": file("synthetic_ft3185_image_basic.bin"), "format": "toml"}),
    );
    assert!(e.contains("json or yaml"), "{e}");
}

#[test]
fn channels_and_settings_produce_files_that_check_clean() {
    let dir = scratch("edits");
    let mut m = Mcp::start(&[]);
    for (name, free_slot) in [
        ("synthetic_ftx1_adms_basic.FTX-1", 7),
        ("synthetic_ft3185_image_basic.bin", 15),
        ("synthetic_ftx1_rt_basic_new.FTX1", 20),
    ] {
        let path = file(name);
        let all = m.ok("channels_get", json!({"path": path}));
        let n = all["count"].as_u64().unwrap();
        let first = all["entries"][0]["slot"].as_i64().unwrap();
        let o1 = p(&dir, &format!("{name}.edit"));
        let r = m.ok(
            "channels_set",
            json!({"path": path, "output": o1, "slot": first, "fields": {"name": "EDITED", "freq_hz": 146_520_000}}),
        );
        assert_eq!(r["errors"], 0, "{r}");
        assert_eq!(
            m.ok("file_check", json!({"path": o1}))["ok"],
            true,
            "{name}"
        );
        let got = m.ok("channels_get", json!({"path": o1, "slots": [first]}));
        assert_eq!(got["entries"][0]["name"], "EDITED");
        assert_eq!(got["entries"][0]["freq_hz"], 146_520_000);
        let o2 = p(&dir, &format!("{name}.new"));
        let r = m.ok(
            "channels_set",
            json!({"path": path, "output": o2, "slot": free_slot,
                   "fields": {"name": "FRESH", "freq_hz": 433_500_000, "mode": "FM"}}),
        );
        assert_eq!(r["created"], true, "{name}: {r}");
        assert_eq!(
            m.ok("file_check", json!({"path": o2}))["ok"],
            true,
            "{name}"
        );
        assert_eq!(m.ok("channels_get", json!({"path": o2}))["count"], n + 1);
        let o3 = p(&dir, &format!("{name}.del"));
        m.ok(
            "channels_delete",
            json!({"path": path, "output": o3, "slots": [first]}),
        );
        assert_eq!(
            m.ok("file_check", json!({"path": o3}))["ok"],
            true,
            "{name}"
        );
        assert_eq!(m.ok("channels_get", json!({"path": o3}))["count"], n - 1);
        // the input is never touched, and an existing output is not overwritten without force
        let e = m.fail(
            "channels_set",
            json!({"path": path, "output": o1, "slot": first, "fields": {"name": "X"}}),
        );
        assert!(e.contains("force"), "{e}");
        assert_eq!(
            m.ok("channels_get", json!({"path": o1, "slots": [first]}))["entries"][0]["name"],
            "EDITED"
        );
        m.ok(
            "channels_set",
            json!({"path": path, "output": o1, "slot": first, "fields": {"name": "AGAIN"}, "force": true}),
        );
    }
    // settings: an FT-3185 image and an FTX-1 RT file
    let apo = file("synthetic_ft3185_image_settings.bin");
    assert_eq!(
        m.ok("settings_get", json!({"path": apo, "setting": "apo"}))["value"],
        "8.0H"
    );
    let o = p(&dir, "apo.bin");
    m.ok(
        "settings_set",
        json!({"path": apo, "output": o, "setting": "apo", "value": "OFF"}),
    );
    assert_eq!(m.ok("file_check", json!({"path": o}))["ok"], true);
    assert_eq!(
        m.ok("settings_get", json!({"path": o, "setting": "apo"}))["value"],
        "OFF"
    );
    let rt = file("synthetic_ftx1_rt_settings.FTX1");
    let lcut = "radio_setting.mode_ssb.lcut_freq";
    let o = p(&dir, "rt.FTX1");
    m.ok(
        "settings_set",
        json!({"path": rt, "output": o, "setting": lcut, "value": 5}),
    );
    assert_eq!(m.ok("file_check", json!({"path": o}))["ok"], true);
    assert_eq!(
        m.ok("settings_get", json!({"path": o, "setting": lcut}))["value"],
        5
    );
    // a value the radio does not take writes nothing
    let bad = p(&dir, "bad.bin");
    m.fail(
        "settings_set",
        json!({"path": apo, "output": bad, "setting": "apo", "value": "NEVER"}),
    );
    assert!(!Path::new(&bad).exists());
}

#[test]
fn lookup_tools_answer_from_the_embedded_spec() {
    let mut m = Mcp::start(&[]);
    let v = m.ok("spec_version", json!({}));
    assert!(v["spec_version"].as_str().unwrap().starts_with("0."), "{v}");
    let l = m.ok("dict_lookup", json!({"key": "01-01-01"}));
    assert!(l["entries"][0]["entry"]["name"].is_string(), "{l}");
    let s = m.ok("dict_search", json!({"query": "AF TREBLE", "limit": 5}));
    assert!(s["total"].as_u64().unwrap() >= 1, "{s}");
    let c = m.ok("cat_describe", json!({"command": "FA"}));
    assert_eq!(c["command"]["code"], "FA", "{c}");
    // the gates answer for a frame; a power command is not sendable on any path
    let ps = m.ok("cat_describe", json!({"command": "PS0;"}));
    assert_eq!(ps["read_path"]["admitted"], false);
    let t = m.ok("tones", json!({}));
    assert_eq!(t["ctcss_hz"]["values"][0], "67.0");
    assert!(t["dcs"]["values"].as_array().unwrap().len() > 50);
}

/// The fake ports of the radio tests: each port plays one conformance transcript.
fn fake_ports(dir: &Path) -> PathBuf {
    let proto = conformance().join("protocol");
    let tr = |n: &str| proto.join(n).display().to_string();
    let ports = json!([
        {"name": "FTX1", "vid": "26aa", "pid": "0001", "interface": 0,
         "transcript": tr("ftx1_read_ok.transcript.json")},
        {"name": "FTX1-EX", "transcript": tr("ftx1_read_resync.transcript.json")},
        {"name": "FT3185", "vid": "26aa", "pid": "002d",
         "transcript": tr("ft3185_read_ok.transcript.json")},
        {"name": "GONE", "transcript": tr("ftx1_read_no_answer.transcript.json")},
        {"name": "SILENT"}
    ]);
    let f = dir.join("ports.json");
    std::fs::write(&f, ports.to_string()).unwrap();
    f
}

#[test]
fn radio_tools_run_over_the_scripted_transport_with_read_path_frames_only() {
    let dir = scratch("radio");
    let ports = fake_ports(&dir);
    let mut m = Mcp::start(&["--test-ports", ports.to_str().unwrap()]);
    let l = m.ok("radio_list_ports", json!({}));
    assert_eq!(l["ports"].as_array().unwrap().len(), 5);
    assert!(l["ports"][0]["class"].is_string());
    // identify
    let id = m.ok("radio_identify", json!({"port": "FTX1"}));
    assert_eq!(id["status"], "completed", "{id}");
    assert_eq!(id["details"]["id"], "0840");
    // read: to a file, and as base64; the image is the one of the transcript
    let transcript: Value = serde_json::from_slice(
        &std::fs::read(conformance().join("protocol/ftx1_read_ok.transcript.json")).unwrap(),
    )
    .unwrap();
    let want = transcript["outcome"]["image_sha256"].as_str().unwrap();
    let image = p(&dir, "image.bin");
    let ex = ["01-01-01", "01-02-03", "04-02-05", "01-03-37"];
    let r = m.ok(
        "radio_read",
        json!({"port": "FTX1", "output": image, "ex": ex}),
    );
    assert_eq!(r["status"], "completed", "{r}");
    assert_eq!(sha256(&std::fs::read(&image).unwrap()), want);
    assert_eq!(r["image"]["sha256"], want);
    let r = m.ok(
        "radio_read",
        json!({"port": "FTX1", "base64": true, "ex": ex}),
    );
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(r["image_base64"].as_str().unwrap())
        .unwrap();
    assert_eq!(sha256(&bytes), want);
    let e = m.fail("radio_read", json!({"port": "FTX1", "output": image}));
    assert!(e.contains("exists already"), "{e}");
    // the image the tool wrote is a file the file tools understand
    assert_eq!(
        m.ok("file_detect", json!({"path": image}))["format"],
        "ftx1_image"
    );
    // a channel of the radio is the channel of that image
    let from_file = m.ok("channels_get", json!({"path": image}));
    let slot = from_file["entries"][0]["slot"].as_i64().unwrap();
    let live = m.ok("radio_get_channel", json!({"port": "FTX1", "slot": slot}));
    assert_eq!(live["entry"], from_file["entries"][0]);
    let e = m.fail("radio_get_channel", json!({"port": "FTX1", "slot": 12345}));
    assert!(e.contains("no entry in slot 12345"), "{e}");
    // one setting of an FTX-1 is one EX read, decoded by the value rule of the item
    let s = m.ok(
        "radio_get_setting",
        json!({"port": "FTX1-EX", "setting": "radio_setting.mode_ssb.af_treble_gain"}),
    );
    assert_eq!(s["ex_key"], "01-01-01", "{s}");
    assert_eq!(s["answer"], "+00");
    assert_eq!(s["value"], 0);
    let e = m.fail(
        "radio_get_setting",
        json!({"port": "FTX1-EX", "setting": "radio_setting.nothing"}),
    );
    assert!(e.contains("no FTX-1 menu item"), "{e}");
    // an FT-3185 clone read, decoded
    let cl = p(&dir, "clone.bin");
    let r = m.ok(
        "radio_read",
        json!({"port": "FT3185", "radio": "ft3185", "output": cl}),
    );
    assert_eq!(r["status"], "completed", "{r}");
    let from_file = m.ok("settings_get", json!({"path": cl, "setting": "apo"}));
    let live = m.ok(
        "radio_get_setting",
        json!({"port": "FT3185", "radio": "ft3185", "setting": "apo"}),
    );
    assert_eq!(live["value"], from_file["value"]);
    // a radio that does not answer, and a port that has no radio behind it, are tool errors
    let e = m.fail("radio_identify", json!({"port": "GONE"}));
    assert!(!e.is_empty());
    let e = m.fail("radio_read", json!({"port": "SILENT", "base64": true}));
    assert!(e.contains("was opened"), "{e}");
}

#[test]
fn what_the_read_path_gate_refuses_is_refused_through_the_tools_too() {
    let dir = scratch("gate");
    let ports = fake_ports(&dir);
    let mut m = Mcp::start(&["--test-ports", ports.to_str().unwrap()]);
    // an optional read that is not opened by name is not sent (p105 reads need their opt-in), and an unknown opt-in does
    // not exist
    let e = m.fail(
        "radio_read",
        json!({"port": "FTX1", "plan": "none", "opt_in": ["link_change"]}),
    );
    assert!(!e.is_empty());
    // an EX key the dictionary does not know is refused before a frame is sent
    let e = m.fail(
        "radio_read",
        json!({"port": "FTX1", "plan": "none", "ex": ["zz-zz-zz"]}),
    );
    assert!(!e.is_empty());
    // radio_read takes no write-ish argument at all
    let e = m.fail(
        "radio_read",
        json!({"port": "FTX1", "plan": "none", "write": true}),
    );
    assert!(e.contains("unknown argument"), "{e}");
}

fn finding_texts(m: &mut Mcp, path: &str) -> BTreeSet<String> {
    m.ok("file_check", json!({"path": path}))["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| format!("{} {}", f["rule"], f["message"]))
        .collect()
}

#[test]
fn channels_delete_of_the_first_and_the_last_channel_leaves_no_trace_in_any_fixture() {
    // rule derived_bitmaps_follow_slots, through the MCP tool: the built file has no finding the input did not have,
    // the channel is gone and the others are there
    let dir = scratch("delete");
    let mut m = Mcp::start(&[]);
    let mut done = 0;
    let mut names: Vec<String> = std::fs::read_dir(conformance().join("files"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| !n.ends_with(".json"))
        .collect();
    names.sort();
    for name in names {
        let path = file(&name);
        let (is_error, text) = m.call("channels_get", json!({"path": path}));
        if is_error {
            continue; // a file without a channel list (a MENU file)
        }
        let all: Value = serde_json::from_str(&text).unwrap();
        let slots: Vec<i64> = all["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["slot"].as_i64().unwrap())
            .collect();
        if slots.is_empty() {
            continue;
        }
        if m.ok("file_check", json!({"path": path}))["ok"] != true {
            continue; // a fixture with check errors of its own (unknown bits): the tool writes nothing from it
        }
        let baseline = finding_texts(&mut m, &path);
        for (i, gone) in [slots[0], *slots.last().unwrap()].into_iter().enumerate() {
            let out = p(&dir, &format!("{name}.{i}"));
            let r = m.ok(
                "channels_delete",
                json!({"path": path, "output": out, "slots": [gone]}),
            );
            assert_eq!(r["errors"], 0, "{name}: {r}");
            let now = finding_texts(&mut m, &out);
            assert!(
                now.is_subset(&baseline),
                "{name} slot {gone}: {:?}",
                now.difference(&baseline).collect::<Vec<_>>()
            );
            let left: Vec<i64> = m.ok("channels_get", json!({"path": out}))["entries"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| e["slot"].as_i64().unwrap())
                .collect();
            let expect: Vec<i64> = slots.iter().copied().filter(|s| *s != gone).collect();
            assert_eq!(left, expect, "{name} slot {gone}");
            done += 1;
        }
    }
    assert!(done >= 50, "{done}");
}
