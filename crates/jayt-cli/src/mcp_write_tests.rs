//! Unit tier for the write tier of `jayt mcp` (SPEC R12, R22): the tool table, the plan token (single use, expiry,
//! binding), the order of the refusals and the command line the tools build. Images are made here (zeros are a valid
//! image of either radio). Every refusal that has to come before the radio is shown with a port list whose only port
//! cannot be opened (opening it is an error with the words `TEST-ONLY`), or with the normal backend and a port the
//! computer does not list, which the port check refuses before anything is opened. The recorded write transcripts run in `tests/mcp.rs` (integration tier).

use std::time::Duration;

use serde_json::{json, Value};

use super::*;

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jayt-mcp-write-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn zero_image(dir: &Path, name: &str) -> String {
    let p = dir.join(name);
    std::fs::write(&p, vec![0u8; 129_011]).unwrap();
    p.display().to_string()
}

/// A write-tier context. `silent` selects a port list with one port that cannot be opened; else the normal backend.
fn ctx_with(tier: WriteTier, dir: &Path, silent: bool) -> Ctx {
    let mut test_args = Vec::new();
    if silent {
        let ports = dir.join("ports.json");
        std::fs::write(&ports, json!([{"name": "SILENT"}]).to_string()).unwrap();
        test_args = vec!["--test-ports".to_owned(), ports.display().to_string()];
    }
    Ctx {
        test_args,
        write: Some(Arc::new(tier)),
    }
}

fn ctx(dir: &Path, silent: bool) -> Ctx {
    let backups = dir.join("backups");
    std::fs::create_dir_all(&backups).unwrap();
    ctx_with(WriteTier::new(backups), dir, silent)
}

fn call(ctx: &Ctx, name: &str, args: Value) -> Result<Value, String> {
    let tool = table(true).into_iter().find(|t| t.name == name).unwrap();
    let args = args.as_object().cloned().unwrap();
    validate(&(tool.schema)(), &args)?;
    (tool.run)(ctx, &args)
}

fn count(dir: &Path) -> usize {
    std::fs::read_dir(dir).unwrap().count()
}

// ---- the table -----------------------------------------------------------------------------------------------------

#[test]
fn the_write_tier_adds_exactly_three_tools_and_says_what_they_are() {
    let names: Vec<&str> = tools().iter().map(|t| t.name).collect();
    assert_eq!(
        names,
        ["radio_write_plan", "radio_write", "radio_set_setting"]
    );
    assert!(!table(true).iter().any(|t| t.name == "radio_set_channels"));
    assert_eq!(table(false).len(), 23);
    assert_eq!(table(true).len(), 26);
    for t in listed(true)
        .iter()
        .filter(|t| t.name.starts_with("radio_set") || t.name.starts_with("radio_write"))
    {
        let d = t.description.as_deref().unwrap();
        assert!(d.starts_with("[write, radio] "), "{}: {d}", t.name);
        assert!(d.contains("backup"), "{}: {d}", t.name);
        assert_eq!(t.input_schema["additionalProperties"], false);
        let props = t.input_schema["properties"].as_object().unwrap();
        for forbidden in [
            "backup_dir",
            "backup",
            "confirm",
            "live",
            "allow_write",
            "force",
        ] {
            assert!(!props.contains_key(forbidden), "{} has {forbidden}", t.name);
        }
    }
    // the read-only listing is the one of before
    assert!(listed(false).iter().all(|t| t
        .description
        .as_deref()
        .unwrap()
        .starts_with("[read-only, ")));
}

#[test]
fn without_the_write_tier_the_handlers_refuse_too() {
    let e = radio_write(&Ctx::default(), json!({"token": "x"}).as_object().unwrap()).unwrap_err();
    assert!(e.contains("not enabled"), "{e}");
    let e = radio_write_plan(
        &Ctx::default(),
        json!({"port": "p", "file": "f"}).as_object().unwrap(),
    )
    .unwrap_err();
    assert!(e.contains("not enabled"), "{e}");
}

// ---- the token -----------------------------------------------------------------------------------------------------

fn dummy_plan() -> Plan {
    Plan {
        port: "p".into(),
        radio: "ftx1".into(),
        file: "f".into(),
        sha256: "0".into(),
        options: WriteOptions::default(),
        expires: Instant::now(),
    }
}

#[test]
fn tokens_are_opaque_unique_and_single_use() {
    let tier = WriteTier::new(PathBuf::from("."));
    let a = tier.issue(dummy_plan()).unwrap();
    let b = tier.issue(dummy_plan()).unwrap();
    assert_ne!(a, b);
    assert!(
        a.starts_with("jayt-plan-") && a.len() == "jayt-plan-".len() + 64,
        "{a}"
    );
    assert!(a["jayt-plan-".len()..]
        .chars()
        .all(|c| c.is_ascii_hexdigit()));
    assert_eq!(tier.open_plans(), 2);
    assert!(tier.take(&a).is_ok());
    let e = tier.take(&a).unwrap_err();
    assert!(
        e.contains("unknown plan token") && e.contains("single use"),
        "{e}"
    );
    assert_eq!(tier.open_plans(), 1);
    let e = tier.take("jayt-plan-").unwrap_err();
    assert!(e.contains("unknown plan token"), "{e}");
    assert!(tier.take(&b).is_ok());
}

#[test]
fn an_expired_token_is_refused_and_void() {
    let tier = WriteTier::with_lifetime(PathBuf::from("."), Duration::ZERO);
    let t = tier.issue(dummy_plan()).unwrap();
    let e = tier.take(&t).unwrap_err();
    assert!(e.contains("expired"), "{e}");
    assert_eq!(tier.open_plans(), 0);
    let e = tier.take(&t).unwrap_err();
    assert!(e.contains("unknown plan token"), "{e}");
    // the lifetime of a server is ten minutes
    assert_eq!(TOKEN_LIFETIME, Duration::from_secs(600));
}

#[test]
fn only_so_many_plans_wait_for_their_write() {
    let tier = WriteTier::new(PathBuf::from("."));
    for _ in 0..MAX_OPEN_PLANS {
        tier.issue(dummy_plan()).unwrap();
    }
    let e = tier.issue(dummy_plan()).unwrap_err();
    assert!(e.contains("wait for their write"), "{e}");
    // expired plans make room
    let tier = WriteTier::with_lifetime(PathBuf::from("."), Duration::ZERO);
    for _ in 0..MAX_OPEN_PLANS * 2 {
        tier.issue(dummy_plan()).unwrap();
    }
}

// ---- the command line the tools build ---------------------------------------------------------------------------------

#[test]
fn the_command_line_keeps_every_value_a_value() {
    let options = WriteOptions {
        all_blocks: true,
        ex: BTreeMap::from([("01-01-01".to_owned(), "--live".to_owned())]),
        cat: vec!["--confirm=x".to_owned()],
        opt_ins: BTreeSet::from(["--backup-dir=/".to_owned()]),
    };
    let dry = write_argv("--live", &options, None, "--target");
    assert_eq!(
        dry,
        [
            "write",
            "--port=--live",
            "--all-blocks",
            "--ex=01-01-01=--live",
            "--cat=--confirm=x",
            "--opt-in=--backup-dir=/",
            "--",
            "--target"
        ]
    );
    assert!(!dry.iter().any(|a| a == "--live"));
    let live = write_argv(
        "P",
        &WriteOptions::default(),
        Some((Path::new("/b"), "FTX-1")),
        "t",
    );
    assert_eq!(
        live,
        [
            "write",
            "--port=P",
            "--live",
            "--backup-dir=/b",
            "--confirm=FTX-1",
            "--",
            "t"
        ]
    );
}

#[cfg(unix)]
#[test]
fn the_scratch_directory_is_private_and_never_reused() {
    use std::os::unix::fs::PermissionsExt;
    let a = Scratch::new().unwrap();
    let b = Scratch::new().unwrap();
    assert_ne!(a.0, b.0);
    assert_eq!(
        std::fs::metadata(&a.0).unwrap().permissions().mode() & 0o777,
        0o700
    );
}

// ---- the order of the refusals --------------------------------------------------------------------------------------

#[test]
fn a_plan_opens_no_port_and_a_refused_plan_issues_no_token() {
    let dir = scratch_dir("plan");
    let c = ctx(&dir, true);
    let tier = c.write.clone().unwrap();
    let good = zero_image(&dir, "good.bin");
    let plan = call(
        &c,
        "radio_write_plan",
        json!({"port": "SILENT", "file": good}),
    )
    .unwrap();
    assert_eq!(plan["status"], "dry_run");
    assert_eq!(plan["radio"], "ftx1");
    assert_eq!(plan["bound_to"]["file_sha256"], plan["file_sha256"]);
    assert_eq!(plan["bound_to"]["port"], "SILENT");
    assert!(plan["dry_run"].as_str().unwrap().contains("radio_write"));
    assert_eq!(plan["token_valid_seconds"], 600);
    assert_eq!(tier.open_plans(), 1);
    // refusals: no token is issued, the port stays closed
    let broken = dir.join("broken.bin");
    std::fs::write(&broken, vec![0xFFu8; 129_011]).unwrap();
    let text = std::fs::write(dir.join("text.txt"), b"hello")
        .map(|()| dir.join("text.txt"))
        .unwrap();
    for (args, want) in [
        (
            json!({"port": "SILENT", "file": broken.display().to_string()}),
            "check_failed",
        ),
        (
            json!({"port": "SILENT", "file": text.display().to_string()}),
            "text.txt",
        ),
        (
            json!({"port": "SILENT", "file": good, "ex": {"99-99-99": "1"}}),
            "not_admitted",
        ),
        (
            json!({"port": "SILENT", "file": good, "ex": {"01-01-01": 5}}),
            "must be a string",
        ),
        (
            json!({"port": "SILENT", "file": good, "cat": ["KS030;"]}),
            "cat_settings",
        ),
        (
            json!({"port": "SILENT", "file": good, "opt_ins": ["p105"]}),
            "p105",
        ),
        (json!({"port": " ", "file": good}), "`port` is empty"),
        (
            json!({"port": "SILENT", "file": dir.join("missing.bin").display().to_string()}),
            "missing.bin",
        ),
    ] {
        let e = call(&c, "radio_write_plan", args.clone()).unwrap_err();
        assert!(e.contains(want), "{args}: {e}");
        assert!(!e.contains("TEST-ONLY"), "{e}");
    }
    assert_eq!(tier.open_plans(), 1);
    // an EX set belongs to the FTX-1
    let ft = dir.join("ft3185.bin");
    let f = jayt_core::protocol::frames::Ft3185Frames::load().unwrap();
    let mut bytes = vec![0u8; f.image_size];
    bytes[..f.model_code.len()].copy_from_slice(f.model_code.as_bytes());
    std::fs::write(&ft, &bytes).unwrap();
    let ok = call(
        &c,
        "radio_write_plan",
        json!({"port": "SILENT", "file": ft.display().to_string()}),
    )
    .unwrap();
    assert_eq!(ok["radio"], "ft3185");
    let e = call(
        &c,
        "radio_set_setting",
        json!({"port": "SILENT", "file": ft.display().to_string(), "key": "01-01-01", "value": "+05"}),
    )
    .unwrap_err();
    assert!(e.contains("EX") || e.contains("ex"), "{e}");
    assert_eq!(tier.open_plans(), 2);
    assert_eq!(count(&dir.join("backups")), 0);
}

#[test]
fn a_write_needs_a_live_token_and_the_planned_bytes() {
    let dir = scratch_dir("write");
    let c = ctx(&dir, true);
    let tier = c.write.clone().unwrap();
    let image = zero_image(&dir, "image.bin");
    let no_use = |e: &str| assert!(!e.contains("TEST-ONLY"), "{e}");
    // no token / wrong token
    let e = call(&c, "radio_write", json!({})).unwrap_err();
    assert!(e.contains("missing argument `token`"), "{e}");
    let e = call(&c, "radio_write", json!({"token": "jayt-plan-nope"})).unwrap_err();
    assert!(e.contains("unknown plan token"), "{e}");
    no_use(&e);
    // a changed file voids the token
    let plan = call(
        &c,
        "radio_write_plan",
        json!({"port": "SILENT", "file": image}),
    )
    .unwrap();
    let token = plan["plan_token"].as_str().unwrap().to_owned();
    let mut bytes = std::fs::read(&image).unwrap();
    bytes[10_000] = 1;
    std::fs::write(&image, bytes).unwrap();
    let e = call(&c, "radio_write", json!({"token": token})).unwrap_err();
    assert!(e.contains("has changed since the plan"), "{e}");
    no_use(&e);
    assert_eq!(tier.open_plans(), 0);
    let e = call(&c, "radio_write", json!({"token": token})).unwrap_err();
    assert!(e.contains("unknown plan token"), "{e}");
    // a file that is gone voids it as well
    zero_image(&dir, "image.bin");
    let plan = call(
        &c,
        "radio_write_plan",
        json!({"port": "SILENT", "file": image}),
    )
    .unwrap();
    std::fs::remove_file(&image).unwrap();
    let e = call(&c, "radio_write", json!({"token": plan["plan_token"]})).unwrap_err();
    assert!(e.contains("token is void"), "{e}");
    assert_eq!(tier.open_plans(), 0);
    assert_eq!(count(&dir.join("backups")), 0);
}

#[test]
fn an_expired_token_does_not_write() {
    let dir = scratch_dir("expired");
    let backups = dir.join("backups");
    std::fs::create_dir_all(&backups).unwrap();
    let c = ctx_with(
        WriteTier::with_lifetime(backups.clone(), Duration::ZERO),
        &dir,
        true,
    );
    let image = zero_image(&dir, "image.bin");
    let plan = call(
        &c,
        "radio_write_plan",
        json!({"port": "SILENT", "file": image}),
    )
    .unwrap();
    let e = call(&c, "radio_write", json!({"token": plan["plan_token"]})).unwrap_err();
    assert!(e.contains("expired"), "{e}");
    assert!(!e.contains("TEST-ONLY"), "{e}");
    assert_eq!(count(&backups), 0);
}

#[test]
fn a_valid_token_for_an_unlisted_port_stops_at_the_port_check_and_a_busy_server_keeps_the_token() {
    let dir = scratch_dir("switch");
    // no test options: the backend is the serial one; the port does not exist, so the write ends at the port check
    // (listing opens nothing; had the port been opened the message would be a port error)
    let c = ctx(&dir, false);
    let tier = c.write.clone().unwrap();
    let image = zero_image(&dir, "image.bin");
    let port = if cfg!(windows) {
        "COM9999"
    } else {
        "/dev/jayt-no-such-port"
    };
    let plan = call(&c, "radio_write_plan", json!({"port": port, "file": image})).unwrap();
    let token = plan["plan_token"].as_str().unwrap().to_owned();
    // another write is running: refused, and the token is not used up
    {
        let _busy = tier.running.lock().unwrap();
        let e = call(&c, "radio_write", json!({"token": token})).unwrap_err();
        assert!(e.contains("another write is running"), "{e}");
        assert_eq!(tier.open_plans(), 1);
    }
    let e = call(&c, "radio_write", json!({"token": token})).unwrap_err();
    assert!(
        e.contains("not in the list of this computer's serial ports"),
        "{e}"
    );
    assert!(!e.contains(port) && !e.contains("serial I/O"), "{e}");
    assert!(e.contains("exit code 4"), "{e}");
    assert_eq!(tier.open_plans(), 0);
    assert_eq!(count(&dir.join("backups")), 0);
    // radio_set_setting plans the same way and the write stops at the same place
    let set = call(
        &c,
        "radio_set_setting",
        json!({"port": port, "file": image, "key": "01-01-01", "value": "+05"}),
    )
    .unwrap();
    assert_eq!(
        set["setting"],
        json!({"ex_key": "01-01-01", "value": "+05"})
    );
    assert_eq!(set["details"]["planned_ex"], 1);
    let e = call(&c, "radio_write", json!({"token": set["plan_token"]})).unwrap_err();
    assert!(
        e.contains("not in the list of this computer's serial ports"),
        "{e}"
    );
}

#[test]
fn a_valid_token_reaches_the_transport_only_after_every_gate() {
    // with the made-up port list the live flow gets as far as opening the port: the proof that the refusals above are
    // refusals of the gates, not of a missing backend
    let dir = scratch_dir("reach");
    let c = ctx(&dir, true);
    let image = zero_image(&dir, "image.bin");
    let plan = call(
        &c,
        "radio_write_plan",
        json!({"port": "SILENT", "file": image}),
    )
    .unwrap();
    let e = call(&c, "radio_write", json!({"token": plan["plan_token"]})).unwrap_err();
    assert!(e.contains("TEST-ONLY"), "{e}");
    assert_eq!(count(&dir.join("backups")), 0);
}
