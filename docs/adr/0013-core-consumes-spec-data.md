# 13. How the Rust core consumes the spec

**Status:** superseded by 0014
**Date:** 2026-11-08

## Context
M1 builds `jayt-core` (R9) on the spec of M0: Kaitai byte layouts (`spec/ksy`), JSON dictionaries (`spec/dictionary`) and JSON Schemas (`spec/schema`). AGENTS.md requires that code loads or embeds the spec and never carries a second copy of a table. Kaitai Struct 0.11 has no stable Rust target. The Python tooling already decodes every fixture from the dictionaries alone (generators, `spec_check`, the reference gate), so the dictionaries are complete enough to drive a decoder.
## Decision drivers
- One source of truth: a fix in `spec/` reaches every binding without a hand edit.
- Byte-identical round trips (R8) and strict check (R10) on every fixture and real file.
- Builds for native, Python (abi3) and wasm without a code generator at run time.
- Readable, reviewable code for the safety paths (gates, write sequences).
## Considered options
1. Generate Rust parsers from the `.ksy` files (unofficial Kaitai Rust target).
2. Hand-written Rust parsers per format, checked against the dictionaries by tests.
3. A generic, spec-driven decoder/encoder in `jayt-core`: the dictionaries and the protocol lists are embedded with `include_str!` and parsed once at start (`serde`), regions, records and fields are walked from `fields.json`, values mapped by `enums.json`/`normalisation.json`; the radio document types are generated at build time from `radio.schema.json` (`build.rs`, typify-style codegen); the safety lists are read only from `protocol_*.json`. The `.ksy` files stay the reference for third parties and for the Python/JS conformance check.
4. Option 3 for data, but hand-written state machines and gates that read their lists from the embedded protocol files.
## Decision
Option 3 with the protocol part of option 4: data-driven decoding, encoding, export, import, check and conversion; hand-written sans-IO state machines (ADR 0004) and gate whose every admitted form, region and key comes from the embedded `protocol_*.json` (no command literal in code, R5). A build-time test fails when an embedded file and `spec/` differ.
## Consequences
- Good: no second copy of any table; spec changes need no Rust edits for data; the same walk serves all formats and both radios; small reviewable gate code.
- Bad: a generic walker is harder to debug than per-format code; performance is bounded by interpretation (fine for files of at most 129 kB); the codegen of `radio.schema.json` needs a small build dependency (owner approval per SPEC "new dependency").
- Follow-ups: choose the schema-to-Rust codegen crate (owner approval); port `tools/protocol_gate.py` and its tests first, with the 100 % branch floor of R22; the conformance harness compares Rust output with the expected documents and the protocol transcripts.
