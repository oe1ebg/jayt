//! The FT-3185 clone machines (`jayt_read` and `jayt_write` of `protocol_ft3185.json`). The radio drives the transfer in
//! both directions: the host waits for the start frame, acknowledges, and then either acknowledges data frames (read) or
//! answers the radio's requests with the bytes of the target image (write). The host never initiates anything else.
//!
//! The only bytes a read ever sends are the acknowledgement; a write adds host data frames that equal the target image
//! (the gate checks that against the target it was built with).

use std::time::Duration;

use super::super::frames::{checksum, Ft3185Frames};
use super::super::gate::{Gate, Path};
use super::io::{Core, Flow, Resp};
use super::params::Ft3185Params;
use super::{Abort, Action, Machine, Refuse, Status};
use crate::error::{Error, Result};

/// Bits per character of the USB serial port are irrelevant (no line time is waited for); the rate is nominal.
const NOMINAL_BAUD: u32 = 115_200;
const CHAR_BITS: u32 = 10;

fn core(gate: Gate, want: Path) -> Result<(Core, Ft3185Frames, Ft3185Params)> {
    if gate.path() != want {
        return Err(Error::Request(format!(
            "this machine needs a {want} path gate, got {}",
            gate.path()
        )));
    }
    let f = Ft3185Frames::load()?;
    let t = Ft3185Params::load()?;
    Ok((Core::new(gate, Vec::new(), NOMINAL_BAUD, CHAR_BITS), f, t))
}

fn be16(b: &[u8]) -> usize {
    usize::from(b[0]) << 8 | usize::from(b[1])
}

/// The ranges of the image the radio transfers: everything but the gap.
fn transferable(f: &Ft3185Frames) -> Vec<(usize, usize)> {
    let mut gaps = f.gap.clone();
    gaps.sort_unstable();
    let mut out = Vec::new();
    let mut cursor = 0;
    for (start, end) in gaps {
        if cursor < start {
            out.push((cursor, start));
        }
        cursor = cursor.max(end);
    }
    if cursor < f.image_size {
        out.push((cursor, f.image_size));
    }
    out
}

// ---- read ------------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum St {
    Init,
    WaitStart,
    StartRest,
    Frame,
    EndRest,
    DataLen,
    DataBody(usize),
}

/// FT-3185 clone read: wait for the start frame, acknowledge every frame, assemble the image.
pub struct Ft3185Read {
    c: Core,
    f: Ft3185Frames,
    t: Ft3185Params,
    st: St,
    discarded: usize,
    image: Vec<u8>,
    got: Vec<bool>,
    frames: usize,
    /// Start frames the radio sent again before its first data frame (each acknowledged again).
    start_repeats: usize,
    /// Bytes of the image received so far, and the bytes the transfer carries (the image without its gap).
    bytes: usize,
    total: usize,
}

impl Ft3185Read {
    /// `gate` must be a read-path gate.
    pub fn new(gate: Gate) -> Result<Ft3185Read> {
        let (c, f, t) = core(gate, Path::Read)?;
        let size = f.image_size;
        let total = transferable(&f).iter().map(|&(a, b)| b - a).sum();
        Ok(Ft3185Read {
            c,
            f,
            t,
            st: St::Init,
            discarded: 0,
            image: vec![0; size],
            got: vec![false; size],
            frames: 0,
            start_repeats: 0,
            bytes: 0,
            total,
        })
    }

    fn ack(&mut self) -> Option<()> {
        self.c.send(self.f.ack.clone())
    }

    fn next_frame(&mut self) -> Option<()> {
        // until the first data frame the radio may still repeat its start frame (protocol_ft3185.json quirk
        // `start_repeat`), so the wait is the start wait, not the frame wait
        let wait = if self.frames == 0 {
            self.t.start
        } else {
            self.t.frame
        };
        self.c.exact(1, wait);
        self.st = St::Frame;
        Some(())
    }

    fn complete(&mut self) -> Option<()> {
        let missing = transferable(&self.f)
            .iter()
            .any(|&(a, b)| self.got[a..b].iter().any(|g| !g));
        if missing {
            return self.c.abort(Abort::Incomplete);
        }
        self.c.details.set("data_frames", self.frames);
        let image = std::mem::take(&mut self.image);
        self.c.finish(Status::Completed, Some(image))
    }
}

impl Flow for Ft3185Read {
    fn core(&mut self) -> &mut Core {
        &mut self.c
    }

    fn on(&mut self, resp: Resp) -> Option<()> {
        match (self.st, resp) {
            (St::Init, _) => {
                self.c.exact(1, self.t.start);
                self.st = St::WaitStart;
                Some(())
            }
            (St::WaitStart, Resp::Bytes(b)) => {
                if b[0] == self.f.start_opcode {
                    self.c.exact(self.f.start.len() - 1, self.t.frame);
                    self.st = St::StartRest;
                } else {
                    self.discarded += 1;
                    self.c.exact(1, self.t.start);
                }
                Some(())
            }
            (St::WaitStart, _) => self.c.abort(Abort::Timeout),
            (St::StartRest, Resp::Bytes(rest)) => {
                self.c.details.set("discarded", self.discarded);
                if self.start_repeats > 0 {
                    self.c.details.set("start_repeats", self.start_repeats);
                }
                if rest != self.f.start[1..] {
                    return self.c.abort(Abort::BadFrame);
                }
                self.ack()?;
                self.next_frame()
            }
            (St::Frame, Resp::Bytes(b)) => {
                if b[0] == self.f.end_opcode {
                    self.c.exact(self.f.end.len() - 1, self.t.frame);
                    self.st = St::EndRest;
                    Some(())
                } else if b[0] == self.f.data_opcode {
                    self.c.exact(1, self.t.frame);
                    self.st = St::DataLen;
                    Some(())
                } else if b[0] == self.f.start_opcode && self.frames == 0 {
                    // the radio did not take the acknowledgement and sends its start frame again: answer it again
                    self.start_repeats += 1;
                    self.c.exact(self.f.start.len() - 1, self.t.frame);
                    self.st = St::StartRest;
                    Some(())
                } else {
                    // in particular a request (0x52): a read never answers one
                    self.c.abort(Abort::UnexpectedFrame)
                }
            }
            (St::Frame, _) => self.c.abort(Abort::Timeout),
            (St::EndRest, Resp::Bytes(rest)) => {
                if rest != self.f.end[1..] {
                    return self.c.abort(Abort::BadFrame);
                }
                self.ack()?;
                self.complete()
            }
            (St::DataLen, Resp::Bytes(b)) => {
                let length = usize::from(b[0]);
                if length < 4 {
                    return self.c.abort(Abort::BadFrame);
                }
                self.c.exact(length, self.t.frame);
                self.st = St::DataBody(length);
                Some(())
            }
            (St::DataBody(length), Resp::Bytes(body)) => {
                let mut frame = vec![self.f.data_opcode, u8::try_from(length).ok()?];
                frame.extend(body);
                let (last, head) = frame.split_last()?;
                if *last != checksum(head) {
                    return self.c.abort(Abort::BadChecksum);
                }
                let addr = be16(&frame[2..4]);
                let data = &frame[4..frame.len() - 1];
                if addr + data.len() > self.f.image_size {
                    return self.c.abort(Abort::BadAddress);
                }
                self.image[addr..addr + data.len()].copy_from_slice(data);
                self.got[addr..addr + data.len()].fill(true);
                self.frames += 1;
                self.bytes += data.len();
                self.c
                    .progress("clone", "bytes", self.bytes.min(self.total), self.total);
                self.ack()?;
                self.next_frame()
            }
            // a frame that stopped short: the line went quiet inside it
            (St::StartRest | St::EndRest | St::DataLen | St::DataBody(_), _) => {
                self.c.abort(Abort::Truncated)
            }
        }
    }
}

machine!(Ft3185Read);

// ---- write -----------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WSt {
    Init,
    WaitStart,
    StartRest,
    Frame,
    EndRest,
    RequestRest,
}

/// What an FT-3185 write does.
pub struct Ft3185WriteConfig {
    /// The image to write, `image_size` bytes with the model code of the radio.
    pub target: Vec<u8>,
    /// Without it the write plans and gates the host data frames and sends nothing (dry run).
    pub live: bool,
    /// The backup image read from the same radio immediately before (the caller reads it with [`Ft3185Read`]); a write
    /// without one is refused.
    pub backup: Option<Vec<u8>>,
}

/// FT-3185 clone write: refuse a target or backup of the wrong size or model, then wait for the radio's start frame
/// and answer each of its requests with the requested slice of the target. `gate` must be a write-path gate built with
/// the same target.
pub struct Ft3185Write {
    c: Core,
    f: Ft3185Frames,
    t: Ft3185Params,
    cfg: Ft3185WriteConfig,
    st: WSt,
    discarded: usize,
    requests: usize,
    /// Start frames the radio sent again before its first request (each acknowledged again).
    start_repeats: usize,
    /// Bytes of the target sent so far, and the bytes the transfer carries.
    bytes: usize,
    total: usize,
}

impl Ft3185Write {
    pub fn new(gate: Gate, cfg: Ft3185WriteConfig) -> Result<Ft3185Write> {
        let (c, f, t) = core(gate, Path::Write)?;
        Ok(Ft3185Write {
            c,
            f,
            t,
            cfg,
            st: WSt::Init,
            discarded: 0,
            requests: 0,
            start_repeats: 0,
            bytes: 0,
            total: 0,
        })
    }

    fn model_ok(&self, image: &[u8]) -> bool {
        image.starts_with(self.f.model_code.as_bytes())
    }

    /// The byte ranges `(start, end)` of the image the clone transfer carries (the image but for the gaps of the spec).
    pub fn planned_ranges(&self) -> Vec<(usize, usize)> {
        transferable(&self.f)
    }

    /// The checks before anything is sent, and the dry run.
    fn plan(&mut self) -> Option<()> {
        if self.cfg.target.len() != self.f.image_size {
            return self.c.refuse(Refuse::TargetSize);
        }
        if !self.model_ok(&self.cfg.target) {
            return self.c.refuse(Refuse::WrongModel);
        }
        let Some(backup) = &self.cfg.backup else {
            return self.c.refuse(Refuse::NoBackup);
        };
        if backup.len() != self.f.image_size || !self.model_ok(backup) {
            return self.c.refuse(Refuse::BackupModel);
        }
        if !self.cfg.live {
            let mut planned = 0;
            for (start, end) in transferable(&self.f) {
                for a in (start..end).step_by(self.f.max_len) {
                    let n = self.f.max_len.min(end - a);
                    let addr = u16::try_from(a).ok()?;
                    let frame = self.f.host_data(addr, &self.cfg.target[a..a + n]);
                    if let Err(refused) = self.c.check(&frame) {
                        return self.c.refuse_gate(refused);
                    }
                    planned += 1;
                }
            }
            self.c.details.set("planned_frames", planned);
            return self.c.finish(Status::DryRun, None);
        }
        self.total = transferable(&self.f).iter().map(|&(a, b)| b - a).sum();
        self.c.exact(1, self.t.start);
        self.st = WSt::WaitStart;
        Some(())
    }

    fn next_frame(&mut self) -> Option<()> {
        // until the first request the radio may still repeat its start frame (quirk `start_repeat`): the start wait
        let wait = if self.requests == 0 {
            self.t.start
        } else {
            self.t.frame
        };
        self.c.exact(1, wait);
        self.st = WSt::Frame;
        Some(())
    }
}

impl Flow for Ft3185Write {
    fn core(&mut self) -> &mut Core {
        &mut self.c
    }

    fn on(&mut self, resp: Resp) -> Option<()> {
        match (self.st, resp) {
            (WSt::Init, _) => self.plan(),
            (WSt::WaitStart, Resp::Bytes(b)) => {
                if b[0] == self.f.start_opcode {
                    self.c.exact(self.f.start.len() - 1, self.t.frame);
                    self.st = WSt::StartRest;
                } else {
                    self.discarded += 1;
                    self.c.exact(1, self.t.start);
                }
                Some(())
            }
            (WSt::WaitStart, _) => self.c.abort(Abort::Timeout),
            (WSt::StartRest, Resp::Bytes(rest)) => {
                self.c.details.set("discarded", self.discarded);
                if self.start_repeats > 0 {
                    self.c.details.set("start_repeats", self.start_repeats);
                }
                if rest != self.f.start[1..] {
                    return self.c.abort(Abort::BadFrame);
                }
                self.c.send(self.f.ack.clone())?;
                self.next_frame()
            }
            (WSt::Frame, Resp::Bytes(b)) => {
                if b[0] == self.f.end_opcode {
                    self.c.exact(self.f.end.len() - 1, self.t.frame);
                    self.st = WSt::EndRest;
                    Some(())
                } else if b[0] == self.f.data_opcode {
                    // the radio is still sending: nothing is answered
                    self.c.abort(Abort::RadioInTransmitMode)
                } else if b[0] == self.f.start_opcode && self.requests == 0 {
                    // the radio did not take the acknowledgement and sends its start frame again: answer it again
                    self.start_repeats += 1;
                    self.c.exact(self.f.start.len() - 1, self.t.frame);
                    self.st = WSt::StartRest;
                    Some(())
                } else if b[0] == self.f.host_opcode {
                    self.c.exact(5, self.t.frame);
                    self.st = WSt::RequestRest;
                    Some(())
                } else {
                    self.c.abort(Abort::UnexpectedFrame)
                }
            }
            (WSt::Frame, _) => self.c.abort(Abort::Timeout),
            (WSt::EndRest, Resp::Bytes(rest)) => {
                if rest != self.f.end[1..] {
                    return self.c.abort(Abort::BadFrame);
                }
                self.c.send(self.f.ack.clone())?;
                // a completed write reports the requests it answered
                self.c.details.0.clear();
                self.c.details.set("requests", self.requests);
                if self.start_repeats > 0 {
                    self.c.details.set("start_repeats", self.start_repeats);
                }
                self.c.finish(Status::Completed, None)
            }
            (WSt::RequestRest, Resp::Bytes(rest)) => {
                let mut req = vec![self.f.host_opcode];
                req.extend(rest);
                let (addr, n) = (be16(&req[2..4]), usize::from(req[4]));
                if req[1] != 4 || req[5] != checksum(&req[..5]) {
                    return self.c.abort(Abort::BadRequest);
                }
                if !(1..=self.f.max_len).contains(&n) || addr + n > self.f.image_size {
                    return self.c.abort(Abort::BadAddress);
                }
                if self.f.touches_gap(addr, n) {
                    // never answered
                    return self.c.abort(Abort::RequestInGap);
                }
                self.requests += 1;
                self.bytes += n;
                self.c
                    .progress("clone", "bytes", self.bytes.min(self.total), self.total);
                let frame = self
                    .f
                    .host_data(u16::try_from(addr).ok()?, &self.cfg.target[addr..addr + n]);
                self.c.send(frame)?;
                self.next_frame()
            }
            (WSt::StartRest | WSt::EndRest | WSt::RequestRest, _) => self.c.abort(Abort::Truncated),
        }
    }
}

machine!(Ft3185Write);
