//! Unit tier for `jayt write` (SPEC R11, R22): argument parsing, the order of the refusals, the typed confirmation and
//! the dry run. The images are made here (zeros are a valid image of either radio); no conformance data is read. Every
//! refusal that has to come before the radio is tested with `Backend::Forbidden`, which panics when it is used.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use jayt_core::protocol::frames::Ft3185Frames;
use jayt_serial::Radio;
use serde_json::Value;

use super::radio_cmds::{self, Backend, WriteArgs};
use super::{run, FAILED, NOT_IMPLEMENTED, OK, REFUSED};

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

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("jayt-cli-write-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// A valid FTX-1 image (zeros).
fn ftx1_image(dir: &Path) -> PathBuf {
    let p = dir.join("ftx1.bin");
    std::fs::write(&p, vec![0u8; 129_011]).unwrap();
    p
}

/// A valid FT-3185 image: its model code, then zeros.
fn ft3185_image(dir: &Path) -> PathBuf {
    let f = Ft3185Frames::load().unwrap();
    let mut b = vec![0u8; f.image_size];
    b[..f.model_code.len()].copy_from_slice(f.model_code.as_bytes());
    let p = dir.join("ft3185.bin");
    std::fs::write(&p, b).unwrap();
    p
}

/// An FTX-1 image the check rules call an error.
fn broken_image(dir: &Path) -> PathBuf {
    let p = dir.join("broken.bin");
    std::fs::write(&p, vec![0xFFu8; 129_011]).unwrap();
    p
}

struct Case<'a> {
    file: &'a Path,
    port: Option<&'a str>,
    live: bool,
    backup_dir: Option<&'a Path>,
    confirm: Option<&'a str>,
    ex: Vec<String>,
    cat: Vec<String>,
    opt_ins: Vec<String>,
    capture: Option<&'a Path>,
    stdin_is_terminal: bool,
}

impl<'a> Case<'a> {
    fn new(file: &'a Path) -> Case<'a> {
        Case {
            file,
            port: None,
            live: false,
            backup_dir: None,
            confirm: None,
            ex: vec![],
            cat: vec![],
            opt_ins: vec![],
            capture: None,
            stdin_is_terminal: false,
        }
    }

    fn live(mut self, port: &'a str, dir: &'a Path) -> Case<'a> {
        self.live = true;
        self.port = Some(port);
        self.backup_dir = Some(dir);
        self
    }

    /// Run `jayt write` on `backend`, with `typed` as the standard input.
    fn run(&self, backend: &Backend, json: bool, typed: &str) -> (u8, String, String, usize) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut input = Cursor::new(typed.as_bytes().to_vec());
        let code = radio_cmds::write(
            &WriteArgs {
                file: self.file,
                port: self.port,
                live: self.live,
                backup_dir: self.backup_dir,
                confirm: self.confirm,
                ex: &self.ex,
                cat: &self.cat,
                opt_ins: &self.opt_ins,
                all_blocks: false,
                progress: false,
                capture: self.capture,
                force_capture: false,
                stdin_is_terminal: self.stdin_is_terminal,
                stderr_is_terminal: false,
            },
            backend,
            json,
            &mut input,
            &mut out,
            &mut err,
        );
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
            usize::try_from(input.position()).unwrap(),
        )
    }
}

fn json_of(out: &str) -> Value {
    serde_json::from_str(out.trim()).unwrap_or_else(|e| panic!("{e}: {out}"))
}

#[test]
fn the_dry_run_is_the_default_and_opens_nothing() {
    let dir = scratch("dry");
    let file = ftx1_image(&dir);
    // even with a port named, nothing is opened (Forbidden panics when it is used)
    let mut case = Case::new(&file);
    case.port = Some("/dev/jayt-no-such-port");
    case.ex = vec!["01-01-01=+05".into()];
    let (code, out, err, _) = case.run(&Backend::Forbidden, false, "");
    assert_eq!(code, OK, "{err}");
    assert!(out.starts_with("write: dry_run"), "{out}");
    for word in [
        "planned_blocks:",
        "planned_ex: 1",
        "ranges: 0x",
        "gate: every planned frame",
        "dry_run: no port was opened",
    ] {
        assert!(out.contains(word), "{word}: {out}");
    }
    let (code, out, _, _) = case.run(&Backend::Forbidden, true, "");
    assert_eq!(code, OK);
    let v = json_of(&out);
    assert_eq!(v["command"], "write");
    assert_eq!(v["status"], "dry_run");
    assert_eq!(v["frames"], 0);
    assert!(v["details"]["planned_blocks"].as_u64().unwrap() > 0);
    assert_eq!(v["target_format"], "ftx1_image");
    assert_eq!(v["target_bytes"], 129_011);
    assert!(v["ranges"][0].as_str().unwrap().starts_with("0x"));
    // and through the real entry point, with the real (serial) backend: still no port
    let (code, out, err) = run_args(&["write", s(&file), "--port", "/dev/jayt-no-such-port"]);
    assert_eq!(code, OK, "{err}");
    assert!(out.contains("dry_run"));
    // FT-3185
    let ft = ft3185_image(&dir);
    let (code, out, err, _) = Case::new(&ft).run(&Backend::Forbidden, false, "");
    assert_eq!(code, OK, "{err}");
    assert!(out.contains("planned_frames:"), "{out}");
    // the plan carries the operator hint of the spec for the clone transfer, and the FTX-1 plan has none
    let hint = jayt_core::spec::spec()
        .unwrap()
        .operator_hints("ft3185", "jayt_write")[0]
        .to_owned();
    assert!(out.contains(&format!("operator_hint: {hint}")), "{out}");
    let (_, ftx_out, _, _) = Case::new(&file).run(&Backend::Forbidden, false, "");
    assert!(!ftx_out.contains("operator_hint"), "{ftx_out}");
}

#[test]
fn a_dry_run_can_write_its_capture_and_refuses_to_replace_one() {
    let dir = scratch("capture");
    let file = ftx1_image(&dir);
    let cap = dir.join("cap.json");
    let mut case = Case::new(&file);
    case.capture = Some(&cap);
    let (code, _, err, _) = case.run(&Backend::Forbidden, false, "");
    assert_eq!(code, OK, "{err}");
    let doc: Value = serde_json::from_slice(&std::fs::read(&cap).unwrap()).unwrap();
    assert_eq!(doc["sequence"], "jayt_write");
    assert_eq!(doc["path"], "write");
    assert_eq!(doc["outcome"]["status"], "dry_run");
    assert_eq!(doc["events"].as_array().unwrap().len(), 0);
    let (code, _, err, _) = case.run(&Backend::Forbidden, false, "");
    assert_eq!(code, FAILED);
    assert!(err.contains("already exists"), "{err}");
}

#[test]
fn arguments_are_checked_before_the_plan() {
    let dir = scratch("args");
    let file = ftx1_image(&dir);
    let ft = ft3185_image(&dir);
    let cases: Vec<(&Path, Vec<&str>, &str)> = vec![
        (&file, vec!["--ex", "no-equals"], "expected PP-QQ-RR=VALUE"),
        (&file, vec!["--ex", "=1"], "expected PP-QQ-RR=VALUE"),
        (
            &file,
            vec!["--ex", "01-01-01=1", "--ex", "01-01-01=2"],
            "given twice",
        ),
        (&file, vec!["--cat", "KS030;"], "cat_settings"),
        (&file, vec!["--opt-in", "p105"], "write path"),
        (&file, vec!["--opt-in", "nonsense"], "write path"),
        (&ft, vec!["--ex", "01-01-01=1"], "FT-3185"),
        (&ft, vec!["--opt-in", "rt_extra"], "write path"),
    ];
    for (f, extra, word) in cases {
        let mut args = vec!["write", s(f)];
        args.extend(extra.iter().copied());
        let (code, out, err) = run_args(&args);
        assert_eq!(code, NOT_IMPLEMENTED, "{args:?}: {err}");
        assert!(out.is_empty());
        assert!(err.contains(word), "{args:?}: {err}");
    }
    // the opt-ins and the CAT frame the gate knows are accepted
    let (code, _, err) = run_args(&[
        "write",
        s(&file),
        "--opt-in",
        "cat_settings",
        "--cat",
        "KS030;",
        "--opt-in",
        "rt_extra",
    ]);
    assert_eq!(code, OK, "{err}");
}

#[test]
fn there_is_no_force_and_no_other_way_around_a_refusal() {
    let (code, out, _) = run_args(&["write", "--help"]);
    assert_eq!(code, OK);
    assert!(out.contains("--all-blocks") && out.contains("--force-capture"));
    assert!(
        !out.replace("--force-capture", "").contains("--force"),
        "{out}"
    );
    let dir = scratch("force");
    let file = ftx1_image(&dir);
    for flag in ["--force", "--yes", "--no-check", "--no-backup"] {
        let (code, _, _) = run_args(&["write", s(&file), flag]);
        assert_eq!(code, NOT_IMPLEMENTED, "{flag}");
    }
}

#[test]
fn a_file_that_is_not_a_radio_image_is_not_written() {
    let dir = scratch("format");
    let junk = dir.join("junk.bin");
    std::fs::write(&junk, b"not a radio file").unwrap();
    let (code, _, err) = run_args(&["write", s(&junk)]);
    assert_eq!(code, FAILED, "{err}");
    let (code, _, err) = run_args(&["write", s(&dir.join("missing.bin"))]);
    assert_eq!(code, FAILED, "{err}");
    // an image of an unknown size is not recognised either
    let short = dir.join("short.bin");
    std::fs::write(&short, vec![0u8; 1000]).unwrap();
    let (code, _, _) = run_args(&["write", s(&short)]);
    assert_eq!(code, FAILED);
}

#[test]
fn a_file_with_check_errors_is_refused_in_the_dry_run_and_live() {
    let dir = scratch("check");
    let file = broken_image(&dir);
    let (code, out, err, _) = Case::new(&file).run(&Backend::Forbidden, false, "");
    assert_eq!(code, REFUSED, "{out}");
    assert!(out.is_empty());
    assert!(
        err.contains("error:") && err.contains("no option overrides"),
        "{err}"
    );
    let (code, out, _, _) = Case::new(&file).run(&Backend::Forbidden, true, "");
    assert_eq!(code, REFUSED);
    let v = json_of(&out);
    assert_eq!(
        (v["status"].as_str(), v["reason"].as_str()),
        (Some("refused"), Some("check_failed"))
    );
    assert!(v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["severity"] == "error"));
    let bk = scratch("check-bk");
    let (code, _, _, _) = Case::new(&file)
        .live("p", &bk)
        .run(&Backend::Forbidden, false, "");
    assert_eq!(code, REFUSED);
}

#[test]
fn the_machine_can_refuse_the_plan_before_any_question() {
    let dir = scratch("link");
    let file = ftx1_image(&dir);
    let bk = scratch("link-bk");
    let mut case = Case::new(&file).live("p", &bk);
    case.ex = vec!["03-01-05=1".into()];
    case.confirm = Some("FTX-1");
    case.stdin_is_terminal = true;
    let (code, out, err, read) = case.run(&Backend::Forbidden, false, "FTX-1\n");
    assert_eq!(code, REFUSED, "{out}{err}");
    assert!(err.contains("link_change"), "{err}");
    assert_eq!(read, 0, "nothing was asked");
    assert!(!err.contains("Type FTX-1"));
    // the same item with its opt-in is planned
    case.opt_ins = vec!["link_change".into()];
    let (code, out, err, _) = case.run(&Backend::Refusing, false, "");
    assert_eq!(code, REFUSED, "stops at the not-enabled refusal: {out}");
    assert!(err.contains("not enabled in this build"), "{err}");
}

#[test]
fn a_live_write_checks_its_arguments_in_order_and_before_the_file() {
    let dir = scratch("order");
    let missing = dir.join("missing.bin");
    // no port: usage error (exit 2), before the file is looked at
    let mut case = Case::new(&missing);
    case.live = true;
    let (code, out, err, _) = case.run(&Backend::Forbidden, false, "");
    assert_eq!((code, out.as_str()), (NOT_IMPLEMENTED, ""));
    assert!(err.contains("--port"), "{err}");
    // no backup directory: refused (exit 4)
    case.port = Some("p");
    let (code, _, err, _) = case.run(&Backend::Forbidden, false, "");
    assert_eq!(code, REFUSED);
    assert!(err.contains("--backup-dir"), "{err}");
    let (code, out, _, _) = case.run(&Backend::Forbidden, true, "");
    assert_eq!(code, REFUSED);
    let v = json_of(&out);
    assert_eq!(
        (v["status"].as_str(), v["reason"].as_str()),
        (Some("refused"), Some("backup_dir_missing"))
    );
    // a backup directory that does not exist, and one that is a file
    std::fs::write(&missing, b"x").unwrap();
    let no_dir = dir.join("no-such-dir");
    for bad in [&no_dir, &missing] {
        case.backup_dir = Some(bad);
        let (code, out, err, _) = case.run(&Backend::Forbidden, true, "");
        assert_eq!(code, REFUSED, "{err}");
        assert_eq!(json_of(&out)["reason"], "backup_dir_unusable");
    }
    // a capture file that exists is refused before the port would be opened
    let file = ftx1_image(&dir);
    let existing = dir.join("cap.json");
    std::fs::write(&existing, b"{}").unwrap();
    let mut case = Case::new(&file).live("p", &dir);
    case.capture = Some(&existing);
    let (code, _, err, _) = case.run(&Backend::Forbidden, false, "");
    assert_eq!(code, FAILED);
    assert!(err.contains("already exists"), "{err}");
    // the probe file of the writability test is gone again
    assert!(std::fs::read_dir(&dir).unwrap().all(|e| !e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with(".jayt-write-probe")));
}

#[test]
fn the_confirmation_is_the_exact_model_name() {
    let dir = scratch("confirm");
    let file = ftx1_image(&dir);
    let bk = scratch("confirm-bk");
    // not a terminal and no --confirm
    let case = Case::new(&file).live("p", &bk);
    let (code, out, err, _) = case.run(&Backend::Forbidden, false, "FTX-1\n");
    assert_eq!(code, REFUSED, "{err}");
    assert!(err.contains("--confirm FTX-1"), "{err}");
    assert!(
        out.contains("Plan of the live write"),
        "the plan is shown first: {out}"
    );
    // wrong texts
    for wrong in [
        "", "ftx1", "ftx-1", "FTX-1 ", " FTX-1", "FT-3185", "yes", "FTX-1\n",
    ] {
        let mut case = Case::new(&file).live("p", &bk);
        case.confirm = Some(wrong);
        let (code, _, err, _) = case.run(&Backend::Forbidden, false, "");
        assert_eq!(code, REFUSED, "{wrong:?}");
        assert!(err.contains("does not match FTX-1"), "{wrong:?}: {err}");
    }
    // on a terminal the user types it: right text (with either line end), then the not-enabled refusal
    for typed in ["FTX-1\n", "FTX-1\r\n", "FTX-1"] {
        let mut case = Case::new(&file).live("p", &bk);
        case.stdin_is_terminal = true;
        let (code, _, err, read) = case.run(&Backend::Refusing, false, typed);
        assert_eq!(code, REFUSED, "{typed:?}");
        assert!(err.contains("Type FTX-1"), "{err}");
        assert!(
            err.contains("not enabled in this build"),
            "{typed:?}: {err}"
        );
        assert_eq!(read, typed.len());
    }
    for typed in ["no\n", "ftx-1\n", "\n", ""] {
        let mut case = Case::new(&file).live("p", &bk);
        case.stdin_is_terminal = true;
        let (code, _, err, _) = case.run(&Backend::Forbidden, false, typed);
        assert_eq!(code, REFUSED, "{typed:?}");
        assert!(err.contains("does not match FTX-1"), "{typed:?}: {err}");
    }
    // the FT-3185 is confirmed with its own name
    let ft = ft3185_image(&dir);
    let mut case = Case::new(&ft).live("p", &bk);
    case.confirm = Some("FTX-1");
    let (code, _, err, _) = case.run(&Backend::Forbidden, false, "");
    assert_eq!(code, REFUSED);
    assert!(err.contains("does not match FT-3185"), "{err}");
    // the right name passes the confirmation; both radios pass the switch on the serial backend (checked without
    // running it: no test opens a port); the Refusing backend of the tests keeps the not-enabled refusal tested
    for radio in [Radio::Ft3185, Radio::Ftx1] {
        assert!(super::radio_cmds::live_writes_enabled(
            &Backend::Serial,
            radio
        ));
        assert!(!super::radio_cmds::live_writes_enabled(
            &Backend::Refusing,
            radio
        ));
    }
}

#[test]
fn a_live_write_to_a_real_port_stops_after_the_confirmation_and_opens_nothing() {
    let dir = scratch("serial");
    let file = ftx1_image(&dir);
    let bk = scratch("serial-bk");
    // through the entry point of the program, on the serial backend: the port does not exist, so the write ends at the
    // port check (the port list of this computer; listing opens nothing), not with a port error
    let name = "/dev/jayt-no-such-port";
    let (code, out, err) = run_args(&[
        "write",
        s(&file),
        "--live",
        "--port",
        name,
        "--backup-dir",
        s(&bk),
        "--confirm",
        "FTX-1",
    ]);
    assert_eq!(code, REFUSED, "{err}");
    assert!(
        err.contains("not in the list of this computer's serial ports"),
        "{err}"
    );
    assert!(err.contains("nothing was opened or sent"), "{err}");
    assert!(!err.contains(name) && !err.contains("serial I/O"), "{err}");
    assert!(out.contains("Plan of the live write"), "{out}");
    // JSON: one value, the plan goes to stderr
    let (code, out, err) = run_args(&[
        "--json",
        "write",
        s(&file),
        "--live",
        "--port",
        name,
        "--backup-dir",
        s(&bk),
        "--confirm",
        "FTX-1",
    ]);
    assert_eq!(code, REFUSED);
    let v = json_of(&out);
    assert_eq!(
        (v["status"].as_str(), v["reason"].as_str()),
        (Some("refused"), Some("port_not_offered"))
    );
    assert!(err.contains("Plan of the live write"));
    // nothing was left in the backup directory
    assert_eq!(std::fs::read_dir(&bk).unwrap().count(), 0);
}

#[test]
fn the_flags_of_the_dry_run_do_not_make_a_live_write() {
    let dir = scratch("flags");
    let file = ftx1_image(&dir);
    let bk = scratch("flags-bk");
    // --backup-dir and --confirm without --live change nothing: still a dry run, still no port
    let (code, out, err) = run_args(&[
        "write",
        s(&file),
        "--backup-dir",
        s(&bk),
        "--confirm",
        "FTX-1",
        "--port",
        "/dev/jayt-none",
    ]);
    assert_eq!(code, OK, "{err}");
    assert!(out.contains("dry_run"));
    assert_eq!(std::fs::read_dir(&bk).unwrap().count(), 0);
}

#[test]
fn a_live_write_goes_only_to_an_offered_port_of_the_image_radio() {
    use jayt_serial::{classify, Link, PortInfo};
    let info = |name: &str, vid: u16, pid: u16, i: Option<u8>| PortInfo {
        name: name.to_owned(),
        kind: "usb",
        vid: Some(vid),
        pid: Some(pid),
        manufacturer: None,
        product: None,
        interface: i,
        radios: vec![],
    };
    let links: Vec<Link> = Radio::ALL
        .into_iter()
        .map(|r| Link::for_radio(r).unwrap())
        .collect();
    // synthetic ports only (nothing is listed or opened): the FTX-1 bridge (CAT-1 offered, CAT-2 not) and the FT-3185
    let list = classify(
        vec![
            info("ftx1-cat1", 0x10c4, 0xea70, Some(0)),
            info("ftx1-cat2", 0x10c4, 0xea70, Some(1)),
            info("ft3185", 0x26aa, 0x002d, None),
        ],
        &links,
    );
    let check = radio_cmds::check_port_for_write;
    assert_eq!(check(&list, "ftx1-cat1", Radio::Ftx1), Ok(()));
    assert_eq!(check(&list, "ft3185", Radio::Ft3185), Ok(()));
    let e = check(&list, "ftx1-cat2", Radio::Ftx1).unwrap_err();
    assert!(e.contains("not a programming port"), "{e}");
    let e = check(&list, "ft3185", Radio::Ftx1).unwrap_err();
    assert!(e.contains("a port of the FT-3185, not of the FTX-1"), "{e}");
    let e = check(&list, "ftx1-cat1", Radio::Ft3185).unwrap_err();
    assert!(e.contains("a port of the FTX-1, not of the FT-3185"), "{e}");
    let e = check(&list, "nowhere", Radio::Ftx1).unwrap_err();
    assert!(e.contains("not in the list"), "{e}");
    assert!(e.contains("nothing was opened or sent"), "{e}");
}
