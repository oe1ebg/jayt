//! `jayt-serial` (R11, R12, ADR 0004): everything between the sans-IO protocol machines of `jayt-core` and a serial port.
//!
//! * [`transport`]: the [`Transport`] trait (write, read with a timeout, set the rate, close, a monotonic clock).
//! * [`serial`]: the `serialport` implementation and the port listing. Port settings come from the `link` section of
//!   `protocol_<radio>.json` ([`link`]), never from constants.
//! * [`driver`]: [`drive`] runs a [`jayt_core::protocol::session::Machine`] over a [`Transport`]. It executes `Send`,
//!   `Wait`, `SetBaud` and `SaveBackup`, feeds bytes and elapsed time back, and records every frame both ways in a
//!   [`capture::Capture`].
//! * [`capture`]: the capture recorder and its JSON form, which is the transcript format of `conformance/protocol/`
//!   (`spec/schema/protocol_transcript.schema.json`) with a `t_ms` time stamp on every event; and the decoder that
//!   lists the frames of a capture or transcript with the gate's verdict on every host frame.
//! * [`fake`] and [`transcript`]: a scripted transport that replays a transcript, so the driver and everything above it
//!   are tested without a radio.
//! * [`live`]: the operations the command-line tool offers (identify, read, write). Identify and read build their
//!   machines from a **read-path** gate only. A write builds its machine from a **write-path** gate and runs only on a
//!   transport the caller passes in that does not reach a radio; this crate has no entry point that runs a write machine
//!   on a real port (the driver and the port-opening entry each refuse it).
//!
//! The crate never picks a port by itself, reads no environment variable and no configuration file.

pub mod backup;
pub mod capture;
pub mod driver;
pub mod fake;
mod hex;
pub mod identity;
pub mod live;
pub mod plans;
pub mod serial;
pub mod transcript;
pub mod transport;

/// The port settings of a radio and the classification of ports are sans-IO and live in `jayt-core`; they are
/// re-exported here under their old paths.
pub use jayt_core::link;
pub mod classify {
    pub use jayt_core::ports::{classify, drop_macos_tty_twins, ClassifiedPort, PortClass};
}

pub use capture::{decode_document, decode_document_with, Capture, Decoded, Verdict};
pub use classify::{classify, ClassifiedPort, PortClass};
pub use driver::{drive, DriverError, End};
pub use fake::ScriptedTransport;
pub use link::{Link, Radio};
pub use serial::{list_classified, list_ports, PortInfo, SerialTransport};
pub use transport::{Transport, TransportError};
