//! CLI end to end (SPEC R22 integration tier): the note of the RT FT-3185 build for a value the RT record cannot store
//! (`auto_step`, `bell`) reaches the user of `jayt import`, on stderr and in the `--json` notes array, and both output
//! modes build the same file.
#![cfg(feature = "integration")]

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

const NOTE: &str = "pmg.channels[0]: bell=2 not stored by the RT file";

fn jayt(args: &[&str]) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_jayt"))
        .args(args)
        .output()
        .expect("run jayt");
    (
        o.status.code().expect("exit code"),
        String::from_utf8(o.stdout).unwrap(),
        String::from_utf8(o.stderr).unwrap(),
    )
}

fn scratch(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jayt-rt-notes-{}-{tag}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run_import(template: &Path, doc: &Path, out: &Path, json_output: bool) -> (i32, String, String) {
    let mut args = vec![];
    if json_output {
        args.push("--json");
    }
    args.extend([
        "import",
        doc.to_str().unwrap(),
        "-o",
        out.to_str().unwrap(),
        "--template",
        template.to_str().unwrap(),
    ]);
    jayt(&args)
}

#[test]
fn an_rt_note_reaches_the_import_output_and_the_json_notes() {
    let template = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance/files/synthetic_ft3185_rt_basic.FT3185");
    let bytes = std::fs::read(&template).unwrap();
    let mut doc = jayt_core::parse(&bytes)
        .unwrap()
        .export(jayt_core::ExportOptions {
            mode: jayt_core::ExportMode::Lossless,
            country: None,
        })
        .unwrap();
    let dir = scratch("edited");
    let plain_path = dir.join("plain.json");
    std::fs::write(&plain_path, serde_json::to_vec(&doc).unwrap()).unwrap();
    doc["pmg"]["channels"][0]["bell"] = json!(2);
    let edited_path = dir.join("edited.json");
    std::fs::write(&edited_path, serde_json::to_vec(&doc).unwrap()).unwrap();

    // human output: the note goes to stderr
    let out_edited = dir.join("edited.FT3185");
    let (code, _, err) = run_import(&template, &edited_path, &out_edited, false);
    assert_eq!(code, 0, "{err}");
    assert!(err.contains(&format!("note: {NOTE}")), "{err}");

    // --json: the note is in the notes array of the one value on stdout
    let out_json = dir.join("edited_json.FT3185");
    let (code, out, err) = run_import(&template, &edited_path, &out_json, true);
    assert_eq!(code, 0, "{err}");
    let v: Value = serde_json::from_str(out.trim()).unwrap();
    let notes: Vec<&str> = v["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(notes.contains(&NOTE), "{notes:?}");

    // the unedited document gives no such note
    let out_plain = dir.join("plain.FT3185");
    let (code, _, err) = run_import(&template, &plain_path, &out_plain, false);
    assert_eq!(code, 0, "{err}");
    assert!(!err.contains("not stored by the RT file"), "{err}");
    // The note changes no byte: both output modes build the same file from the edited document. (Not compared with
    // the unedited document's file: the vendor part of an entry applies only while the entry still has its
    // `radio_digest`, which covers the edited keys; that is the behaviour from before the notes existed.)
    assert_eq!(
        std::fs::read(&out_edited).unwrap(),
        std::fs::read(&out_json).unwrap()
    );
}
