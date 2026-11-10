//! The scripted radio must not exist in a release build, and the application has no command that writes to a radio
//! (AGENTS.md, "Radio safety"; SPEC R17).
//!
//! `ScriptedRadios` is compiled only under `cfg(test)` or the `integration` feature. This file is compiled only without
//! that feature, which is how the unit tier (`cargo test --workspace`) builds the executable: so the unit tier proves, on
//! the real executable, that the test radio and the write commands are not in it, and (as a control) that the real serial
//! radio is, so the search can find names at all.
#![cfg(not(feature = "integration"))]

fn executable() -> Vec<u8> {
    std::fs::read(env!("CARGO_BIN_EXE_jayt-desktop")).expect("read the executable")
}

fn has(bytes: &[u8], needle: &str) -> bool {
    let n = needle.as_bytes();
    bytes.windows(n.len()).any(|w| w == n)
}

#[test]
fn the_executable_does_not_contain_the_scripted_radio() {
    let bytes = executable();
    assert!(
        has(&bytes, "SerialRadios"),
        "control: the real radio's name is in the executable"
    );
    for name in ["ScriptedRadios", "TEST-ONLY", "ScriptedTransport"] {
        assert!(!has(&bytes, name), "{name} is in the executable");
    }
}

#[test]
fn the_executable_has_no_write_command() {
    let bytes = executable();
    assert!(
        has(&bytes, "list_ports") && has(&bytes, "allow-list-ports"),
        "control: the read commands are in the executable"
    );
    for name in ["write_plan", "allow-write-plan", "allow-write"] {
        assert!(!has(&bytes, name), "{name} is in the executable");
    }
}
