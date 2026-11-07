# Architecture

How the code is built on the spec. Facts about the formats live in `spec/`; decisions in `docs/adr/`.

```
spec/ ──► conformance/ ──► crates/jayt-core ──┬─► crates/jayt-cli (jayt, jayt mcp)
                                              ├─► crates/jayt-py  (PyPI: jayt)
                                              └─► crates/jayt-wasm ──► packages/jayt-js (npm: jayt) ──► packages/ui ──┬─► apps/web
                                                                                                                      └─► apps/desktop (Tauri; Rust side uses jayt-core + jayt-serial directly)
```

- **jayt-core** (sans-IO): `detect`, `format::{ftx1_adms, ftx1_rt, ft3185}`, `image::{ftx1, ft3185}`, `model` (radio document, serde), `convert`, `menu`, `check`, `protocol::{ftx1, ft3185}` (state machines: `next_request() -> Frame`, `feed(&answer) -> Progress`), `gate` (allowlist/write-set enforcement), `capture`. The dictionary JSON is embedded with `include_str!` and parsed once.
- **jayt-serial**: the only place a serial port is opened natively (`serialport` crate); drives a state machine over a port.
- **Transports elsewhere**: WebSerial (`packages/jayt-js`), node `serialport` (optional peer), `pyserial` (optional extra), fake radios (`conformance/`).
- **Error model**: every parse error carries file offset and region name; check findings carry code, severity, offset, length and message.
- **Bindings** are thin: no logic in `jayt-py`/`jayt-wasm` beyond type conversion.
- **UI** edits only the radio document; vendor structures are never shown as editable.

Details are filled in per milestone; this page stays short and current.
