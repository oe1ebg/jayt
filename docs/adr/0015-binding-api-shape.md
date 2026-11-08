# 15. Binding API shape: plain data in and out, the core's sans-IO machines exposed as objects

**Status:** proposed
**Date:** 2026-11-08

## Context
ADR 0002 decides that Python (PyO3/maturin) and JavaScript (wasm-bindgen) get thin bindings over one Rust core; SPEC R13/R14 name what they offer (detect, check, parse, build, documents to and from JSON/YAML, convert, protocol state machines, a thin transport per language). ADR 0014 keeps documents as JSON values in the core. What is still open is the shape callers see: typed classes or plain data, how errors look, how the sans-IO machines (ADR 0004) and the gates (ADR 0005) are exposed, and what a binding may add.
## Decision drivers
- Thin bindings: no logic beyond type conversion (AGENTS.md conventions), so the conformance corpus proves every language at once.
- Documents are already JSON-shaped and schema-described (`spec/schema/radio.schema.json`); the same document must be usable from the CLI, Python and JavaScript without conversion code.
- The safety rules must hold in every language: no binding can open an opt-in, widen a list or run a write the core would refuse.
- One API surface to document and test; names and semantics identical in Python and JavaScript, idiomatic casing only.
## Considered options
1. Typed wrapper classes per format and per document part (Python dataclasses / TypeScript classes) generated from the schema.
2. Plain data: bytes in, bytes out; documents as native dict/list (Python) and plain objects (JavaScript), typed only by the schema (TypeScript types generated from `spec/schema/`, Python `TypedDict` stubs optional); a small set of free functions mirroring the CLI; the protocol machines as opaque objects with the event/action methods of the core.
3. A JSON-string interface only (every function takes and returns JSON text).
## Decision
Option 2.
- **Functions** (same names in both languages, snake_case in Python, camelCase in JavaScript): `detect(bytes)`, `check(bytes, strict=False)`, `info(bytes)`, `export(bytes, lossless=False, country=None)`, `build(document, template=None, to=None, country=None, region=None, force=False)` (the CLI's `import`), `convert(document, to_radio, template=None, region=None)`, `diff(old, new)`, `dump(bytes, region)`, `document_to_yaml(document)`, `document_from_yaml(text)`, `spec_version()`, the lookups of the MCP server (`dict_lookup`, `dict_search`, `cat_describe`, `tones`), and the document edits (`channels_get/set/delete`, `settings_get/set`). Each returns plain data (or bytes) exactly as the CLI's `--json` output carries it, plus the notes the CLI prints.
- **Errors** are one exception type per language (`jayt.JaytError` / `JaytError`) carrying `kind` (parse, request, refused, template_required, …), `message`, and, where the core has them, `offset` and `region`; check findings are data, not errors.
- **Protocol machines** are opaque objects created only through constructors that load the gate from the embedded spec (`Ftx1Identify`, `Ftx1Read`, `Ft3185Read`; the write machines only when the build enables writes, which no build does before M5). Methods `start()`, `feed(bytes)`, `tick(seconds)`, `disconnected()`, `backup_saved()` return lists of plain action records (`send` with the frame and its admitting entry, `wait`, `set_baud`, `save_backup`, `progress`, `done`, `failed`). Opt-ins are passed by key and checked by the core; nothing in a binding can construct a `send` action.
- **Transports** are optional, in the binding language, and only drive a machine: Python `jayt.serial` on `pyserial` (an optional extra), JavaScript WebSerial and Node `serialport` (an optional peer). They never write bytes that did not come from a `send` action, and they refuse a write-path machine on a real port exactly as the Rust driver does.
- **Versions** follow the workspace version; the package name is `jayt` in both languages; releases go to GitHub Releases and GitHub Packages only (ADR 0008).
## Consequences
- Good: no generated class hierarchy to keep in step with the schema; the CLI's JSON output, the MCP tools and the bindings share one shape, so one set of conformance expectations covers all of them.
- Good: the safety boundary stays in the core; a binding has no code path that could widen it.
- Bad: callers get dicts/objects rather than typed attributes; type checking relies on generated TypeScript types and optional Python stubs.
- Follow-ups: a generated `TypedDict` stub for the Python package (later, if wanted); the write machines are added to the bindings in M5 with the same gates.

## Amendments (proposed)

*2026-11-09. The decision above stands; these amendments say how it is kept true. Proposed until the owner accepts them.*

- **A machine-readable contract.** `spec/dictionary/binding_api.json` (schema `spec/schema/binding_api.schema.json`) lists every function (arguments with type, optional and default; result keys), the error kinds (one list), the action records and the machine classes with their options. Both test suites check their binding against it, and the TypeScript types of the JavaScript package are generated from it. "Same names and semantics" is therefore tested, not hoped for.
- **One implementation.** The plain-data functions and the machines live once, in `jayt_core::api`; `jayt-py` and `jayt-wasm` convert types only. The sans-IO parts of `jayt-serial` the bindings needed (the link description, the classification of described ports) moved to `jayt-core` (`link`, `ports`) and are re-exported by `jayt-serial`; the opt-ins of the read path are derived from the `read_allowlist` of the protocol dictionary.
- **The decisions the first two builds made differently** are made once (see `SPEC.notes.md`, 2026-11-09): `build` returns `{data, bytes, errors, warnings, notes, findings, check_failed?}`; the error kinds are the contract's 13 in both languages; `convert` takes `to` and `force` and then also returns the built `file`; `Ftx1Read` takes `cat` and `p105` in both; `linkSettings` and `classifyPorts` exist in both; optional arguments are a trailing options object in JavaScript (unknown options refused).
- **Consequence.** Adding or changing a function, an argument, a result key or an error kind is a change of the contract first; a binding that drifts fails its contract test. A language idiom may differ where the language forces it (a wrong argument type is a `TypeError` in Python), and such cases are listed in `SPEC.notes.md`.

