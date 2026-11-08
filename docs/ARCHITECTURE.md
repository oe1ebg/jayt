# Architecture

How the code is built on the spec. Facts about the formats live in `spec/`; decisions in `docs/adr/`.

```
spec/ ──► conformance/ ──► crates/jayt-core ──┬─► crates/jayt-cli (jayt, jayt mcp)
                                              ├─► crates/jayt-py  (PyPI: jayt)
                                              └─► crates/jayt-wasm ──► packages/jayt-js (npm: jayt) ──► packages/ui ──┬─► apps/web
                                                                                                                      └─► apps/desktop (Tauri; Rust side uses jayt-core + jayt-serial directly)
```

- **jayt-core** (sans-IO, `crates/jayt-core/src`): the dictionary JSON and the radio schema are embedded with `include_str!` and parsed once (`spec`, std `OnceLock`; unknown keys tolerated, parts not yet needed stay `serde_json::Value`). A unit test fails when `spec/dictionary` holds a file that is not embedded or an embedded text differs from the file. Modules: `error` (every parse error carries offset and region name), `detect` (content-based, driven by the spec: layout sizes, the marker regions and constants of the `layout_detection` rules, the microSD banner, the clone-stream start frame, the model code of `check.json`; exactly one format must match), `format::{ftx1_adms, ftx1_image, ftx1_rt, ftx1_sd, ft3185_image, ft3185_rt, ft3185_wire}` (one container module per format, all built on `format::walker`, the generic regions/records/fields decoder and encoder of ADR 0013), `document` (radio document, `ExportOptions`, `ImportOptions`, `Parsed`), `check` (`Finding`, rules of `check.json`), `menu`, `normalise`. Public entry points: `detect(&[u8]) -> Result<Detected>`, `parse(&[u8]) -> Result<Parsed>`, `Parsed::export(ExportOptions)`, `Parsed::build()`, `import(&Document, ImportOptions) -> Result<Vec<u8>>`, `check(&[u8]) -> Result<Vec<Finding>>`; the ones whose module is not written yet return `Error::Unsupported`. Later modules: `convert`, `protocol::{ftx1, ft3185}` (state machines: `next_request() -> Frame`, `feed(&answer) -> Progress`), `gate` (allowlist/write-set enforcement), `capture`.
- **Workspace**: root `Cargo.toml` (shared versions in `[workspace.dependencies]`, `unsafe_code = "forbid"`), `rust-toolchain.toml` pins the compiler (rustup on CI). Members today: `jayt-core`, `jayt-cli` (binary `jayt`). `jayt-serial`, `jayt-py` and `jayt-wasm` join later. Tiers: `cargo test --workspace` (unit, next to the code) and `cargo test --workspace --features integration` (`crates/*/tests/`: the conformance harness over `conformance/MANIFEST.json` and the CLI end to end).
- **jayt-serial**: the only place a serial port is opened natively (`serialport` crate); drives a state machine over a port.
- **Transports elsewhere**: WebSerial (`packages/jayt-js`), node `serialport` (optional peer), `pyserial` (optional extra), fake radios (`conformance/`).
- **Error model**: every parse error carries file offset and region name; check findings carry code, severity, offset, length and message.
- **Bindings** are thin: no logic in `jayt-py`/`jayt-wasm` beyond type conversion.
- **UI** edits only the radio document; vendor structures are never shown as editable.

Details are filled in per milestone; this page stays short and current.
