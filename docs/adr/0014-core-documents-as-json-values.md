# 14. The Rust core keeps radio documents as JSON values

**Status:** accepted
**Date:** 2026-11-08

Supersedes [0013](0013-core-consumes-spec-data.md).

## Context
ADR 0013 decided that `jayt-core` embeds the dictionaries, decodes and encodes with a spec-driven walker, keeps hand-written state machines and gate that read only `protocol_*.json`, and generates the radio document types from `radio.schema.json` at build time. A spike with the `typify` generator on the schema (2026-11-08) showed: the schema does not generate as is (`if`/`then` on `radio`, cross-file and nested `$ref`, the `-`/`+` enum values, fixed arrays above 32 items, an uninhabited enum for the microSD byte form); after six schema changes 84 of 84 expected documents deserialize but only 42 serialize back identically, because empty arrays are dropped, which breaks the lossless round trip; the generated code is about 50,000 lines with untagged enums and errors without offset or region.
## Decision drivers
- The walker produces documents from the `doc_key`s of `fields.json`; typed structs would be a second copy of the schema.
- Lossless round trip, including empty versus absent.
- The schema serves Python, JavaScript and the docs; it is not bent for one generator.
- Errors carry offset and region (AGENTS).
## Considered options
1. Generated types (ADR 0013), with the schema changes the generator needs.
2. Generated types from a preprocessed copy of the schema (script in `tools/`), with workarounds for the open problems.
3. Hand-written structs for the whole document, checked against the schema by a test.
4. Documents as `serde_json::Value` built and read by the walker; small hand-written typed views only where code needs them (for example the channel entry); schema conformance checked at test time.
## Decision
Option 4. Everything else of ADR 0013 stands: the dictionaries are embedded with `include_str!` and parsed once; decoding, encoding, export, import, check and conversion are driven by the spec data; the sans-IO state machines (ADR 0004) and the gate are hand-written and read every admitted form, region and key from the embedded `protocol_*.json` only; a test fails when an embedded file differs from `spec/`. Schema conformance: `tools/spec_check.py` validates every expected document against `radio.schema.json`, and the Rust integration tests compare every export with those expected documents key for key. No runtime JSON Schema validator and no code generator are added.
## Consequences
- Good: no second copy of the schema; lossless round trip by construction; no generator dependencies; the schema stays as the spec needs it.
- Bad: no compile-time check of document keys in Rust; a misspelled key is caught by the conformance tests, not the compiler.
- Follow-ups: typed views are added per need and tested against the expected documents; TypeScript types for the JS package (R14) may still be generated from the schema on the JS side.
