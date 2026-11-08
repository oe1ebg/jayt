//! The seam between the driver and a port.

use std::time::Duration;

/// A transport failed. The driver treats every error as "the radio has gone" ([`jayt_core::protocol::session::Machine::disconnected`]).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransportError {
    /// The device went away (unplugged, powered off, re-enumerated).
    #[error("the port is gone: {0}")]
    Gone(String),
    /// Any other I/O failure, or a port that could not be opened.
    #[error("serial I/O: {0}")]
    Io(String),
}

/// Bytes in and out of a port, with a monotonic clock. The driver is the only caller; it never sends bytes that did not
/// come out of a machine's `Action::Send`.
pub trait Transport {
    /// Write all of `bytes` (and flush them to the device).
    fn write_all(&mut self, bytes: &[u8]) -> Result<(), TransportError>;

    /// Read what arrives, waiting up to `timeout` for the first byte. `Ok(0)` means nothing arrived in time.
    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize, TransportError>;

    /// Change the serial rate; the other settings stay.
    fn set_baud(&mut self, baud: u32) -> Result<(), TransportError>;

    /// Time since the transport was opened. Monotonic. A fake transport runs a virtual clock that only advances when a
    /// read times out, so a test never sleeps.
    fn now(&self) -> Duration;

    /// Release the port. Calling it twice is harmless.
    fn close(&mut self);

    /// Whether bytes written here reach a real radio. Only a simulated transport may say no; the driver refuses to run
    /// a write-path machine on any transport that does (AGENTS.md "Radio safety": live writes are not enabled).
    fn reaches_radio(&self) -> bool {
        true
    }
}
