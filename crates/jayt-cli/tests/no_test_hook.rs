//! The scripted-transport option must not exist in a release build (AGENTS.md, "Radio safety"; SPEC R11).
//!
//! `--test-transcript` is compiled only under `cfg(test)` or the `integration` feature. This file is compiled only
//! without that feature, which is how the unit tier (`cargo test --workspace`) builds the binary: so the unit tier
//! proves, on the real binary, that the option is rejected and that its name is not even in the executable.
#![cfg(not(feature = "integration"))]

use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_jayt")
}

#[test]
fn the_test_option_is_rejected() {
    for args in [
        &["--test-transcript", "x", "ports"][..],
        &["--test-ports", "x", "ports"],
        &["identify", "--test-ports", "x"],
        &["identify", "--port", "p", "--test-transcript", "x"],
        &["read", "--port", "p", "-o", "x", "--test-transcript", "x"],
        &["--test-stdout-terminal", "ports"],
        &["--test-stderr-terminal", "ports"],
        &[
            "--test-backup-transcript",
            "x",
            "--test-transcript",
            "y",
            "ports",
        ],
        &["write", "f", "--test-transcript", "x"],
        &["write", "f", "--test-backup-transcript", "x"],
        &["write", "f", "--live", "--port", "p", "--test-ports", "x"],
        &["read", "--port", "p", "--test-stdout-terminal"],
        // `jayt mcp` passes these on to the commands behind its tools; in a release build it cannot be given them
        &["mcp", "--test-ports", "x"],
        &["mcp", "--test-transcript", "x"],
        &["--test-ports", "x", "mcp"],
        &["--test-transcript", "x", "mcp"],
    ] {
        let o = Command::new(bin()).args(args).output().unwrap();
        assert_eq!(o.status.code(), Some(2), "{args:?}");
        let err = String::from_utf8(o.stderr).unwrap();
        assert!(err.contains("unexpected argument"), "{err}");
        assert!(o.stdout.is_empty());
    }
}

#[test]
fn the_executable_does_not_contain_the_option_or_the_scripted_transport() {
    let bytes = std::fs::read(bin()).unwrap();
    let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
    assert!(!has(b"test-transcript"), "the option name is in the binary");
    assert!(!has(b"test_transcript"), "the field name is in the binary");
    assert!(!has(b"test-ports"), "the option name is in the binary");
    assert!(!has(b"test_ports"), "the field name is in the binary");
    assert!(
        !has(b"test-stdout-terminal"),
        "the option name is in the binary"
    );
    assert!(
        !has(b"test_stdout_terminal"),
        "the field name is in the binary"
    );
    assert!(
        !has(b"test-stderr-terminal"),
        "the option name is in the binary"
    );
    assert!(
        !has(b"test_stderr_terminal"),
        "the field name is in the binary"
    );
    assert!(
        !has(b"test-backup-transcript"),
        "the option name is in the binary"
    );
    assert!(
        !has(b"test_backup_transcript"),
        "the field name is in the binary"
    );
    assert!(!has(b"TEST-ONLY"), "the test backend is in the binary");
}

/// The server of a normal build (no test hook) lists the read-only tools and no tool that writes to a radio.
#[test]
fn the_server_of_a_normal_build_has_no_write_tool() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::Stdio;
    let mut child = Command::new(bin())
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut ask = |line: &str| {
        writeln!(stdin, "{line}").unwrap();
        stdin.flush().unwrap();
        let mut answer = String::new();
        out.read_line(&mut answer).unwrap();
        answer
    };
    let init = ask(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}"#,
    );
    assert!(init.contains("\"serverInfo\""), "{init}");
    let listed = ask(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        listed.contains("\"file_detect\"") && listed.contains("\"radio_read\""),
        "{listed}"
    );
    for write_tool in [
        "radio_write",
        "radio_set_setting",
        "radio_set_channels",
        "radio_write_plan",
    ] {
        assert!(
            !listed.contains(&format!("\"{write_tool}\"")),
            "{write_tool}"
        );
    }
    assert_eq!(listed.matches("[read-only, ").count(), 23, "{listed}");
}

#[test]
fn help_does_not_mention_the_option() {
    let o = Command::new(bin()).arg("--help").output().unwrap();
    assert!(!String::from_utf8(o.stdout)
        .unwrap()
        .contains("test-transcript"));
    let o = Command::new(bin())
        .args(["ports", "--help"])
        .output()
        .unwrap();
    assert!(!String::from_utf8(o.stdout).unwrap().contains("test-ports"));
}

fn scratch(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("jayt-cli-nohook-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A live write on a normal build stops after the confirmation with exit 4 and the not-enabled message. The port does
/// not exist: had the program tried to open it, the message would be a port error. Nothing is stored either.
#[test]
fn a_live_write_on_a_normal_build_opens_no_port() {
    let dir = scratch("live");
    let ftx1 = dir.join("ftx1.bin");
    std::fs::write(&ftx1, vec![0u8; 129_011]).unwrap();
    let backups = dir.join("backups");
    std::fs::create_dir_all(&backups).unwrap();
    let port = if cfg!(windows) {
        "COM9999"
    } else {
        "/dev/jayt-no-such-port"
    };
    let run = |args: &[&str]| {
        let o = Command::new(bin()).args(args).output().unwrap();
        (
            o.status.code().unwrap(),
            String::from_utf8(o.stdout).unwrap(),
            String::from_utf8(o.stderr).unwrap(),
        )
    };
    let file = ftx1.to_str().unwrap();
    let b = backups.to_str().unwrap();
    let (code, out, err) = run(&[
        "write",
        file,
        "--live",
        "--port",
        port,
        "--backup-dir",
        b,
        "--confirm",
        "FTX-1",
    ]);
    assert_eq!(code, 4, "{err}");
    assert!(
        err.contains("live writes to a radio are not enabled in this build"),
        "{err}"
    );
    assert!(err.contains("Before the first live write"), "{err}");
    assert!(!err.contains(port) && !err.contains("serial I/O"), "{err}");
    assert!(out.contains("Plan of the live write"), "{out}");
    assert_eq!(std::fs::read_dir(&backups).unwrap().count(), 0);
    // --json: one value, the same refusal
    let (code, out, _) = run(&[
        "--json",
        "write",
        file,
        "--live",
        "--port",
        port,
        "--backup-dir",
        b,
        "--confirm",
        "FTX-1",
    ]);
    assert_eq!(code, 4);
    assert!(out.contains("\"writes_not_enabled\""), "{out}");
    // a wrong confirmation is refused earlier, a missing port or directory earlier still
    let (code, _, err) = run(&[
        "write",
        file,
        "--live",
        "--port",
        port,
        "--backup-dir",
        b,
        "--confirm",
        "yes",
    ]);
    assert_eq!(code, 4);
    assert!(err.contains("does not match"), "{err}");
    let (code, _, _) = run(&[
        "write",
        file,
        "--live",
        "--backup-dir",
        b,
        "--confirm",
        "FTX-1",
    ]);
    assert_eq!(code, 2);
    let (code, _, _) = run(&[
        "write",
        file,
        "--live",
        "--port",
        port,
        "--confirm",
        "FTX-1",
    ]);
    assert_eq!(code, 4);
    // the dry run is the default and works on a normal build
    let (code, out, err) = run(&["write", file, "--port", port]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("dry_run"), "{out}");
}
