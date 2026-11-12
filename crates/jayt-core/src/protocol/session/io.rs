//! What every machine shares: the receive buffer, the one wait in force, the gate in front of every frame, and the
//! way a sequence ends. A machine is a state enum plus a [`Flow::on`] that turns one [`Resp`] (a finished wait) into the
//! next send and the next wait; [`run`] pumps responses until the machine has to wait for the caller.

use std::time::Duration;

use super::super::gate::{Gate, Refused};
use super::{Abort, Action, Details, Done, Failed, Failure, Progress, Refuse, Sent, Status};

/// The wait in force. Exactly one at a time.
#[derive(Debug)]
pub(super) enum Wait {
    None,
    /// A pause: input that arrives is kept for the next expectation.
    Sleep {
        left: Duration,
    },
    /// A drain: input is kept until the drain ends, then handed over and thrown away.
    Drain {
        left: Duration,
    },
    /// One `;`-terminated frame that starts with `prefix`; others are skipped (resync), `?;` ends the wait.
    Ascii {
        prefix: Vec<u8>,
        left: Duration,
    },
    /// Up to `size` bytes: the first byte within `first`, then no gap longer than `idle`.
    Upto {
        size: usize,
        idle: Duration,
        got_any: bool,
        left: Duration,
    },
    /// Exactly `need` bytes; the timer restarts with every byte that arrives.
    Exact {
        need: usize,
        timeout: Duration,
        left: Duration,
    },
}

/// The result of an ASCII expectation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Ascii {
    /// The frame with the expected prefix.
    Got(Vec<u8>),
    /// The radio answered `?;`.
    Error,
    /// Nothing usable before the time ran out.
    None,
}

/// A finished wait, or the start.
#[derive(Debug)]
pub(super) enum Resp {
    Start,
    Slept,
    Drained(Vec<u8>),
    Ascii(Ascii),
    Upto(Vec<u8>),
    Bytes(Vec<u8>),
    TimedOut,
}

pub(super) struct Core {
    gate: Gate,
    error_answer: Vec<u8>,
    pub rx: Vec<u8>,
    pub clock: Duration,
    wait: Wait,
    pub baud: u32,
    char_bits: u32,
    pub details: Details,
    out: Vec<Action>,
    pub done: bool,
    /// `start` was called.
    pub started: bool,
}

/// What a machine implements for [`run`].
pub(super) trait Flow {
    fn core(&mut self) -> &mut Core;
    /// Handle a finished wait. `None` means the sequence ended (the core holds the ending) or cannot go on.
    fn on(&mut self, resp: Resp) -> Option<()>;
}

/// Pump: handle `first`, then every wait the received bytes finish by themselves; return the actions.
pub(super) fn run<F: Flow>(flow: &mut F, first: Option<Resp>) -> Vec<Action> {
    let mut next = first;
    while let Some(resp) = next.take() {
        if flow.core().done {
            break;
        }
        let ended = flow.on(resp).is_none();
        if ended && !flow.core().done {
            // a step that gave up without saying why: stop rather than hang
            flow.core().abort(Abort::UnexpectedFrame);
        }
        if flow.core().done {
            break;
        }
        next = flow.core().poll();
    }
    flow.core().take_actions()
}

impl Core {
    pub fn new(gate: Gate, error_answer: Vec<u8>, baud: u32, char_bits: u32) -> Core {
        Core {
            gate,
            error_answer,
            rx: Vec::new(),
            clock: Duration::ZERO,
            wait: Wait::None,
            baud,
            char_bits,
            details: Details::default(),
            out: Vec::new(),
            done: false,
            started: false,
        }
    }

    /// Time `n` bytes need on the wire at the current rate.
    pub fn line_time(&self, n: usize) -> Duration {
        let bits = u64::try_from(n).unwrap_or(u64::MAX) * u64::from(self.char_bits);
        Duration::from_secs_f64(bits as f64 / f64::from(self.baud.max(1)))
    }

    // ---- sending -------------------------------------------------------------------------------------------------

    /// Run `frame` through the gate; an admitted frame becomes an [`Action::Send`], a refused one ends the sequence.
    pub fn send(&mut self, frame: Vec<u8>) -> Option<()> {
        match self.gate.check(&frame) {
            Ok(entry) => {
                self.out.push(Action::Send(Sent::admitted(frame, entry)));
                Some(())
            }
            Err(refused) => self.refuse_gate(refused),
        }
    }

    /// The gate's verdict on `frame`, without sending it (planning a write).
    pub fn path(&self) -> super::super::gate::Path {
        self.gate.path()
    }

    /// The radio of the machine's gate.
    pub fn radio(&self) -> Option<crate::link::Radio> {
        self.gate.radio()
    }

    pub fn check(&mut self, frame: &[u8]) -> Result<(), Refused> {
        self.gate.check(frame).map(|_| ())
    }

    pub fn set_baud(&mut self, baud: u32) {
        self.baud = baud;
        self.out.push(Action::SetBaud(baud));
    }

    /// Report how far the sequence is.
    pub fn progress(&mut self, phase: &'static str, unit: &'static str, done: usize, total: usize) {
        self.out.push(Action::Progress(Progress {
            phase,
            unit,
            done,
            total,
        }));
    }

    pub fn push(&mut self, action: Action) {
        self.out.push(action);
    }

    // ---- waiting -------------------------------------------------------------------------------------------------

    pub fn sleep(&mut self, d: Duration) {
        self.wait = Wait::Sleep { left: d };
    }

    pub fn drain(&mut self, d: Duration) {
        self.wait = Wait::Drain { left: d };
    }

    pub fn ascii(&mut self, prefix: &[u8], d: Duration) {
        self.wait = Wait::Ascii {
            prefix: prefix.to_vec(),
            left: d,
        };
    }

    /// Up to `size` bytes; the idle gap after the first byte is `max(floor, chars character times)`.
    pub fn upto(&mut self, size: usize, first: Duration, idle: Duration) {
        let got_any = !self.rx.is_empty();
        self.wait = Wait::Upto {
            size,
            idle,
            got_any,
            left: if got_any { idle } else { first },
        };
    }

    pub fn exact(&mut self, need: usize, timeout: Duration) {
        self.wait = Wait::Exact {
            need,
            timeout,
            left: timeout,
        };
    }

    /// Bytes that arrived.
    pub fn accept(&mut self, bytes: &[u8]) {
        if self.done {
            return;
        }
        self.rx.extend_from_slice(bytes);
        if bytes.is_empty() {
            return;
        }
        match &mut self.wait {
            Wait::Upto {
                got_any,
                left,
                idle,
                ..
            } => {
                *got_any = true;
                *left = *idle;
            }
            Wait::Exact { timeout, left, .. } => *left = *timeout,
            _ => {}
        }
    }

    /// A finished wait the buffered bytes decide by themselves, if any.
    pub fn poll(&mut self) -> Option<Resp> {
        match &mut self.wait {
            Wait::None | Wait::Sleep { .. } | Wait::Drain { .. } => None,
            Wait::Ascii { prefix, .. } => {
                while let Some(i) = self
                    .rx
                    .iter()
                    .position(|&b| b == super::super::frames::TERMINATOR)
                {
                    let frame: Vec<u8> = self.rx.drain(..=i).collect();
                    if frame.starts_with(prefix) {
                        self.wait = Wait::None;
                        return Some(Resp::Ascii(Ascii::Got(frame)));
                    }
                    if frame == self.error_answer {
                        self.wait = Wait::None;
                        return Some(Resp::Ascii(Ascii::Error));
                    }
                    // a stray or late answer: skipped (resync), the wait goes on
                }
                None
            }
            Wait::Upto { size, .. } => {
                if self.rx.len() >= *size {
                    let bytes: Vec<u8> = self.rx.drain(..*size).collect();
                    self.wait = Wait::None;
                    Some(Resp::Upto(bytes))
                } else {
                    None
                }
            }
            Wait::Exact { need, .. } => {
                if self.rx.len() >= *need {
                    let bytes: Vec<u8> = self.rx.drain(..*need).collect();
                    self.wait = Wait::None;
                    Some(Resp::Bytes(bytes))
                } else {
                    None
                }
            }
        }
    }

    /// Time passed: count the wait down; a wait that ran out finishes.
    pub fn expire(&mut self, elapsed: Duration) -> Option<Resp> {
        if self.done {
            return None;
        }
        self.clock += elapsed;
        let (left, resp): (&mut Duration, Resp) = match &mut self.wait {
            Wait::None => return None,
            Wait::Sleep { left } => (left, Resp::Slept),
            Wait::Drain { left } => (left, Resp::Drained(Vec::new())),
            Wait::Ascii { left, .. } => (left, Resp::Ascii(Ascii::None)),
            Wait::Upto { left, .. } => (left, Resp::Upto(Vec::new())),
            Wait::Exact { left, .. } => (left, Resp::TimedOut),
        };
        *left = left.saturating_sub(elapsed);
        if !left.is_zero() {
            return None;
        }
        self.wait = Wait::None;
        Some(match resp {
            // what is on the wire when the wait ends: a drain hands it over, an ASCII wait throws a partial frame away
            Resp::Drained(_) => Resp::Drained(std::mem::take(&mut self.rx)),
            Resp::Upto(_) => Resp::Upto(std::mem::take(&mut self.rx)),
            Resp::Ascii(_) => {
                self.rx.clear();
                Resp::Ascii(Ascii::None)
            }
            other => other,
        })
    }

    fn pending_wait(&self) -> Option<Duration> {
        match &self.wait {
            Wait::None => None,
            Wait::Sleep { left }
            | Wait::Drain { left }
            | Wait::Ascii { left, .. }
            | Wait::Upto { left, .. }
            | Wait::Exact { left, .. } => Some(*left),
        }
    }

    /// The actions of this call; the wait in force, if any, goes last.
    pub fn take_actions(&mut self) -> Vec<Action> {
        let mut out = std::mem::take(&mut self.out);
        if !self.done {
            if let Some(d) = self.pending_wait() {
                out.push(Action::Wait(d));
            }
        }
        out
    }

    // ---- endings -------------------------------------------------------------------------------------------------

    pub fn finish(&mut self, status: Status, image: Option<Vec<u8>>) -> Option<()> {
        self.end(Action::Done(Box::new(Done {
            status,
            image,
            details: self.details.clone(),
        })))
    }

    pub fn abort(&mut self, why: Abort) -> Option<()> {
        self.fail(Failure::Aborted(why))
    }

    pub fn refuse(&mut self, why: Refuse) -> Option<()> {
        self.fail(Failure::Refused {
            reason: why,
            gate: None,
        })
    }

    pub fn refuse_gate(&mut self, refused: Refused) -> Option<()> {
        self.fail(Failure::Refused {
            reason: Refuse::NotAdmitted,
            gate: Some(refused),
        })
    }

    fn fail(&mut self, failure: Failure) -> Option<()> {
        self.end(Action::Failed(Box::new(Failed {
            failure,
            details: self.details.clone(),
        })))
    }

    fn end(&mut self, action: Action) -> Option<()> {
        self.done = true;
        self.wait = Wait::None;
        self.out.push(action);
        None
    }
}
