//! The protocol state machines (ADR 0004, R5, R9, R12): sans-IO sequences of the radio protocols.
//!
//! A machine is driven by events in and answers with actions out. Nothing in it opens a port, sleeps or reads a clock:
//! the caller owns the transport and the timers.
//!
//! Events (the [`Machine`] trait):
//!
//! * [`Machine::start`] begins the sequence;
//! * [`Machine::feed`] hands over bytes that arrived;
//! * [`Machine::tick`] says that time has passed (`elapsed` since the previous call into the machine, `feed` included):
//!   the machine counts its waits down with it and treats a wait that ran out as a timeout, an answer that did not come
//!   or a pause that ended;
//! * [`Machine::disconnected`] says the radio has gone;
//! * [`Machine::backup_saved`] (the FTX-1 write only) says the caller has stored the [`Backup`] it was handed.
//!
//! Every call returns the actions that follow, in order:
//!
//! * [`Action::Send`]: write these bytes to the transport. A [`Sent`] can only be made by a machine, from a frame that
//!   passed [`Gate::check`] of the gate the machine was built with: a refused frame ends the sequence with
//!   [`Failure::Refused`] and is never emitted. The admitting entry id travels with the frame.
//! * [`Action::Wait`]: from now on the machine waits for input; if nothing completes the wait within this long, call
//!   `tick` with that time. Only the last `Wait` of a list is in force. The machine itself knows whether the wait is
//!   for an answer, a pause or a drain; a caller treats them alike.
//! * [`Action::SetBaud`]: change the serial rate before anything else is sent.
//! * [`Action::SaveBackup`]: the FTX-1 write holds the backup it read; store it in the directory the caller named and call
//!   `backup_saved`. No write frame is emitted before that.
//! * [`Action::Progress`]: how far the sequence is (a phase, a unit, done of total); it changes nothing that is sent
//!   and a caller may ignore it;
//! * [`Action::Done`] / [`Action::Failed`]: the sequence ended; further calls return nothing.
//!
//! Timing, retries and plans come from the `sequences` of `spec/dictionary/protocol_<radio>.json`
//! ([`params`]); keys of block frames come from the caller ([`KeySource`]).

/// `impl Machine` for a type that holds its [`io::Core`] in `c` and implements [`io::Flow`]; extra items go into the impl.
macro_rules! machine {
    ($t:ty $(, $extra:item)*) => {
        impl Machine for $t {
            fn start(&mut self) -> Vec<Action> {
                if std::mem::replace(&mut self.c.started, true) {
                    return Vec::new();
                }
                $crate::protocol::session::io::run(self, Some($crate::protocol::session::io::Resp::Start))
            }
            fn feed(&mut self, bytes: &[u8]) -> Vec<Action> {
                self.c.accept(bytes);
                let first = self.c.poll();
                $crate::protocol::session::io::run(self, first)
            }
            fn tick(&mut self, elapsed: Duration) -> Vec<Action> {
                let first = self.c.expire(elapsed);
                $crate::protocol::session::io::run(self, first)
            }
            fn path(&self) -> $crate::protocol::gate::Path {
                self.c.path()
            }
            fn radio(&self) -> Option<$crate::link::Radio> {
                self.c.radio()
            }
            fn disconnected(&mut self) -> Vec<Action> {
                if !self.c.done {
                    self.c.abort(Abort::Disconnect);
                }
                self.c.take_actions()
            }
            $($extra)*
        }
    };
}

pub mod ft3185;
pub mod ftx1;
mod io;
pub mod params;

#[cfg(test)]
mod tests;

use std::fmt;
use std::time::Duration;

use serde_json::{Map, Value};

use super::gate::{EntryId, Path, Refused};

pub use ft3185::{Ft3185Read, Ft3185Write, Ft3185WriteConfig};
pub use ftx1::{
    BackupDir, BaudMode, Ftx1Identify, Ftx1Read, Ftx1ReadConfig, Ftx1Write, Ftx1WriteConfig,
    ReadPlan,
};

/// A frame the machine wants written, with the id of the gate entry that admitted it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    frame: Vec<u8>,
    entry: EntryId,
}

impl Sent {
    /// Only the machines make one, after `Gate::check`.
    fn admitted(frame: Vec<u8>, entry: EntryId) -> Sent {
        Sent { frame, entry }
    }

    pub fn frame(&self) -> &[u8] {
        &self.frame
    }

    /// The dictionary entry (`R4`, `W1`, ...) that admitted the frame.
    pub fn entry(&self) -> &str {
        &self.entry
    }

    pub fn into_frame(self) -> Vec<u8> {
        self.frame
    }
}

/// How far a sequence is. Emitted at each step that advances; `done` never decreases within a phase and reaches
/// `total` when the phase is complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// `identify`, `read`, `settings`, `backup`, `backup_settings`, `write`, `readback`, `write_settings`, `clone`.
    pub phase: &'static str,
    /// What `done` and `total` count: `steps`, `blocks`, `reads`, `items` or `bytes`.
    pub unit: &'static str,
    pub done: usize,
    pub total: usize,
}

/// What a machine asks its caller to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Send(Sent),
    Wait(Duration),
    SetBaud(u32),
    SaveBackup(Box<Backup>),
    Progress(Progress),
    Done(Box<Done>),
    Failed(Box<Failed>),
}

/// The events a caller drives a machine with. See the module documentation.
pub trait Machine {
    fn start(&mut self) -> Vec<Action>;
    fn feed(&mut self, bytes: &[u8]) -> Vec<Action>;
    fn tick(&mut self, elapsed: Duration) -> Vec<Action>;
    fn disconnected(&mut self) -> Vec<Action>;
    /// The caller stored the backup of an [`Action::SaveBackup`]. Machines that never ask for one ignore it.
    fn backup_saved(&mut self) -> Vec<Action> {
        Vec::new()
    }
    /// The path of the gate the machine sends through. A machine that does not say is treated as a write.
    fn path(&self) -> Path {
        Path::Write
    }
    /// The radio the machine talks to. A machine that does not say is treated as one whose writes may not reach a
    /// real port ([`crate::protocol::live_writes_allowed`]).
    fn radio(&self) -> Option<crate::link::Radio> {
        None
    }
}

/// The provider of the one-byte keys of block frames (1..=255; the key obscures the payload, it is no secret).
pub type KeySource = Box<dyn FnMut() -> u8 + Send>;

/// A small deterministic key generator for callers that have no better source (xorshift; never 0).
pub fn keys_from_seed(seed: u64) -> KeySource {
    let mut x = seed | 1;
    Box::new(move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        u8::try_from(x % 255).unwrap_or(0) + 1
    })
}

/// How a sequence that ran to its end finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Ran to its end (a write: written and verified).
    Completed,
    /// Planned and gated, nothing sent.
    DryRun,
    /// A write that finished but whose read-back differs outside the ignored ranges.
    WrittenDifferent,
}

impl Status {
    /// The `status` of a transcript outcome.
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Completed => "completed",
            Status::DryRun => "dry_run",
            Status::WrittenDifferent => "written_different",
        }
    }
}

/// The outcome details (`outcome.details` of `spec/schema/protocol_transcript.schema.json`): what the sequence learnt
/// or did, as far as it got.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Details(pub Map<String, Value>);

impl Details {
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }

    pub(crate) fn set(&mut self, key: &str, value: impl Into<Value>) {
        self.0.insert(key.to_owned(), value.into());
    }

    pub fn to_value(&self) -> Value {
        Value::Object(self.0.clone())
    }
}

/// A sequence ran to its end.
#[derive(Debug, Clone, PartialEq)]
pub struct Done {
    pub status: Status,
    /// The image a read assembled (FTX-1 read with a plan, FT-3185 read).
    pub image: Option<Vec<u8>>,
    pub details: Details,
}

/// Why a sequence stopped on a failure of the radio or the link.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Abort {
    WrongRadio,
    NoAnswer,
    ModelMismatch,
    UsageMismatch,
    BadFrame,
    BlockTimeout,
    BlockShort,
    BlockBcc,
    BlockEcho,
    NoAck,
    RestartTimeout,
    ReadbackFailed,
    Disconnect,
    Timeout,
    Truncated,
    BadChecksum,
    BadAddress,
    UnexpectedFrame,
    RequestInGap,
    BadRequest,
    RadioInTransmitMode,
    Incomplete,
}

impl Abort {
    /// The `reason` of a transcript outcome.
    pub fn as_str(self) -> &'static str {
        match self {
            Abort::WrongRadio => "wrong_radio",
            Abort::NoAnswer => "no_answer",
            Abort::ModelMismatch => "model_mismatch",
            Abort::UsageMismatch => "usage_mismatch",
            Abort::BadFrame => "bad_frame",
            Abort::BlockTimeout => "block_timeout",
            Abort::BlockShort => "block_short",
            Abort::BlockBcc => "block_bcc",
            Abort::BlockEcho => "block_echo",
            Abort::NoAck => "no_ack",
            Abort::RestartTimeout => "restart_timeout",
            Abort::ReadbackFailed => "readback_failed",
            Abort::Disconnect => "disconnect",
            Abort::Timeout => "timeout",
            Abort::Truncated => "truncated",
            Abort::BadChecksum => "bad_checksum",
            Abort::BadAddress => "bad_address",
            Abort::UnexpectedFrame => "unexpected_frame",
            Abort::RequestInGap => "request_in_gap",
            Abort::BadRequest => "bad_request",
            Abort::RadioInTransmitMode => "radio_in_transmit_mode",
            Abort::Incomplete => "incomplete",
        }
    }
}

/// Why a sequence would not start or continue (before any write frame, for a write).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refuse {
    BackupDirMissing,
    NoVe0,
    ModelMismatch,
    UsageMismatch,
    FirmwareTooOld,
    WrongRadio,
    NoAnswer,
    TargetSize,
    LinkChange,
    FirmwareMismatch,
    /// The gate refused a frame ([`Failure::Refused`] carries the gate's reason).
    NotAdmitted,
    WrongModel,
    NoBackup,
    BackupModel,
}

impl Refuse {
    /// The `reason` of a transcript outcome.
    pub fn as_str(self) -> &'static str {
        match self {
            Refuse::BackupDirMissing => "backup_dir_missing",
            Refuse::NoVe0 => "no_ve0",
            Refuse::ModelMismatch => "model_mismatch",
            Refuse::UsageMismatch => "usage_mismatch",
            Refuse::FirmwareTooOld => "firmware_too_old",
            Refuse::WrongRadio => "wrong_radio",
            Refuse::NoAnswer => "no_answer",
            Refuse::TargetSize => "target_size",
            Refuse::LinkChange => "link_change",
            Refuse::FirmwareMismatch => "firmware_mismatch",
            Refuse::NotAdmitted => "not_admitted",
            Refuse::WrongModel => "wrong_model",
            Refuse::NoBackup => "no_backup",
            Refuse::BackupModel => "backup_model",
        }
    }
}

/// A sequence that ended without reaching its end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// Stopped by the radio or the link (status `aborted`).
    Aborted(Abort),
    /// Would not start or continue (status `refused`). `gate` is set when the gate refused a frame.
    Refused {
        reason: Refuse,
        gate: Option<Refused>,
    },
}

impl Failure {
    /// The `status` of a transcript outcome.
    pub fn status(&self) -> &'static str {
        match self {
            Failure::Aborted(_) => "aborted",
            Failure::Refused { .. } => "refused",
        }
    }

    /// The `reason` of a transcript outcome.
    pub fn reason(&self) -> &'static str {
        match self {
            Failure::Aborted(a) => a.as_str(),
            Failure::Refused { reason, .. } => reason.as_str(),
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Failure::Aborted(a) => write!(f, "aborted: {}", a.as_str()),
            Failure::Refused {
                reason,
                gate: Some(g),
            } => write!(f, "refused: {} ({g})", reason.as_str()),
            Failure::Refused { reason, gate: None } => write!(f, "refused: {}", reason.as_str()),
        }
    }
}

/// A sequence that ended on a failure, with what it had learnt or done until then.
#[derive(Debug, Clone, PartialEq)]
pub struct Failed {
    pub failure: Failure,
    pub details: Details,
}

/// The full backup an FTX-1 write reads before its first write frame. The caller stores it (image, the settings, the
/// identity) in the directory the caller named.
#[derive(Debug, Clone, PartialEq)]
pub struct Backup {
    /// The image as the radio holds it, `memory_usage` bytes.
    pub image: Vec<u8>,
    /// The EX values read (`None`: the radio did not answer the key).
    pub ex: std::collections::BTreeMap<String, Option<String>>,
    /// The CAT settings read (key: the read frame, `KS;`), with the `cat_settings` opt-in.
    pub cat: std::collections::BTreeMap<String, Option<String>>,
    /// The identity the radio gave (`id`, `ve`, `variant`, `model`, `usage`).
    pub identity: Details,
}
