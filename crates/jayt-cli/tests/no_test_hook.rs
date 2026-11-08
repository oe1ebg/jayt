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
        &["read", "--port", "p", "--test-stdout-terminal"],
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
    assert!(!has(b"TEST-ONLY"), "the test backend is in the binary");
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
