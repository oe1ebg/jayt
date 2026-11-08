//! A scripted transport: plays the radio of a transcript, on a virtual clock.
//!
//! The rules are the ones of the transcript format (`spec/schema/protocol_transcript.schema.json`): a radio event is
//! released once every host event before it has been written; a read that finds nothing released takes the whole
//! timeout (on the virtual clock: nothing sleeps) and returns no bytes, which is how a transcript expresses a timeout; a
//! host write must equal the next recorded host frame. A radio `disconnect` event makes every later read and write fail.
//!
//! Anything the driver does that the script does not expect (a write that differs, a write when the transcript has a
//! radio frame next, a write after the end) is kept in [`ScriptedTransport::violations`] and fails the write; a test
//! asserts the list is empty.

use std::collections::VecDeque;
use std::time::Duration;

use crate::transcript::{Event, Transcript};
use crate::transport::{Transport, TransportError};

/// One step of a script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// The host must write exactly these bytes. `lost`: the write fails (the radio had gone).
    Host { data: Vec<u8>, lost: bool },
    /// The radio puts these bytes on the wire.
    Radio(Vec<u8>),
    /// The radio goes away.
    Disconnect,
}

impl Step {
    pub fn from_event(e: &Event) -> Step {
        if e.disconnect {
            Step::Disconnect
        } else if e.host {
            Step::Host {
                data: e.data.clone(),
                lost: e.lost,
            }
        } else {
            Step::Radio(e.data.clone())
        }
    }
}

/// The scripted transport.
#[derive(Debug)]
pub struct ScriptedTransport {
    steps: Vec<Step>,
    pos: usize,
    /// The rest of a radio event that did not fit the caller's buffer.
    carry: VecDeque<u8>,
    clock: Duration,
    gone: bool,
    closed: bool,
    baud_changes: Vec<u32>,
    violations: Vec<String>,
}

impl ScriptedTransport {
    pub fn new(steps: Vec<Step>) -> ScriptedTransport {
        ScriptedTransport {
            steps,
            pos: 0,
            carry: VecDeque::new(),
            clock: Duration::ZERO,
            gone: false,
            closed: false,
            baud_changes: Vec::new(),
            violations: Vec::new(),
        }
    }

    /// The script of a transcript.
    pub fn from_transcript(t: &Transcript) -> ScriptedTransport {
        ScriptedTransport::new(t.events.iter().map(Step::from_event).collect())
    }

    /// What the driver did that the script did not expect.
    pub fn violations(&self) -> &[String] {
        &self.violations
    }

    /// The rates the driver asked for, in order.
    pub fn baud_changes(&self) -> &[u32] {
        &self.baud_changes
    }

    /// Steps not played yet.
    pub fn remaining(&self) -> &[Step] {
        &self.steps[self.pos..]
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    fn violate(&mut self, text: String) -> TransportError {
        self.violations.push(text.clone());
        TransportError::Io(text)
    }
}

fn head(b: &[u8]) -> String {
    format!("{:02x?}", &b[..b.len().min(16)])
}

impl Transport for ScriptedTransport {
    fn write_all(&mut self, bytes: &[u8]) -> Result<(), TransportError> {
        if self.gone {
            return Err(TransportError::Gone("the radio disconnected".to_owned()));
        }
        match self.steps.get(self.pos).cloned() {
            Some(Step::Host { data, lost }) if data == bytes => {
                self.pos += 1;
                if lost {
                    self.gone = true;
                    Err(TransportError::Gone("the radio had gone".to_owned()))
                } else {
                    Ok(())
                }
            }
            Some(Step::Host { data, .. }) => Err(self.violate(format!(
                "step {}: host wrote {}, the script has {}",
                self.pos,
                head(bytes),
                head(&data)
            ))),
            Some(other) => Err(self.violate(format!(
                "step {}: host wrote {}, the script has {other:?}",
                self.pos,
                head(bytes)
            ))),
            None => Err(self.violate(format!("host wrote {} after the script ended", head(bytes)))),
        }
    }

    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize, TransportError> {
        if self.gone {
            return Err(TransportError::Gone("the radio disconnected".to_owned()));
        }
        if self.carry.is_empty() {
            match self.steps.get(self.pos) {
                Some(Step::Radio(data)) => {
                    self.carry.extend(data.iter().copied());
                    self.pos += 1;
                }
                Some(Step::Disconnect) => {
                    self.pos += 1;
                    self.gone = true;
                    return Err(TransportError::Gone("the radio disconnected".to_owned()));
                }
                _ => {
                    self.clock += timeout;
                    return Ok(0);
                }
            }
        }
        let n = buf.len().min(self.carry.len());
        for slot in buf.iter_mut().take(n) {
            *slot = self.carry.pop_front().unwrap_or_default();
        }
        Ok(n)
    }

    fn set_baud(&mut self, baud: u32) -> Result<(), TransportError> {
        self.baud_changes.push(baud);
        Ok(())
    }

    fn now(&self) -> Duration {
        self.clock
    }

    fn close(&mut self) {
        self.closed = true;
    }

    fn reaches_radio(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(b: &[u8]) -> Step {
        Step::Host {
            data: b.to_vec(),
            lost: false,
        }
    }

    #[test]
    fn plays_radio_frames_in_order_and_times_out_otherwise() {
        let mut t = ScriptedTransport::new(vec![host(b"ID;"), Step::Radio(b"ID0840;".to_vec())]);
        let mut buf = [0u8; 4];
        // nothing released before the host frame is written: the read takes the whole timeout
        assert_eq!(t.read(&mut buf, Duration::from_millis(300)), Ok(0));
        assert_eq!(t.now(), Duration::from_millis(300));
        t.write_all(b"ID;").unwrap();
        // the radio frame is longer than the buffer: it comes in pieces, without time passing
        assert_eq!(t.read(&mut buf, Duration::from_secs(1)), Ok(4));
        assert_eq!(&buf, b"ID08");
        assert_eq!(t.read(&mut buf, Duration::from_secs(1)), Ok(3));
        assert_eq!(&buf[..3], b"40;");
        assert_eq!(t.now(), Duration::from_millis(300));
        // the script is over: reads time out, writes are violations
        assert_eq!(t.read(&mut buf, Duration::from_secs(1)), Ok(0));
        assert!(t.write_all(b"x").is_err());
        assert_eq!(t.violations().len(), 1);
        assert!(t.remaining().is_empty());
    }

    #[test]
    fn writes_that_differ_are_violations() {
        let mut t = ScriptedTransport::new(vec![host(b"ID;"), Step::Radio(b"x".to_vec())]);
        assert!(t.write_all(b"VE0;").is_err());
        t.write_all(b"ID;").unwrap();
        // the script has a radio frame next, the host writes
        assert!(t.write_all(b"ID;").is_err());
        assert_eq!(t.violations().len(), 2);
        assert!(t.violations()[0].contains("host wrote"));
        assert!(t.violations()[1].contains("Radio"));
    }

    #[test]
    fn disconnect_and_lost_writes_end_the_session() {
        let mut t = ScriptedTransport::new(vec![Step::Radio(b"a".to_vec()), Step::Disconnect]);
        let mut buf = [0u8; 8];
        assert_eq!(t.read(&mut buf, Duration::from_secs(1)), Ok(1));
        assert!(matches!(
            t.read(&mut buf, Duration::from_secs(1)),
            Err(TransportError::Gone(_))
        ));
        assert!(matches!(
            t.read(&mut buf, Duration::from_secs(1)),
            Err(TransportError::Gone(_))
        ));
        assert!(matches!(t.write_all(b"x"), Err(TransportError::Gone(_))));
        assert!(t.violations().is_empty());

        let mut t = ScriptedTransport::new(vec![Step::Host {
            data: b"PS9;".to_vec(),
            lost: true,
        }]);
        assert!(matches!(t.write_all(b"PS9;"), Err(TransportError::Gone(_))));
        assert!(matches!(
            t.read(&mut buf, Duration::from_secs(1)),
            Err(TransportError::Gone(_))
        ));
        assert!(t.violations().is_empty());
    }

    #[test]
    fn records_rate_changes_and_close() {
        let mut t = ScriptedTransport::new(vec![]);
        t.set_baud(4800).unwrap();
        t.set_baud(115200).unwrap();
        assert_eq!(t.baud_changes(), &[4800, 115200]);
        assert!(!t.is_closed());
        t.close();
        t.close();
        assert!(t.is_closed());
    }

    #[test]
    fn steps_from_events() {
        let mut e = Event {
            host: true,
            label: "x".into(),
            entry: None,
            data: vec![1],
            lost: true,
            disconnect: false,
            t_ms: None,
            unavailable: None,
        };
        assert_eq!(
            Step::from_event(&e),
            Step::Host {
                data: vec![1],
                lost: true
            }
        );
        e.host = false;
        assert_eq!(Step::from_event(&e), Step::Radio(vec![1]));
        e.disconnect = true;
        assert_eq!(Step::from_event(&e), Step::Disconnect);
    }
}
