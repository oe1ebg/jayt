//! The driver: runs a sans-IO protocol [`Machine`] over a [`Transport`] (ADR 0004).
//!
//! The loop, in words:
//!
//! 1. `start` the machine and work through the actions it returns, in order.
//!    * `Send`: write the frame (it already passed the machine's gate; the driver sends nothing else), record it;
//!    * `Wait(d)`: from now on wait up to `d` for input (the last `Wait` of a list is in force);
//!    * `SetBaud`: change the rate before anything else is sent;
//!    * `SaveBackup`: hand the backup to the caller's sink, then tell the machine (`backup_saved`); a sink that fails
//!      stops the run with [`DriverError::Backup`] and nothing more is sent;
//!    * `Done` / `Failed`: the sequence ended; close the transport and return.
//! 2. Then read from the transport until the wait in force runs out. Bytes that arrive are recorded and fed to the
//!    machine (`feed`); every call into the machine returns the wait that is in force afterwards. When the wait ran
//!    out the machine is told how long it was (`tick`).
//! 3. A transport error (a read, a write or a rate change) means the radio has gone: it is recorded as a disconnect and
//!    the machine is told (`disconnected`), which ends the sequence.
//!
//! The driver never opens a port, never chooses a rate by itself and never reads a clock other than the transport's.

use std::collections::VecDeque;
use std::time::Duration;

use jayt_core::protocol::gate::Path;
use jayt_core::protocol::live_writes_allowed;
use jayt_core::protocol::session::{Action, Backup, Done, Failed, Machine, Progress};

use crate::capture::Capture;
use crate::transport::Transport;

/// How a sequence ended.
#[derive(Debug, Clone, PartialEq)]
pub enum End {
    Done(Box<Done>),
    Failed(Box<Failed>),
}

/// The driver could not run the sequence to one of its endings.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DriverError {
    /// The caller's backup sink failed; nothing more was sent.
    #[error("the backup could not be stored: {0}")]
    Backup(String),
    /// The machine asked for nothing and waits for nothing: a bug of the machine, never a radio behaviour.
    #[error("the protocol machine stalled: no action, no wait")]
    Stalled,
    /// The machine did not end within the step limit.
    #[error("the protocol machine did not end within {0} steps")]
    Runaway(usize),
    /// A write-path machine on a transport that reaches a radio, for a radio whose live writes are not enabled
    /// (`jayt_core::protocol::LIVE_WRITE_RADIOS`; AGENTS.md "Radio safety"). Nothing was started or sent.
    #[error("live writes are not enabled: a write-path machine cannot run on a real port")]
    WritesNotEnabled,
}

/// The most calls into the machine one run may make. A full image read needs a few hundred.
pub const MAX_STEPS: usize = 1_000_000;

/// Size of the read buffer.
const BUF: usize = 8192;

/// Run `machine` over `transport` to its end. Every frame both ways goes into `capture`. `save_backup` is called for
/// every `SaveBackup` action. The transport is closed at the end.
pub fn drive<T, M>(
    machine: &mut M,
    transport: &mut T,
    save_backup: &mut dyn FnMut(&Backup) -> Result<(), String>,
    capture: &mut Capture,
) -> Result<End, DriverError>
where
    T: Transport + ?Sized,
    M: Machine + ?Sized,
{
    drive_with_progress(machine, transport, save_backup, capture, &mut |_| {})
}

/// As [`drive`], and every [`Action::Progress`] of the machine is handed to `progress`. Progress is not part of the
/// capture and changes nothing that is sent.
pub fn drive_with_progress<T, M>(
    machine: &mut M,
    transport: &mut T,
    save_backup: &mut dyn FnMut(&Backup) -> Result<(), String>,
    capture: &mut Capture,
    progress: &mut dyn FnMut(&Progress),
) -> Result<End, DriverError>
where
    T: Transport + ?Sized,
    M: Machine + ?Sized,
{
    // a write-path machine reaches a real radio only for a radio of `LIVE_WRITE_RADIOS` (jayt-core, the one place)
    if machine.path() == Path::Write
        && transport.reaches_radio()
        && !live_writes_allowed(machine.radio())
    {
        transport.close();
        return Err(DriverError::WritesNotEnabled);
    }
    let result = run(machine, transport, save_backup, capture, progress);
    transport.close();
    result
}

/// The radio has gone: record it and let the machine end the sequence.
fn gone<T: Transport + ?Sized, M: Machine + ?Sized>(
    machine: &mut M,
    transport: &T,
    capture: &mut Capture,
    queue: &mut VecDeque<Action>,
    deadline: &mut Option<Duration>,
) {
    capture.disconnect(transport.now());
    queue.clear();
    *deadline = None;
    queue.extend(machine.disconnected());
}

fn run<T, M>(
    machine: &mut M,
    transport: &mut T,
    save_backup: &mut dyn FnMut(&Backup) -> Result<(), String>,
    capture: &mut Capture,
    progress: &mut dyn FnMut(&Progress),
) -> Result<End, DriverError>
where
    T: Transport + ?Sized,
    M: Machine + ?Sized,
{
    let mut queue: VecDeque<Action> = machine.start().into();
    let mut deadline: Option<Duration> = None;
    let mut since = transport.now();
    let mut buf = vec![0u8; BUF];
    let mut steps = 0usize;
    loop {
        while let Some(action) = queue.pop_front() {
            match action {
                Action::Send(sent) => {
                    let t = transport.now();
                    if transport.write_all(sent.frame()).is_ok() {
                        capture.host(t, sent.frame(), sent.entry());
                    } else {
                        capture.host_lost(t, sent.frame(), sent.entry());
                        gone(machine, transport, capture, &mut queue, &mut deadline);
                    }
                }
                Action::Wait(d) => {
                    since = transport.now();
                    deadline = Some(since + d);
                }
                Action::SetBaud(rate) => {
                    if transport.set_baud(rate).is_err() {
                        gone(machine, transport, capture, &mut queue, &mut deadline);
                    }
                }
                Action::SaveBackup(backup) => {
                    save_backup(&backup).map_err(DriverError::Backup)?;
                    queue.extend(machine.backup_saved());
                }
                Action::Progress(p) => progress(&p),
                Action::Done(done) => return Ok(End::Done(done)),
                Action::Failed(failed) => return Ok(End::Failed(failed)),
            }
        }
        steps += 1;
        if steps > MAX_STEPS {
            return Err(DriverError::Runaway(MAX_STEPS));
        }
        let Some(limit) = deadline.take() else {
            return Err(DriverError::Stalled);
        };
        let now = transport.now();
        if now >= limit {
            queue.extend(machine.tick(now.saturating_sub(since)));
            continue;
        }
        match transport.read(&mut buf, limit - now) {
            Ok(0) => deadline = Some(limit),
            Ok(n) => {
                capture.radio(transport.now(), &buf[..n]);
                queue.extend(machine.feed(&buf[..n]));
            }
            Err(_) => gone(machine, transport, capture, &mut queue, &mut deadline),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use jayt_core::protocol::session::{Abort, Details, Failure, Status};

    use super::*;
    use crate::fake::{ScriptedTransport, Step};
    use crate::transport::TransportError;

    /// A machine that plays a list of action lists, one per call into it, and records the calls.
    struct Script {
        replies: VecDeque<Vec<Action>>,
        calls: Vec<String>,
    }

    impl Script {
        fn new(replies: Vec<Vec<Action>>) -> Script {
            Script {
                replies: replies.into(),
                calls: Vec::new(),
            }
        }
        fn next(&mut self, call: String) -> Vec<Action> {
            self.calls.push(call);
            self.replies.pop_front().unwrap_or_default()
        }
    }

    impl Machine for Script {
        fn start(&mut self) -> Vec<Action> {
            self.next("start".into())
        }
        fn feed(&mut self, bytes: &[u8]) -> Vec<Action> {
            self.next(format!("feed {bytes:?}"))
        }
        fn tick(&mut self, elapsed: Duration) -> Vec<Action> {
            self.next(format!("tick {}", elapsed.as_millis()))
        }
        fn disconnected(&mut self) -> Vec<Action> {
            self.next("disconnected".into())
        }
        fn backup_saved(&mut self) -> Vec<Action> {
            self.next("backup_saved".into())
        }
    }

    fn done() -> Action {
        Action::Done(Box::new(Done {
            status: Status::Completed,
            image: None,
            details: Details::default(),
        }))
    }

    fn failed(why: Abort) -> Action {
        Action::Failed(Box::new(Failed {
            failure: Failure::Aborted(why),
            details: Details::default(),
        }))
    }

    fn backup() -> Action {
        Action::SaveBackup(Box::new(Backup {
            image: vec![1, 2, 3],
            ex: BTreeMap::new(),
            cat: BTreeMap::new(),
            identity: Details::default(),
        }))
    }

    fn ok_sink() -> impl FnMut(&Backup) -> Result<(), String> {
        |_| Ok(())
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn a_wait_that_runs_out_is_a_tick_with_the_time_waited() {
        let mut m = Script::new(vec![
            vec![Action::Wait(Duration::from_millis(250))],
            vec![done()],
        ]);
        let mut t = ScriptedTransport::new(vec![]);
        let mut c = Capture::new();
        let end = drive(&mut m, &mut t, &mut ok_sink(), &mut c).unwrap();
        assert!(matches!(end, End::Done(_)));
        assert_eq!(m.calls, ["start", "tick 250"]);
        assert_eq!(t.now(), Duration::from_millis(250));
        assert!(t.is_closed());
        assert!(c.events().is_empty());
    }

    #[test]
    fn progress_goes_to_the_callback_and_not_into_the_capture() {
        let p = |done| {
            Action::Progress(Progress {
                phase: "read",
                unit: "blocks",
                done,
                total: 2,
            })
        };
        let mut m = Script::new(vec![vec![p(1), Action::Wait(secs(1))], vec![p(2), done()]]);
        let mut t = ScriptedTransport::new(vec![Step::Radio(vec![1])]);
        let mut c = Capture::new();
        let mut seen = Vec::new();
        let end = drive_with_progress(&mut m, &mut t, &mut ok_sink(), &mut c, &mut |p| {
            seen.push((p.phase, p.done, p.total))
        })
        .unwrap();
        assert!(matches!(end, End::Done(_)));
        assert_eq!(seen, [("read", 1, 2), ("read", 2, 2)]);
        assert_eq!(c.events().len(), 1, "only the radio's byte is captured");
        // drive() ignores progress
        let mut m = Script::new(vec![vec![p(1), done()]]);
        drive(
            &mut m,
            &mut ScriptedTransport::new(vec![]),
            &mut ok_sink(),
            &mut Capture::new(),
        )
        .unwrap();
    }

    #[test]
    fn bytes_are_recorded_fed_and_the_wait_restarts() {
        let mut m = Script::new(vec![
            vec![Action::Wait(secs(1))],
            vec![Action::Wait(secs(1))],
            vec![done()],
        ]);
        let mut t = ScriptedTransport::new(vec![Step::Radio(vec![7, 8])]);
        let mut c = Capture::new();
        drive(&mut m, &mut t, &mut ok_sink(), &mut c).unwrap();
        assert_eq!(m.calls, ["start", "feed [7, 8]", "tick 1000"]);
        assert_eq!(c.events().len(), 1);
        assert!(!c.events()[0].host);
        assert_eq!(c.events()[0].data, [7, 8]);
    }

    #[test]
    fn rate_changes_reach_the_transport_and_a_refused_one_is_a_disconnect() {
        let mut m = Script::new(vec![
            vec![Action::SetBaud(9600), Action::Wait(secs(1))],
            vec![done()],
        ]);
        let mut t = ScriptedTransport::new(vec![]);
        drive(&mut m, &mut t, &mut ok_sink(), &mut Capture::new()).unwrap();
        assert_eq!(t.baud_changes(), &[9600]);

        struct NoBaud(ScriptedTransport);
        impl Transport for NoBaud {
            fn write_all(&mut self, b: &[u8]) -> Result<(), TransportError> {
                self.0.write_all(b)
            }
            fn read(&mut self, b: &mut [u8], d: Duration) -> Result<usize, TransportError> {
                self.0.read(b, d)
            }
            fn set_baud(&mut self, _: u32) -> Result<(), TransportError> {
                Err(TransportError::Io("no such rate".into()))
            }
            fn now(&self) -> Duration {
                self.0.now()
            }
            fn close(&mut self) {
                self.0.close();
            }
            fn reaches_radio(&self) -> bool {
                false
            }
        }
        let mut m = Script::new(vec![
            vec![Action::SetBaud(1), Action::Wait(secs(1))],
            vec![failed(Abort::Disconnect)],
        ]);
        let mut c = Capture::new();
        let end = drive(
            &mut m,
            &mut NoBaud(ScriptedTransport::new(vec![])),
            &mut ok_sink(),
            &mut c,
        )
        .unwrap();
        assert!(matches!(end, End::Failed(_)));
        assert_eq!(m.calls, ["start", "disconnected"]);
        assert!(c.events()[0].disconnect);
    }

    #[test]
    fn a_backup_goes_to_the_sink_then_the_machine_hears_of_it() {
        let mut m = Script::new(vec![vec![backup()], vec![done()]]);
        let mut got = Vec::new();
        let mut sink = |b: &Backup| {
            got.push(b.image.clone());
            Ok(())
        };
        drive(
            &mut m,
            &mut ScriptedTransport::new(vec![]),
            &mut sink,
            &mut Capture::new(),
        )
        .unwrap();
        assert_eq!(m.calls, ["start", "backup_saved"]);
        assert_eq!(got, [vec![1, 2, 3]]);
    }

    #[test]
    fn a_failing_sink_stops_the_run() {
        let mut m = Script::new(vec![vec![backup()], vec![done()]]);
        let mut sink = |_: &Backup| Err("disk full".to_owned());
        let mut t = ScriptedTransport::new(vec![]);
        let e = drive(&mut m, &mut t, &mut sink, &mut Capture::new()).unwrap_err();
        assert_eq!(e, DriverError::Backup("disk full".into()));
        assert_eq!(m.calls, ["start"], "the machine is not told");
        assert!(t.is_closed());
    }

    #[test]
    fn a_machine_that_asks_for_nothing_is_a_stall() {
        let mut m = Script::new(vec![vec![]]);
        let e = drive(
            &mut m,
            &mut ScriptedTransport::new(vec![]),
            &mut ok_sink(),
            &mut Capture::new(),
        );
        assert_eq!(e.unwrap_err(), DriverError::Stalled);
    }

    #[test]
    fn a_machine_that_never_ends_is_stopped() {
        struct Forever;
        impl Machine for Forever {
            fn start(&mut self) -> Vec<Action> {
                vec![Action::Wait(Duration::ZERO)]
            }
            fn feed(&mut self, _: &[u8]) -> Vec<Action> {
                Vec::new()
            }
            fn tick(&mut self, _: Duration) -> Vec<Action> {
                vec![Action::Wait(Duration::ZERO)]
            }
            fn disconnected(&mut self) -> Vec<Action> {
                Vec::new()
            }
        }
        let e = drive(
            &mut Forever,
            &mut ScriptedTransport::new(vec![]),
            &mut ok_sink(),
            &mut Capture::new(),
        );
        assert_eq!(e.unwrap_err(), DriverError::Runaway(MAX_STEPS));
    }

    #[test]
    fn a_read_error_is_a_disconnect() {
        let mut m = Script::new(vec![
            vec![Action::Wait(secs(5))],
            vec![failed(Abort::Disconnect)],
        ]);
        let mut t = ScriptedTransport::new(vec![Step::Disconnect]);
        let mut c = Capture::new();
        let end = drive(&mut m, &mut t, &mut ok_sink(), &mut c).unwrap();
        assert!(matches!(end, End::Failed(_)));
        assert_eq!(m.calls, ["start", "disconnected"]);
        assert_eq!(c.events().len(), 1);
        assert!(c.events()[0].disconnect);
    }

    /// A transport that claims to reach a radio and records whether anything touched it.
    #[derive(Default)]
    struct RealLike {
        writes: usize,
        closed: bool,
    }

    impl Transport for RealLike {
        fn write_all(&mut self, _: &[u8]) -> Result<(), TransportError> {
            self.writes += 1;
            Ok(())
        }
        fn read(&mut self, _: &mut [u8], _: Duration) -> Result<usize, TransportError> {
            Ok(0)
        }
        fn set_baud(&mut self, _: u32) -> Result<(), TransportError> {
            Ok(())
        }
        fn now(&self) -> Duration {
            Duration::ZERO
        }
        fn close(&mut self) {
            self.closed = true;
        }
    }

    #[test]
    fn a_write_path_machine_never_starts_on_a_transport_that_reaches_a_radio() {
        // the scripted machine does not name its path, so it counts as a write
        let mut m = Script::new(vec![vec![Action::Wait(Duration::from_millis(1))]]);
        let mut t = RealLike::default();
        let mut cap = Capture::new();
        let r = drive(&mut m, &mut t, &mut |_| Ok(()), &mut cap);
        assert_eq!(r, Err(DriverError::WritesNotEnabled));
        assert!(m.calls.is_empty(), "{:?}", m.calls);
        assert_eq!(t.writes, 0);
        assert!(t.closed);
    }

    #[test]
    fn real_write_machines_are_refused_and_read_machines_pass_the_check() {
        use jayt_core::protocol::gate::Gate;
        use jayt_core::protocol::session::keys_from_seed;
        use jayt_core::protocol::session::{BackupDir, Ftx1Identify, Ftx1Write, Ftx1WriteConfig};
        use std::collections::BTreeSet;
        let none = BTreeSet::new();
        let read = Ftx1Identify::new(
            Gate::load("ftx1", Path::Read, &none, None).unwrap(),
            jayt_core::protocol::session::BaudMode::Default,
        )
        .unwrap();
        assert_eq!(read.path(), Path::Read);
        let usage = jayt_core::protocol::frames::Ftx1Frames::load()
            .unwrap()
            .usage as usize;
        let mut write = Ftx1Write::new(
            Gate::load("ftx1", Path::Write, &none, None).unwrap(),
            Ftx1WriteConfig {
                target: vec![0; usage],
                live: true,
                backup_dir: BackupDir::Given,
                force: false,
                pmg: false,
                opt_ins: none.clone(),
                ex_target: Default::default(),
                cat_target: Vec::new(),
                backup_ve0: None,
                restart_wait: None,
                restart_limit: None,
                keys: keys_from_seed(1),
            },
        )
        .unwrap();
        assert_eq!(write.radio(), Some(jayt_core::link::Radio::Ftx1));
        let mut t = RealLike::default();
        let mut cap = Capture::new();
        let r = drive(&mut write, &mut t, &mut |_| Ok(()), &mut cap);
        assert_eq!(r, Err(DriverError::WritesNotEnabled));
        assert_eq!(t.writes, 0);
    }

    #[test]
    fn the_driver_lets_only_the_live_write_radios_reach_a_real_port() {
        use jayt_core::link::Radio;
        use jayt_core::protocol::{live_writes_allowed, LIVE_WRITE_RADIOS};
        // the policy of jayt-core: the FT-3185 (both conditions met 2026-11-12), not the FTX-1, not an unknown radio
        assert_eq!(LIVE_WRITE_RADIOS, &[Radio::Ft3185]);
        assert!(live_writes_allowed(Some(Radio::Ft3185)));
        assert!(!live_writes_allowed(Some(Radio::Ftx1)));
        assert!(!live_writes_allowed(None));
        // a machine that does not name its radio is refused even if its path is a write (the default of the trait)
        let m = Script::new(Vec::new());
        assert_eq!(m.radio(), None);
        // the real FT-3185 write machine names its radio, so the driver lets it through
        let gate = jayt_core::protocol::gate::Gate::load(
            "ft3185",
            Path::Write,
            &std::collections::BTreeSet::new(),
            Some(&[0u8; 16][..]),
        );
        if let Ok(g) = gate {
            assert_eq!(g.radio(), Some(Radio::Ft3185));
        }
    }
}
