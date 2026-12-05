//! Unit tier for the MCP tools (SPEC R12, R22): the tool table, argument validation and every tool handler, called
//! directly (no process, no stdio) on synthetic fixtures. The stdio protocol and the radio tools over the scripted
//! transport are in `tests/mcp.rs` (integration tier).

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::*;

fn fixture(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance/files")
        .join(name)
        .display()
        .to_string()
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jayt-mcp-unit-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn out(dir: &Path, name: &str) -> String {
    dir.join(name).display().to_string()
}

/// Call a tool the way the server does: validate against its schema, then run the handler.
fn call(ctx: &Ctx, name: &str, args: Value) -> Result<Value, String> {
    let tool = tools().into_iter().find(|t| t.name == name).unwrap();
    let args = args.as_object().cloned().unwrap();
    validate(&(tool.schema)(), &args)?;
    (tool.run)(ctx, &args)
}

fn ok(name: &str, args: Value) -> Value {
    call(&Ctx::default(), name, args).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn err(name: &str, args: Value) -> String {
    call(&Ctx::default(), name, args).unwrap_err()
}

// ---- the table -----------------------------------------------------------------------------------------------------

#[test]
fn the_tools_are_exactly_the_read_only_tools_of_r12() {
    let names: Vec<&str> = tools().iter().map(|t| t.name).collect();
    assert_eq!(
        names,
        [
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
        ]
    );
    for n in &names {
        assert!(
            !n.starts_with("radio_write") && !n.starts_with("radio_set"),
            "{n} is a write tool"
        );
    }
}

#[test]
fn every_description_starts_with_its_tier_and_every_schema_is_closed() {
    let listed = listed(false);
    assert_eq!(listed.len(), tools().len());
    for t in &listed {
        let d = t.description.as_deref().unwrap();
        assert!(d.starts_with("[read-only, "), "{}: {d}", t.name);
        let tier = d.split(']').next().unwrap();
        let radio = t.name.starts_with("radio_");
        assert_eq!(tier.contains("radio"), radio, "{}: {d}", t.name);
        assert_eq!(t.input_schema["type"], "object");
        assert_eq!(t.input_schema["additionalProperties"], false);
    }
    // the tools that write a file say so in the tier
    for n in [
        "file_export",
        "file_import",
        "channels_set",
        "channels_delete",
        "settings_set",
        "convert",
    ] {
        let t = listed.iter().find(|t| t.name == n).unwrap();
        assert!(
            t.description
                .as_deref()
                .unwrap()
                .contains("writes a new output file"),
            "{n}"
        );
    }
}

// ---- validation ----------------------------------------------------------------------------------------------------

#[test]
fn arguments_are_validated_against_the_schema() {
    let e = err("file_detect", json!({}));
    assert!(e.contains("missing argument `path`"), "{e}");
    let e = err("file_detect", json!({"path": "x", "colour": 1}));
    assert!(
        e.contains("unknown argument `colour`") && e.contains("path"),
        "{e}"
    );
    let e = err("file_detect", json!({"path": 3}));
    assert!(e.contains("`path` must be of type string"), "{e}");
    let e = err("file_check", json!({"path": "x", "strict": "yes"}));
    assert!(e.contains("`strict` must be of type boolean"), "{e}");
    let e = err("channels_get", json!({"path": "x", "list": 3}));
    assert!(e.contains("`list` must be of type string"), "{e}");
    let e = err("channels_get", json!({"path": "x", "slots": [1, "2"]}));
    assert!(e.contains("must be a list of integer"), "{e}");
    let e = err("channels_get", json!({"path": "x", "slots": 1}));
    assert!(e.contains("must be of type array"), "{e}");
    let e = err("spec_version", json!({"radio": "x"}));
    assert!(e.contains("the arguments are: none"), "{e}");
    let e = err(
        "convert",
        json!({"document": "d", "to_radio": "FT-991", "output": "o"}),
    );
    assert!(e.contains("must be one of: FTX-1, FT-3185"), "{e}");
    // a value of any kind is fine where the schema names no type
    let dir = scratch("anytype");
    let e = err(
        "settings_set",
        json!({"path": fixture("synthetic_ft3185_image_basic.bin"), "output": out(&dir, "o.bin"),
               "setting": "apo", "value": [1]}),
    );
    assert!(e.contains("must be a string"), "{e}");
}

#[test]
fn the_helpers_read_arguments() {
    let a = json!({"s": "x", "b": true, "l": ["a", 1, "b"], "limit": 5000})
        .as_object()
        .cloned()
        .unwrap();
    assert_eq!(opt_s(&a, "s"), Some("x"));
    assert_eq!(opt_s(&a, "t"), None);
    assert!(req_s(&a, "t").unwrap_err().contains("missing argument"));
    assert!(flag(&a, "b") && !flag(&a, "c"));
    assert_eq!(strings(&a, "l"), ["a", "b"]);
    assert_eq!(limit(&a), 200);
    assert_eq!(limit(&Map::new()), 20);
    assert_eq!(parse_out(""), Value::Null);
    assert_eq!(parse_out("{\"a\":1}\n"), json!({"a": 1}));
    assert_eq!(
        parse_out("{\"a\":1}\n{\"b\":2}\n"),
        json!([{"a": 1}, {"b": 2}])
    );
    assert_eq!(parse_out("plain\ntext"), json!("plain\ntext"));
}

#[test]
fn a_failed_command_is_a_tool_error_with_its_text() {
    let ran = |code, out: &str, err: &str| Ran {
        code,
        out: out.into(),
        err: err.into(),
    };
    assert_eq!(
        finish(&ran(1, "", "x: no such file\n"), &[0]).unwrap_err(),
        "x: no such file"
    );
    assert_eq!(
        finish(&ran(4, "{\"status\":\"refused\"}\n", ""), &[0]).unwrap_err(),
        "{\"status\":\"refused\"}"
    );
    assert!(finish(&ran(9, "", ""), &[0])
        .unwrap_err()
        .contains("exit code 9"));
    assert_eq!(
        finish(&ran(0, "{\"a\":1}", "note"), &[0]).unwrap(),
        json!({"a": 1, "stderr": "note"})
    );
    assert_eq!(finish(&ran(1, "[]", ""), &[0, 1]).unwrap(), json!([]));
}

// ---- terminal probes -----------------------------------------------------------------------------------------------

fn real_probe_calls() -> usize {
    crate::REAL_PROBE_CALLS.with(std::cell::Cell::get)
}

#[test]
fn a_tool_run_never_reaches_the_terminal_probe_but_the_command_line_does() {
    let basic = fixture("synthetic_ft3185_image_basic.bin");
    let before = real_probe_calls();
    let d = ok("file_detect", json!({"path": basic}));
    assert_eq!(d["format"], "ft3185_image");
    assert_eq!(real_probe_calls(), before, "the MCP path asked a stream");

    // the command line asks its probe for all three streams
    let (mut o, mut e) = (Vec::new(), Vec::new());
    let args = argv(&["jayt", "--json", "detect", &basic]);
    assert_eq!(crate::run(&args, &mut o, &mut e), crate::OK);
    assert_eq!(real_probe_calls(), before + 3);

    // a counting probe: the command line calls it, the nested run does not
    let seen = std::cell::RefCell::new(Vec::new());
    let probe = |s: crate::Stream| {
        seen.borrow_mut().push(s);
        false
    };
    let (mut o, mut e) = (Vec::new(), Vec::new());
    crate::run_with(&args, &mut o, &mut e, crate::Terminals::Probe(&probe));
    assert_eq!(seen.borrow().len(), 3);
    seen.borrow_mut().clear();
    let (mut o, mut e) = (Vec::new(), Vec::new());
    crate::run_nested(&args, &mut o, &mut e);
    assert!(seen.borrow().is_empty());
}

#[test]
fn a_nested_run_sees_no_terminal_even_when_the_probe_would_report_one() {
    let yes = |_: crate::Stream| true;
    for s in [
        crate::Stream::Stdin,
        crate::Stream::Stdout,
        crate::Stream::Stderr,
    ] {
        assert!(crate::Terminals::Probe(&yes).is_terminal(s));
        assert!(!crate::Terminals::NotTerminal.is_terminal(s));
    }
}

// ---- file tools ----------------------------------------------------------------------------------------------------

#[test]
fn detect_check_info_diff_dump_answer_like_the_commands() {
    let basic = fixture("synthetic_ft3185_image_basic.bin");
    let d = ok("file_detect", json!({"path": basic}));
    assert_eq!(d["format"], "ft3185_image");
    let c = ok("file_check", json!({"path": basic}));
    assert_eq!(c["ok"], true);
    assert!(c["findings"].is_array());
    let broken = fixture("../check/ft3185_image_field_range.bin");
    let c = ok("file_check", json!({"path": broken}));
    assert_eq!(c["ok"], false, "{c}");
    assert!(c["findings"].as_array().is_some_and(|f| !f.is_empty()));
    let i = ok("file_info", json!({"path": basic}));
    assert!(i.is_object());
    let same = ok("file_diff", json!({"old": basic, "new": basic}));
    assert_eq!(same["differs"], false);
    let other = fixture("synthetic_ft3185_image_values.bin");
    let diff = ok("file_diff", json!({"old": basic, "new": other}));
    assert_eq!(diff["differs"], true);
    let e = err(
        "file_dump",
        json!({"path": basic, "region": "no-such-region"}),
    );
    assert!(e.contains("region"), "{e}");
    let keys =
        jayt_core::dump::region_keys(&jayt_core::parse(&std::fs::read(&basic).unwrap()).unwrap())
            .unwrap();
    let hex = ok("file_dump", json!({"path": basic, "region": keys[0]}));
    assert!(hex.is_object(), "{hex}");
    let dec = ok(
        "file_dump",
        json!({"path": basic, "region": keys[0], "decoded": true}),
    );
    assert!(!dec.is_null());
    let e = err("file_detect", json!({"path": "/no/such/file"}));
    assert!(e.contains("/no/such/file"), "{e}");
}

#[test]
fn export_import_round_trip_is_byte_identical_and_outputs_are_never_overwritten() {
    let dir = scratch("roundtrip");
    for name in [
        "synthetic_ftx1_adms_basic.FTX-1",
        "synthetic_ft3185_image_basic.bin",
        "synthetic_ftx1_rt_basic_new.FTX1",
    ] {
        let original = fixture(name);
        let doc = out(&dir, &format!("{name}.json"));
        let built = out(&dir, &format!("{name}.rebuilt"));
        let r = ok(
            "file_export",
            json!({"path": original, "output": doc, "lossless": true}),
        );
        assert_eq!(r["output"], doc.as_str());
        ok(
            "file_import",
            json!({"document": doc, "output": built, "template": original}),
        );
        assert_eq!(
            std::fs::read(&built).unwrap(),
            std::fs::read(&original).unwrap(),
            "{name}"
        );
        // an existing output is refused, with force it is replaced
        let e = err("file_export", json!({"path": original, "output": doc}));
        assert!(e.contains("exists already") && e.contains("force"), "{e}");
        let e = err(
            "file_import",
            json!({"document": doc, "output": built, "template": original}),
        );
        assert!(e.contains("exists already"), "{e}");
        ok(
            "file_export",
            json!({"path": original, "output": doc, "force": true}),
        );
    }
    // without `output` the document comes back
    let d = ok(
        "file_export",
        json!({"path": fixture("synthetic_ft3185_image_basic.bin")}),
    );
    assert_eq!(d["radio"], "FT-3185");
    let e = err(
        "file_export",
        json!({"path": dir.display().to_string(), "output": dir.display().to_string()}),
    );
    assert!(e.contains("is a directory"), "{e}");
}

#[test]
fn convert_writes_a_new_document() {
    let dir = scratch("convert");
    let doc = out(&dir, "in.json");
    ok(
        "file_export",
        json!({"path": fixture("synthetic_ft3185_image_basic.bin"), "output": doc}),
    );
    let converted = out(&dir, "ftx1.json");
    let r = ok(
        "convert",
        json!({"document": doc, "to_radio": "FTX-1", "output": converted}),
    );
    assert!(r["notes"].is_array(), "{r}");
    let v: Value = serde_json::from_slice(&std::fs::read(&converted).unwrap()).unwrap();
    assert_eq!(v["radio"], "FTX-1");
    let e = err(
        "convert",
        json!({"document": doc, "to_radio": "FTX-1", "output": converted}),
    );
    assert!(e.contains("exists already"), "{e}");
    let e = err(
        "convert",
        json!({"document": doc, "to_radio": "FT-3185", "output": out(&dir, "x.json")}),
    );
    assert!(!e.is_empty());
}

// ---- channels and settings -----------------------------------------------------------------------------------------

fn check_ok(path: &str) {
    let c = ok("file_check", json!({"path": path}));
    assert_eq!(c["ok"], true, "{path}: {c}");
}

#[test]
fn channels_are_read_changed_created_and_deleted_into_new_files() {
    let dir = scratch("channels");
    for (name, new_slot, fields) in [
        (
            "synthetic_ft3185_image_basic.bin",
            15,
            json!({"name": "NEWCH", "freq_hz": 433_500_000, "mode": "FM"}),
        ),
        (
            "synthetic_ftx1_adms_basic.FTX-1",
            7,
            json!({"name": "NEWCH", "freq_hz": 433_500_000, "mode": "FM"}),
        ),
    ] {
        let original = fixture(name);
        let all = ok("channels_get", json!({"path": original}));
        let n = all["count"].as_u64().unwrap();
        assert!(n >= 2);
        let first = all["entries"][0]["slot"].as_i64().unwrap();
        // change a field of an existing channel
        let changed = out(&dir, &format!("{name}.changed"));
        let r = ok(
            "channels_set",
            json!({"path": original, "output": changed, "slot": first, "fields": {"name": "EDITED"}}),
        );
        assert_eq!(r["created"], false);
        assert_eq!(r["changed"], json!(["name"]));
        assert_eq!(r["errors"], 0);
        check_ok(&changed);
        let got = ok("channels_get", json!({"path": changed, "slots": [first]}));
        assert_eq!(got["entries"][0]["name"], "EDITED");
        // the other channels are as they were
        let after = ok("channels_get", json!({"path": changed}));
        assert_eq!(after["count"], n);
        // create a channel in a free slot
        let created = out(&dir, &format!("{name}.created"));
        let r = ok(
            "channels_set",
            json!({"path": original, "output": created, "slot": new_slot, "fields": fields}),
        );
        assert_eq!(r["created"], true);
        check_ok(&created);
        let got = ok(
            "channels_get",
            json!({"path": created, "slots": [new_slot]}),
        );
        assert_eq!(got["entries"][0]["name"], "NEWCH");
        assert_eq!(got["entries"][0]["freq_hz"], 433_500_000);
        assert_eq!(ok("channels_get", json!({"path": created}))["count"], n + 1);
        // delete
        let deleted = out(&dir, &format!("{name}.deleted"));
        let r = ok(
            "channels_delete",
            json!({"path": original, "output": deleted, "slots": [first]}),
        );
        assert_eq!(r["removed"], 1);
        let c = ok("file_check", json!({"path": deleted}));
        assert_eq!(c["ok"], true, "{c}");
        assert_eq!(ok("channels_get", json!({"path": deleted}))["count"], n - 1);
        // refusals
        let e = err(
            "channels_set",
            json!({"path": original, "output": changed, "slot": first, "fields": {"name": "X"}}),
        );
        assert!(e.contains("exists already"), "{e}");
        ok(
            "channels_set",
            json!({"path": original, "output": changed, "slot": first, "fields": {"name": "AGAIN"}, "force": true}),
        );
        let e = err(
            "channels_set",
            json!({"path": original, "output": out(&dir, "n.bin"), "slot": first, "fields": {"nope": 1}}),
        );
        assert!(e.contains("nope: no such field"), "{e}");
        assert!(!Path::new(&out(&dir, "n.bin")).exists());
        let e = err(
            "channels_set",
            json!({"path": original, "output": original, "slot": first, "fields": {}, "force": true}),
        );
        assert!(e.contains("is the input file"), "{e}");
        let e = err(
            "channels_delete",
            json!({"path": original, "output": out(&dir, "d.bin"), "slots": [9999]}),
        );
        assert!(e.contains("no entry in slot 9999"), "{e}");
    }
}

#[test]
fn a_value_the_radio_does_not_take_is_refused_by_the_check_and_nothing_is_written() {
    let dir = scratch("badvalue");
    let o = out(&dir, "bad.bin");
    let e = err(
        "channels_set",
        json!({"path": fixture("synthetic_ft3185_image_basic.bin"), "output": o, "slot": 0,
               "fields": {"mode": "NOT-A-MODE"}}),
    );
    assert!(!e.is_empty());
    assert!(!Path::new(&o).exists(), "{e}");
}

#[test]
fn settings_are_read_and_set_by_path() {
    let dir = scratch("settings");
    let original = fixture("synthetic_ft3185_image_settings.bin");
    let all = ok("settings_get", json!({"path": original}));
    assert_eq!(all["radio"], "FT-3185");
    let apo = ok("settings_get", json!({"path": original, "setting": "apo"}));
    assert_eq!(apo["value"], "8.0H");
    let o = out(&dir, "apo.bin");
    let r = ok(
        "settings_set",
        json!({"path": original, "output": o, "setting": "apo", "value": "OFF"}),
    );
    assert_eq!(r["old"], "8.0H");
    assert_eq!(r["new"], "OFF");
    check_ok(&o);
    assert_eq!(
        ok("settings_get", json!({"path": o, "setting": "apo"}))["value"],
        "OFF"
    );
    let e = err(
        "settings_set",
        json!({"path": original, "output": out(&dir, "x.bin"), "setting": "apo", "value": "NEVER"}),
    );
    assert!(!e.is_empty());
    assert!(!Path::new(&out(&dir, "x.bin")).exists());
    let e = err("settings_get", json!({"path": original, "setting": "nope"}));
    assert!(e.contains("no setting at settings.nope"), "{e}");
    // an FTX-1 RT file has grouped settings; a memory-channel file has none
    let rt = fixture("synthetic_ftx1_rt_settings.FTX1");
    let g = ok(
        "settings_get",
        json!({"path": rt, "setting": "radio_setting.mode_ssb.lcut_freq"}),
    );
    assert!(g["value"].is_number(), "{g}");
    let o = out(&dir, "rt.FTX1");
    ok(
        "settings_set",
        json!({"path": rt, "output": o, "setting": "radio_setting.mode_ssb.lcut_freq", "value": 5}),
    );
    check_ok(&o);
    assert_eq!(
        ok(
            "settings_get",
            json!({"path": o, "setting": "radio_setting.mode_ssb.lcut_freq"})
        )["value"],
        5
    );
    let e = err(
        "settings_get",
        json!({"path": fixture("synthetic_ftx1_image_basic.bin")}),
    );
    assert!(e.contains("no settings"), "{e}");
}

// ---- lookup tools --------------------------------------------------------------------------------------------------

#[test]
fn lookup_tools_read_the_embedded_spec() {
    let v = ok("spec_version", json!({}));
    assert!(v["spec_version"].is_string());
    let l = ok("dict_lookup", json!({"key": "01-01-01"}));
    assert!(l["count"].as_u64().unwrap() >= 1);
    let s = ok("dict_search", json!({"query": "ctcss", "limit": 3}));
    assert!(s["total"].as_u64().unwrap() >= 3);
    assert_eq!(s["shown"], 3);
    let c = ok("cat_describe", json!({"command": "ID;"}));
    assert_eq!(c["read_path"]["admitted"], true);
    let c = ok("cat_describe", json!({"command": "PS1;", "radio": "FTX-1"}));
    assert_eq!(c["read_path"]["admitted"], false);
    let t = ok("tones", json!({"radio": "FT-3185"}));
    assert!(t["dcs"]["values"].as_array().unwrap().len() > 50);
    assert!(err("dict_lookup", json!({"key": " "})).contains("key"));
    assert!(err("dict_search", json!({"query": " "})).contains("search"));
    assert!(
        err("cat_describe", json!({"command": "ID", "radio": "FTX-1x"})).contains("must be one of")
    );
}

// ---- radio tools: the gates and the refusals before any port is opened ----------------------------------------------

fn fake_ports(dir: &Path) -> Ctx {
    let list = json!([
        {"name": "/dev/cu.a", "vid": "26aa", "pid": "0001", "interface": 0},
        {"name": "/dev/cu.b"}
    ]);
    let file = dir.join("ports.json");
    std::fs::write(&file, list.to_string()).unwrap();
    Ctx {
        test_args: vec!["--test-ports".into(), file.display().to_string()],
        ..Ctx::default()
    }
}

#[test]
fn ports_are_listed_without_opening_any() {
    let dir = scratch("ports");
    let ctx = fake_ports(&dir);
    let v = call(&ctx, "radio_list_ports", json!({})).unwrap();
    let ports = v["ports"].as_array().unwrap();
    assert_eq!(ports.len(), 2);
    assert!(ports.iter().all(|p| p["class"].is_string()));
}

#[test]
fn a_port_without_a_script_is_never_opened_and_failures_are_tool_errors() {
    let dir = scratch("noopen");
    let ctx = fake_ports(&dir);
    for (tool, args) in [
        ("radio_identify", json!({"port": "/dev/cu.b"})),
        ("radio_read", json!({"port": "/dev/cu.b", "base64": true})),
        (
            "radio_get_setting",
            json!({"port": "/dev/cu.b", "setting": "radio_setting.mode_ssb.af_treble_gain"}),
        ),
        (
            "radio_get_setting",
            json!({"port": "/dev/cu.b", "setting": "apo", "radio": "ft3185"}),
        ),
        ("radio_get_channel", json!({"port": "/dev/cu.b", "slot": 0})),
    ] {
        let e = call(&ctx, tool, args).unwrap_err();
        assert!(
            e.contains("TEST-ONLY") || e.contains("was opened"),
            "{tool}: {e}"
        );
    }
}

#[test]
fn radio_read_asks_for_exactly_one_destination_and_refuses_what_the_command_refuses() {
    let dir = scratch("readargs");
    let ctx = fake_ports(&dir);
    let both = call(
        &ctx,
        "radio_read",
        json!({"port": "/dev/cu.a", "base64": true, "output": out(&dir, "i.bin")}),
    );
    assert!(both.unwrap_err().contains("exactly one"));
    let neither = call(&ctx, "radio_read", json!({"port": "/dev/cu.a"}));
    assert!(neither.unwrap_err().contains("exactly one"));
    let none = call(
        &ctx,
        "radio_read",
        json!({"port": "/dev/cu.a", "plan": "none", "base64": true}),
    );
    assert!(none.unwrap_err().contains("reads no image"));
    // an existing image file is not overwritten
    let existing = out(&dir, "exists.bin");
    std::fs::write(&existing, b"x").unwrap();
    let e = call(
        &ctx,
        "radio_read",
        json!({"port": "/dev/cu.a", "output": existing}),
    )
    .unwrap_err();
    assert!(e.contains("exists already"), "{e}");
    assert_eq!(std::fs::read(&existing).unwrap(), b"x");
    // options the read path does not have are refused by the command, before a port is opened
    let e = call(
        &ctx,
        "radio_read",
        json!({"port": "/dev/cu.a", "output": out(&dir, "n.bin"), "opt_in": ["link_change"]}),
    )
    .unwrap_err();
    assert!(!e.contains("TEST-ONLY"), "{e}");
    // a setting without a menu item is refused before the radio is asked
    let e = call(
        &ctx,
        "radio_get_setting",
        json!({"port": "/dev/cu.a", "setting": "radio_setting.nothing"}),
    )
    .unwrap_err();
    assert!(e.contains("no FTX-1 menu item"), "{e}");
}

#[test]
fn a_radio_that_goes_away_is_a_tool_error() {
    let dir = scratch("vanish");
    let events = json!([
        {"dir": "h2r", "label": "ID", "hex": "49 44 3b"},
        {"dir": "r2h", "label": "gone", "event": "disconnect"}
    ]);
    let script = dir.join("vanish.json");
    std::fs::write(
        &script,
        json!({"radio": "ftx1", "path": "read", "opt_ins": [], "events": events}).to_string(),
    )
    .unwrap();
    let ctx = Ctx {
        test_args: vec!["--test-transcript".into(), script.display().to_string()],
        ..Ctx::default()
    };
    let e = call(&ctx, "radio_identify", json!({"port": "P"})).unwrap_err();
    assert!(!e.is_empty());
    let e = call(
        &ctx,
        "radio_get_setting",
        json!({"port": "P", "setting": "radio_setting.mode_ssb.af_treble_gain"}),
    )
    .unwrap_err();
    assert!(!e.is_empty());
}

#[test]
fn the_scratch_directory_is_removed() {
    let path;
    {
        let s = Scratch::new().unwrap();
        path = PathBuf::from(s.file("x"));
        std::fs::write(&path, b"x").unwrap();
        assert!(path.exists());
    }
    assert!(!path.exists());
}

// ---- YAML radio documents ------------------------------------------------------------------------------------------

#[test]
fn file_export_takes_a_format_and_the_tools_read_yaml_documents_by_content() {
    let dir = scratch("yaml");
    let original = fixture("synthetic_ft3185_image_basic.bin");
    // without output: the text comes back in an object; json stays the default
    let json_doc = ok("file_export", json!({"path": original, "lossless": true}));
    let y = ok(
        "file_export",
        json!({"path": original, "lossless": true, "format": "yaml"}),
    );
    assert_eq!(y["format"], "yaml");
    let text = y["text"].as_str().unwrap();
    assert_eq!(jayt_core::yaml::document_from_yaml(text).unwrap(), json_doc);
    let e = err("file_export", json!({"path": original, "format": "toml"}));
    assert!(e.contains("json or yaml"), "{e}");
    // with output: the file holds YAML whatever its name says
    let named_json = out(&dir, "doc.json");
    let r = ok(
        "file_export",
        json!({"path": original, "lossless": true, "format": "yaml", "output": named_json}),
    );
    assert_eq!(r["output"], named_json.as_str());
    let written = std::fs::read_to_string(&named_json).unwrap();
    assert!(!written.starts_with('{'));
    assert_eq!(
        jayt_core::yaml::document_from_yaml(&written).unwrap(),
        json_doc
    );
    let named_yaml = out(&dir, "doc.yaml");
    ok(
        "file_export",
        json!({"path": original, "output": named_yaml}),
    );
    assert!(std::fs::read_to_string(&named_yaml)
        .unwrap()
        .starts_with('{'));
    // the document tools take the YAML file as it is
    let from_file = ok("channels_get", json!({"path": original}));
    let from_doc = ok("channels_get", json!({"path": named_json}));
    assert_eq!(from_doc["entries"], from_file["entries"]);
    let s = ok("settings_get", json!({"path": named_json}));
    assert_eq!(s["radio"], "FT-3185");
    // check and import
    let checked = ok("file_check", json!({"path": named_json}));
    assert!(checked.is_object() || checked.is_array(), "{checked}");
    let built = out(&dir, "built.bin");
    ok(
        "file_import",
        json!({"document": named_json, "output": built}),
    );
    assert_eq!(
        std::fs::read(&built).unwrap(),
        std::fs::read(&original).unwrap()
    );
}
