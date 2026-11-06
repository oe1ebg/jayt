# 4. Sans-IO protocol core

**Status:** accepted
**Date:** 2026-11-06

## Context
The radio protocols must run from a native CLI, a Python script, a Node process, a browser (WebSerial) and a Tauri app.
## Decision drivers
- One protocol implementation; transports differ per platform.
- Deterministic tests against recorded frame sequences and fake radios without a port.
## Considered options
1. Protocol code that owns the serial port (native only).
2. Async traits abstracting the port (pulls an async runtime into every target).
3. Sans-IO state machines: `next_request() -> Frame`, `feed(answer) -> Progress`; transports outside the core.
## Decision
Option 3. `jayt-core` has no I/O and no async. `jayt-serial`, the JS transports, `pyserial` glue and the fake radios drive the state machines.
## Consequences
- Good: identical behaviour everywhere; trivially testable; wasm-friendly.
- Bad: timing and retry policy must be expressed as state, not as sleeps; transports carry the timers.
