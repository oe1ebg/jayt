//! The radio protocols (R5, R9 protocol parts): the frame codecs and the protocol gate. Sans-IO: nothing here opens a
//! port, waits or sleeps; the transports and the state machines call these functions with bytes.
//!
//! * [`frames`]: build and parse the FTX-1 keyed block frames, the ASCII CAT frames and the FT-3185 clone frames, from
//!   the byte layouts of `spec/ksy/` and the facts of `spec/dictionary/protocol_*.json`.
//! * [`gate`]: the protocol gate; every frame that leaves the core is checked by [`gate::Gate::check`] first.

pub mod frames;
pub mod gate;

pub use gate::{EntryId, Gate, GateError, Path, Refused};
