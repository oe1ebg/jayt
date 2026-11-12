//! Unit tier of the write flow: the order of the checks, the plan id (single use, expiry, binding), the typed
//! confirmation, and the refusal on a real port before anything is opened. No port is ever opened: a port without a radio
//! fails the test when it is.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use jayt_core::ports::PortInfo;
use jayt_serial::live::LiveError;
use jayt_serial::transcript::Transcript;
use jayt_serial::{ClassifiedPort, Link, ScriptedTransport};

use super::super::{Radios, ScriptedRadios, SerialRadios};
use super::*;

const PORT: &str = "/dev/cu.jayt-fake";

fn conformance() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../conformance")
}

/// The target image of a write transcript of the corpus.
fn image(transcript: &str, key: &str) -> Vec<u8> {
    Transcript::from_file(&conformance().join("protocol").join(transcript), false)
        .unwrap()
        .image_arg(key)
        .unwrap()
        .clone()
}

fn ftx1_image() -> Vec<u8> {
    image("ftx1_write_ok.transcript.json", "target")
}

fn ft3185_image() -> Vec<u8> {
    image("ft3185_write_ok.transcript.json", "target")
}

fn port_of(radio: Radio) -> PortInfo {
    let l = Link::for_radio(radio).unwrap();
    PortInfo {
        name: PORT.into(),
        kind: "usb",
        vid: Some(l.vid),
        pid: Some(l.pid),
        manufacturer: None,
        product: None,
        interface: None,
        radios: vec![],
    }
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jayt-desktop-write-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A radio list with one FTX-1 port whose radio never answers (a port that must not be opened by a plan).
fn scripted(writes_reach: bool) -> Box<dyn Radios> {
    let r = ScriptedRadios::new(vec![port_of(Radio::Ftx1)], |p| {
        (p == PORT).then(|| ScriptedTransport::new(vec![]))
    });
    if writes_reach {
        Box::new(r)
    } else {
        Box::new(NoWrites(r))
    }
}

/// The scripted radio with the trait's default for writes: what the serial radio gets. `run_write` is the trait's own, the
/// real-port entry of `jayt-serial` (which refuses a write before it opens a port).
struct NoWrites(ScriptedRadios);

impl Radios for NoWrites {
    fn ports(&self) -> Result<Vec<ClassifiedPort>, String> {
        self.0.ports()
    }
    fn run(
        &self,
        request: &Request,
        port: &str,
        progress: &mut dyn FnMut(&jayt_core::protocol::session::Progress),
    ) -> Result<jayt_serial::live::Run, LiveError> {
        self.0.run(request, port, progress)
    }
}

/// Counts how often the radio was reached, to prove a refusal came first.
struct Counting {
    inner: ScriptedRadios,
    reached: Arc<AtomicUsize>,
}

impl Radios for Counting {
    fn ports(&self) -> Result<Vec<ClassifiedPort>, String> {
        self.inner.ports()
    }
    fn run(
        &self,
        request: &Request,
        port: &str,
        progress: &mut dyn FnMut(&jayt_core::protocol::session::Progress),
    ) -> Result<jayt_serial::live::Run, LiveError> {
        self.reached.fetch_add(1, Ordering::SeqCst);
        self.inner.run(request, port, progress)
    }
    fn writes_enabled(&self) -> bool {
        true
    }
    fn run_write(
        &self,
        request: &Request,
        port: &str,
        save_backup: &mut dyn FnMut(&Backup) -> Result<(), String>,
        progress: &mut dyn FnMut(&jayt_core::protocol::session::Progress),
    ) -> Result<jayt_serial::live::Run, LiveError> {
        self.reached.fetch_add(1, Ordering::SeqCst);
        self.inner.run_write(request, port, save_backup, progress)
    }
}

fn args() -> WritePlanArgs {
    WritePlanArgs {
        port: PORT.into(),
        ..WritePlanArgs::default()
    }
}

fn reason(e: &CommandError) -> &str {
    match e {
        CommandError::Refused { reason, .. } => reason,
        other => panic!("not a refusal: {other}"),
    }
}

fn go(plan_id: &str, confirmation: &str) -> WriteArgs {
    WriteArgs {
        plan_id: plan_id.into(),
        confirmation: confirmation.into(),
    }
}

fn planned(s: &Service) -> WritePlan {
    s.write_plan(&args(), "target.bin", ftx1_image()).unwrap()
}

#[test]
fn a_plan_is_the_dry_run_and_opens_nothing() {
    let reached = Arc::new(AtomicUsize::new(0));
    let s = Service::new(Box::new(Counting {
        inner: ScriptedRadios::new(vec![port_of(Radio::Ftx1)], |_| None),
        reached: reached.clone(),
    }));
    let plan = planned(&s);
    assert_eq!(plan.status, "dry_run");
    assert_eq!(plan.radio, "ftx1");
    assert_eq!(plan.model, "FTX-1");
    assert_eq!(plan.confirmation, "FTX-1");
    assert_eq!(plan.frames, 0, "a dry run sends nothing");
    assert_eq!(plan.target_format, "ftx1_image");
    assert_eq!(
        plan.target_sha256,
        jayt_serial::capture::sha256_hex(&ftx1_image())
    );
    assert!(plan.ranges.len() >= 2 && plan.ranges[0].starts_with("0x"));
    assert!(plan.details["planned_blocks"].as_u64().unwrap() > 0);
    assert!(!plan.steps.is_empty());
    assert!(plan.plan_id.as_deref().unwrap().starts_with("jayt-plan-"));
    assert_eq!(plan.valid_seconds, 600);
    assert_eq!(s.writes.open_plans(), 1);
    assert_eq!(reached.load(Ordering::SeqCst), 0, "no port was opened");
    // the answer the web view gets has the plan and no bytes of the image
    let sent = serde_json::to_string(&plan).unwrap();
    assert!(sent.contains("plan_id") && !sent.contains("target\":"));
}

#[test]
fn a_plan_on_a_real_radio_says_that_live_writes_are_not_enabled() {
    let s = Service::new(scripted(false));
    assert!(!planned(&s).live_writes_enabled);
    let s = Service::new(scripted(true));
    assert!(planned(&s).live_writes_enabled);
}

#[test]
fn a_plan_refuses_before_anything_is_opened() {
    let s = Service::new(Box::new(ScriptedRadios::new(
        vec![port_of(Radio::Ftx1)],
        |_| panic!("nothing may be opened"),
    )));
    // a port the list does not offer
    let mut a = args();
    a.port = "/dev/not-listed".into();
    assert!(matches!(
        s.write_plan(&a, "t.bin", ftx1_image()),
        Err(CommandError::PortNotOffered(_))
    ));
    // bad items
    let mut a = args();
    a.ex = vec!["not-an-item".into()];
    assert!(matches!(
        s.write_plan(&a, "t.bin", ftx1_image()),
        Err(CommandError::Request(_))
    ));
    // not an image: unknown bytes; a document of another format
    let e = s.write_plan(&args(), "x.bin", vec![1, 2, 3]).unwrap_err();
    assert_eq!(reason(&e), "unrecognised");
    let json = std::fs::read(conformance().join("MANIFEST.json")).unwrap();
    let e = s.write_plan(&args(), "m.json", json).unwrap_err();
    assert!(matches!(reason(&e), "unrecognised" | "format_not_accepted"));
    // the image of the other radio on an FTX-1 port
    let e = s.write_plan(&args(), "ft.bin", ft3185_image()).unwrap_err();
    assert_eq!(reason(&e), "radio_mismatch");
    // an image the check calls wrong: the other transcript's target patches a value out of range
    let bad = image("ftx1_write_rt_extra.transcript.json", "target");
    let e = s.write_plan(&args(), "bad.bin", bad).unwrap_err();
    assert_eq!(reason(&e), "check_failed");
    assert_eq!(s.writes.open_plans(), 0, "no refusal leaves a plan");
}

#[test]
fn an_opt_in_of_the_read_path_or_an_unknown_word_is_refused_by_the_plan() {
    let s = Service::new(scripted(true));
    for key in ["p105", "everything", ""] {
        let mut a = args();
        a.opt_ins = vec![key.into()];
        let e = s.write_plan(&a, "t.bin", ftx1_image()).unwrap_err();
        assert!(
            matches!(e, CommandError::Live(LiveError::Request(_))),
            "{key:?}: {e}"
        );
    }
    assert_eq!(s.writes.open_plans(), 0);
}

#[test]
fn the_gate_refuses_a_set_the_write_set_does_not_have_and_gives_no_plan() {
    // a CAT link item needs its opt-in: the plan is refused by the machine's gate, with no plan id
    let s = Service::new(scripted(true));
    let mut a = args();
    a.ex = vec!["03-01-05=1".into()];
    let plan = s.write_plan(&a, "t.bin", ftx1_image()).unwrap();
    assert_eq!(plan.status, "refused");
    assert_eq!(plan.reason.as_deref(), Some("link_change"));
    assert!(plan.plan_id.is_none());
    assert_eq!(s.writes.open_plans(), 0);
    // and `write` has nothing to take
    let e = s.write(&go("whatever", "FTX-1"), &mut |_| {}).unwrap_err();
    assert_eq!(reason(&e), "unknown_plan");
}

#[test]
fn write_refuses_in_the_order_of_the_command_line_and_keeps_the_plan_until_the_attempt() {
    let reached = Arc::new(AtomicUsize::new(0));
    let s = Service::new(Box::new(Counting {
        inner: ScriptedRadios::new(vec![port_of(Radio::Ftx1)], |_| {
            Some(ScriptedTransport::new(vec![]))
        }),
        reached: reached.clone(),
    }));
    let id = planned(&s).plan_id.unwrap();
    // 1. an unknown id (before the backup folder or the confirmation are looked at)
    let e = s
        .write(&go("jayt-plan-nope", "FTX-1"), &mut |_| {})
        .unwrap_err();
    assert_eq!(reason(&e), "unknown_plan");
    // 2. no backup folder chosen yet
    let e = s.write(&go(&id, "FTX-1"), &mut |_| {}).unwrap_err();
    assert_eq!(reason(&e), "backup_dir_missing");
    // a folder that is not one, a folder that is gone
    let dir = scratch("order");
    let file = dir.join("a-file");
    std::fs::write(&file, b"x").unwrap();
    let e = s.set_backup_dir(&file).unwrap_err();
    assert_eq!(reason(&e), "backup_dir_unusable");
    assert!(s.backup_dir().is_none());
    s.set_backup_dir(&dir).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let e = s.write(&go(&id, "FTX-1"), &mut |_| {}).unwrap_err();
    assert_eq!(reason(&e), "backup_dir_unusable");
    std::fs::create_dir_all(&dir).unwrap();
    // 3. the typed confirmation: missing, wrong case, the other radio's name, with blanks around
    for (typed, why) in [
        ("", "confirmation_missing"),
        ("ftx1", "confirmation_mismatch"),
        ("FTX-1 ", "confirmation_mismatch"),
        (" FTX-1", "confirmation_mismatch"),
        ("FT-3185", "confirmation_mismatch"),
        ("yes", "confirmation_mismatch"),
    ] {
        let e = s.write(&go(&id, typed), &mut |_| {}).unwrap_err();
        assert_eq!(reason(&e), why, "{typed:?}");
        assert!(e.to_string().contains("nothing was sent"), "{e}");
    }
    // none of those used the plan up, and nothing reached the radio
    assert_eq!(s.writes.open_plans(), 1);
    assert_eq!(reached.load(Ordering::SeqCst), 0);
    assert_eq!(
        std::fs::read_dir(&dir).unwrap().count(),
        0,
        "no backup file"
    );
    // 4. the right text: the plan is used, the (scripted, silent) radio is reached and the write ends aborted
    let out = s.write(&go(&id, "FTX-1"), &mut |_| {}).unwrap();
    assert_eq!(out.status, "aborted");
    assert!(reached.load(Ordering::SeqCst) >= 1);
    assert!(out.message.as_deref().unwrap().contains("half written"));
    // 5. single use
    let e = s.write(&go(&id, "FTX-1"), &mut |_| {}).unwrap_err();
    assert_eq!(reason(&e), "unknown_plan");
}

#[test]
fn on_a_radio_without_write_support_the_right_confirmation_ends_at_the_not_enabled_refusal() {
    let dir = scratch("real");
    let s = Service::new(scripted(false));
    s.set_backup_dir(&dir).unwrap();
    let id = planned(&s).plan_id.unwrap();
    let e = s.write(&go(&id, "FTX-1"), &mut |_| {}).unwrap_err();
    assert_eq!(reason(&e), "writes_not_enabled");
    assert!(
        e.to_string()
            .contains("live writes are not enabled in this build"),
        "{e}"
    );
    assert!(e.to_string().contains("Nothing was opened or sent"));
    // the plan is gone, and no backup file or probe was left
    assert_eq!(s.writes.open_plans(), 0);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    let e = s.write(&go(&id, "FTX-1"), &mut |_| {}).unwrap_err();
    assert_eq!(reason(&e), "unknown_plan");
}

#[test]
fn the_serial_radio_cannot_write_and_its_write_entry_refuses_before_a_port_is_opened() {
    // the serial radio inherits the trait's defaults: no write, and the entry of jayt-serial that refuses
    assert!(!SerialRadios.writes_enabled());
    let s = Service::new(scripted(false));
    let id = planned(&s).plan_id;
    assert!(id.is_some());
    // the refusal of jayt-serial, on a name that cannot be a port: an attempt to open it would be a different error
    let request = Request::Write(WriteRequest {
        radio: Radio::Ftx1,
        target: ftx1_image(),
        live: true,
        backup_dir: BackupDir::Given,
        all_blocks: false,
        opt_ins: BTreeSet::new(),
        ex_target: BTreeMap::new(),
        cat_target: vec![],
        backup: None,
        keys: KeyPlan::Seeded(1),
        backup_ve0: None,
        restart_limit: None,
    });
    let mut stored = false;
    let e = SerialRadios
        .run_write(
            &request,
            "/dev/definitely-not-a-port",
            &mut |_| {
                stored = true;
                Ok(())
            },
            &mut |_| {},
        )
        .unwrap_err();
    assert!(matches!(e, LiveError::WritesNotEnabled), "{e}");
    assert!(!stored);
    // the same through the trait's default on a radio that lists ports (the `NoWrites` of this file)
    let e = NoWrites(ScriptedRadios::new(vec![], |_| None))
        .run_write(&request, PORT, &mut |_| Ok(()), &mut |_| {})
        .unwrap_err();
    assert!(matches!(e, LiveError::WritesNotEnabled), "{e}");
}

#[test]
fn a_plan_expires_and_is_then_void() {
    let dir = scratch("expiry");
    let s = Service::with_plan_lifetime(scripted(true), Duration::ZERO);
    s.set_backup_dir(&dir).unwrap();
    let id = planned(&s).plan_id.unwrap();
    let e = s.write(&go(&id, "FTX-1"), &mut |_| {}).unwrap_err();
    assert_eq!(reason(&e), "plan_expired");
    assert_eq!(s.writes.open_plans(), 0, "an expired plan is dropped");
    let e = s.write(&go(&id, "FTX-1"), &mut |_| {}).unwrap_err();
    assert_eq!(reason(&e), "unknown_plan");
    // the lifetime is the one a plan reports
    assert_eq!(planned(&s).valid_seconds, 0);
    assert_eq!(PLAN_LIFETIME.as_secs(), 600);
}

#[test]
fn a_plan_is_bound_to_its_image_port_and_radio() {
    let dir = scratch("bound");
    let s = Service::new(scripted(true));
    s.set_backup_dir(&dir).unwrap();
    let id = planned(&s).plan_id.unwrap();
    {
        let plans = s.writes.plans();
        let p = &plans[&id];
        assert_eq!(p.port, PORT);
        assert_eq!(p.radio, Radio::Ftx1);
        assert_eq!(p.request.target, ftx1_image());
        assert_eq!(p.sha256, jayt_serial::capture::sha256_hex(&ftx1_image()));
    }
    // a plan whose bytes no longer hash to the planned digest is refused
    s.writes.plans().get_mut(&id).unwrap().request.target[0] ^= 0xff;
    let e = s.write(&go(&id, "FTX-1"), &mut |_| {}).unwrap_err();
    assert_eq!(reason(&e), "plan_changed");
    // the ids of two plans differ, and the table is bounded
    let (a, b) = (planned(&s).plan_id.unwrap(), planned(&s).plan_id.unwrap());
    assert_ne!(a, b);
    for _ in 0..MAX_OPEN_PLANS {
        if s.write_plan(&args(), "t.bin", ftx1_image()).is_err() {
            break;
        }
    }
    let e = s.write_plan(&args(), "t.bin", ftx1_image()).unwrap_err();
    assert_eq!(reason(&e), "too_many_plans");
    assert_eq!(s.writes.open_plans(), MAX_OPEN_PLANS);
}

#[test]
fn a_plan_for_a_port_that_is_no_longer_offered_is_refused_and_not_used() {
    use std::sync::Mutex;
    // a radio list that can be emptied between plan and write
    struct Shifting(Mutex<bool>, ScriptedRadios);
    impl Radios for Shifting {
        fn ports(&self) -> Result<Vec<ClassifiedPort>, String> {
            if *self.0.lock().unwrap() {
                Ok(vec![])
            } else {
                self.1.ports()
            }
        }
        fn run(
            &self,
            r: &Request,
            p: &str,
            f: &mut dyn FnMut(&jayt_core::protocol::session::Progress),
        ) -> Result<jayt_serial::live::Run, LiveError> {
            self.1.run(r, p, f)
        }
    }
    let gone = Arc::new(Shifting(
        Mutex::new(false),
        ScriptedRadios::new(vec![port_of(Radio::Ftx1)], |_| None),
    ));
    struct Handle(Arc<Shifting>);
    impl Radios for Handle {
        fn ports(&self) -> Result<Vec<ClassifiedPort>, String> {
            self.0.ports()
        }
        fn run(
            &self,
            r: &Request,
            p: &str,
            f: &mut dyn FnMut(&jayt_core::protocol::session::Progress),
        ) -> Result<jayt_serial::live::Run, LiveError> {
            self.0.run(r, p, f)
        }
    }
    let s = Service::new(Box::new(Handle(gone.clone())));
    s.set_backup_dir(&scratch("shift")).unwrap();
    let id = planned(&s).plan_id.unwrap();
    *gone.0.lock().unwrap() = true;
    let e = s.write(&go(&id, "FTX-1"), &mut |_| {}).unwrap_err();
    assert!(matches!(e, CommandError::PortNotOffered(_)), "{e}");
    assert_eq!(s.writes.open_plans(), 1);
}

#[test]
fn one_radio_operation_at_a_time_and_a_busy_write_keeps_its_plan() {
    let dir = scratch("busy");
    let s = Service::new(scripted(true));
    s.set_backup_dir(&dir).unwrap();
    let id = planned(&s).plan_id.unwrap();
    let first = s.begin().unwrap();
    let e = s.write(&go(&id, "FTX-1"), &mut |_| {}).unwrap_err();
    assert!(matches!(e, CommandError::Busy), "{e}");
    assert_eq!(s.writes.open_plans(), 1);
    // and a read or an identify cannot start while a write runs
    drop(first);
    assert!(s.begin().is_ok());
}

#[test]
fn the_ft3185_flow_reads_the_radio_first_and_a_failed_backup_read_writes_nothing() {
    let dir = scratch("ft3185");
    let reached = Arc::new(AtomicUsize::new(0));
    let s = Service::new(Box::new(Counting {
        inner: ScriptedRadios::new(vec![port_of(Radio::Ft3185)], |_| {
            Some(ScriptedTransport::new(vec![]))
        }),
        reached: reached.clone(),
    }));
    s.set_backup_dir(&dir).unwrap();
    let plan = s.write_plan(&args(), "ft.bin", ft3185_image()).unwrap();
    assert_eq!(plan.model, "FT-3185");
    let out = s
        .write(&go(&plan.plan_id.unwrap(), "FT-3185"), &mut |_| {})
        .unwrap();
    // the silent radio never sends its image: the backup read ends aborted, nothing was written, no backup file exists
    assert_eq!(out.status, "aborted");
    assert!(out
        .message
        .as_deref()
        .unwrap()
        .contains("nothing was written"));
    assert_eq!(reached.load(Ordering::SeqCst), 1, "only the backup read");
    assert!(out.backup_path.is_none());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
}

#[test]
fn the_arguments_come_from_the_json_of_the_invoke_call() {
    let a: WritePlanArgs = serde_json::from_value(serde_json::json!({"port": "p"})).unwrap();
    assert!(!a.all_blocks && a.opt_ins.is_empty() && a.ex.is_empty() && a.cat.is_empty());
    assert!(serde_json::from_value::<WritePlanArgs>(serde_json::json!({})).is_err());
    assert!(serde_json::from_value::<WritePlanArgs>(
        serde_json::json!({"port": "p", "opt_ins": "x"})
    )
    .is_err());
    let w: WriteArgs =
        serde_json::from_value(serde_json::json!({"plan_id": "i", "confirmation": "FTX-1"}))
            .unwrap();
    assert_eq!(
        (w.plan_id.as_str(), w.confirmation.as_str()),
        ("i", "FTX-1")
    );
    // no path, no port and no bytes can be said in a write: unknown keys are ignored, and are not read
    assert!(serde_json::from_value::<WriteArgs>(serde_json::json!({"plan_id": "i"})).is_err());
}
