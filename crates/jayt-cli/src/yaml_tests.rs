//! Unit tier for the YAML radio documents of the CLI (SPEC R11, R22): `export --format`, `convert --format`, and the
//! commands that read a document (`import`, `convert`, `check`, templates) taking JSON or YAML by content, never by
//! the file name. The input is a synthetic FT-3185 image made here.

use std::path::PathBuf;

use serde_json::Value;

use super::{run, FAILED, OK};

fn run_args(args: &[&str]) -> (u8, String, String) {
    let args: Vec<String> = std::iter::once("jayt")
        .chain(args.iter().copied())
        .map(String::from)
        .collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(&args, &mut out, &mut err);
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

/// A file in a directory of its own: tests run in parallel and reuse file names.
fn temp(name: &str, bytes: &[u8]) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("jayt-cli-yaml-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, bytes).unwrap();
    p
}

fn s(p: &std::path::Path) -> &str {
    p.to_str().unwrap()
}

fn image() -> PathBuf {
    let mut image = vec![0u8; 6356];
    image[..6].copy_from_slice(b"AH087N");
    temp("yaml_image.bin", &image)
}

fn json_of(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn yaml_of(text: &str) -> Value {
    jayt_core::yaml::document_from_yaml(text).unwrap()
}

#[test]
fn export_yaml_is_the_same_document_as_json() {
    let f = image();
    let (code, json, err) = run_args(&["export", s(&f)]);
    assert_eq!((code, err.as_str()), (OK, ""));
    assert!(json.starts_with('{'));
    for lossless in [false, true] {
        let mut a = vec!["export", s(&f)];
        if lossless {
            a.push("--lossless");
        }
        let (_, json, _) = run_args(&a);
        a.extend(["--format", "yaml"]);
        let (code, yaml, err) = run_args(&a);
        assert_eq!((code, err.as_str()), (OK, ""));
        assert!(yaml.ends_with('\n') && !yaml.starts_with('{') && !yaml.starts_with("---"));
        assert_eq!(yaml_of(&yaml), json_of(&json));
        // block style: one key per line, no flow braces except the empty ones
        assert!(yaml
            .lines()
            .all(|l| !l.contains(": {\"") && !l.contains(": [\"")));
    }
    let (code, _, err) = run_args(&["export", s(&f), "--format", "toml"]);
    assert_eq!(code, 2, "{err}");
}

#[test]
fn the_output_file_name_does_not_choose_the_format() {
    let f = image();
    // .yaml without --format: JSON
    let a = temp("named.yaml", b"");
    assert_eq!(run_args(&["export", s(&f), "-o", s(&a)]).0, OK);
    let text = std::fs::read_to_string(&a).unwrap();
    assert!(text.starts_with('{'), "{text}");
    // .json with --format yaml: YAML
    let b = temp("named.json", b"");
    assert_eq!(
        run_args(&["export", s(&f), "--format", "yaml", "-o", s(&b)]).0,
        OK
    );
    let text = std::fs::read_to_string(&b).unwrap();
    assert!(!text.starts_with('{'), "{text}");
    assert_eq!(yaml_of(&text)["radio"], "FT-3185");
}

#[test]
fn import_reads_yaml_by_content_and_rebuilds_the_file() {
    let f = image();
    let original = std::fs::read(&f).unwrap();
    let (_, yaml, _) = run_args(&["export", s(&f), "--lossless", "--format", "yaml"]);
    // a name that says JSON, content that is YAML
    let doc = temp("doc_named.json", yaml.as_bytes());
    let out = temp("yaml_import.bin", b"");
    let (code, _, err) = run_args(&["import", s(&doc), "-o", s(&out)]);
    assert_eq!(code, OK, "{err}");
    assert_eq!(std::fs::read(&out).unwrap(), original);
    // the same with the file as the template, and a YAML document as the template
    for tpl in [&f, &doc] {
        let (code, _, err) = run_args(&["import", s(&doc), "-o", s(&out), "--template", s(tpl)]);
        assert_eq!(code, OK, "{err}");
        assert_eq!(std::fs::read(&out).unwrap(), original);
    }
    // --json output stays JSON
    let (code, stdout, err) = run_args(&["--json", "import", s(&doc), "-o", s(&out)]);
    assert_eq!(code, OK, "{err}");
    json_of(stdout.trim());
}

#[test]
fn bad_documents_are_refused_with_a_message_that_names_the_problem() {
    let out = temp("yaml_bad_out.bin", b"");
    let cases: [(&str, &[u8], &str); 5] = [
        (
            "anchor.yaml",
            b"radio: FT-3185\nx: &a 1\ny: *a\n",
            "anchors",
        ),
        ("tag.yaml", b"radio: FT-3185\nx: !!str 1\n", "tags"),
        ("dup.yaml", b"radio: FT-3185\nradio: FTX-1\n", "duplicate"),
        ("text.txt", b"hello world\n", "not a radio document"),
        ("binary.bin", &[0u8, 1, 2, 3], "not a radio document"),
    ];
    for (name, content, expect) in cases {
        let doc = temp(name, content);
        let (code, _, err) = run_args(&["import", s(&doc), "-o", s(&out)]);
        assert_eq!(code, FAILED, "{name}");
        assert!(err.contains(expect), "{name}: {err}");
        let (code, _, err) = run_args(&["convert", s(&doc), "--to-radio", "FTX-1", "-o", s(&out)]);
        assert_eq!(code, FAILED, "{name}");
        assert!(err.contains(expect), "{name}: {err}");
    }
    // a broken template document is named as such
    let f = image();
    let (_, yaml, _) = run_args(&["export", s(&f), "--format", "yaml"]);
    let doc = temp("good.yaml", yaml.as_bytes());
    let tpl = temp("bad_tpl.yaml", b"radio: &a FT-3185\n");
    let (code, _, err) = run_args(&["import", s(&doc), "-o", s(&out), "--template", s(&tpl)]);
    assert_eq!(code, FAILED);
    assert!(err.contains("anchors"), "{err}");
}

#[test]
fn convert_reads_and_writes_both_formats() {
    let f = image();
    let (_, yaml, _) = run_args(&["export", s(&f), "--format", "yaml"]);
    let doc = temp("conv_in.yaml", yaml.as_bytes());
    let out = temp("conv_out.txt", b"");
    // default: JSON
    let (code, _, err) = run_args(&["convert", s(&doc), "--to-radio", "FTX-1", "-o", s(&out)]);
    assert_eq!(code, OK, "{err}");
    let as_json = json_of(&std::fs::read_to_string(&out).unwrap());
    assert_eq!(as_json["radio"], "FTX-1");
    // --format yaml: the same fragment as YAML
    let (code, _, err) = run_args(&[
        "convert",
        s(&doc),
        "--to-radio",
        "FTX-1",
        "--format",
        "yaml",
        "-o",
        s(&out),
    ]);
    assert_eq!(code, OK, "{err}");
    assert_eq!(yaml_of(&std::fs::read_to_string(&out).unwrap()), as_json);
    // a YAML template document
    let (_, ftx, _) = run_args(&["export", s(&f), "--format", "yaml"]);
    let tpl = temp("conv_tpl.yaml", ftx.as_bytes());
    let (code, _, err) = run_args(&[
        "convert",
        s(&temp("conv_ftx1.yaml", b"radio: FTX-1\nchannels: []\n")),
        "--to-radio",
        "FT-3185",
        "--template",
        s(&tpl),
        "-o",
        s(&out),
    ]);
    assert_eq!(code, OK, "{err}");
    assert_eq!(
        json_of(&std::fs::read_to_string(&out).unwrap())["radio"],
        "FT-3185"
    );
    // a template that is neither a document nor a file
    let junk = temp("conv_junk.txt", b"nothing\n");
    let (code, _, _) = run_args(&[
        "convert",
        s(&doc),
        "--to-radio",
        "FTX-1",
        "--template",
        s(&junk),
        "-o",
        s(&out),
    ]);
    assert_ne!(code, OK);
}

#[test]
fn check_reads_a_yaml_document() {
    let f = image();
    let (_, yaml, _) = run_args(&["export", s(&f), "--lossless", "--format", "yaml"]);
    let doc = temp("check_doc.txt", yaml.as_bytes());
    let (code, _, err) = run_args(&["check", s(&doc)]);
    assert_eq!(code, OK, "{err}");
    let (code, out, _) = run_args(&["--json", "check", s(&doc)]);
    assert_eq!(code, OK);
    assert!(json_of(out.trim()).is_object() || json_of(out.trim()).is_array());
}
