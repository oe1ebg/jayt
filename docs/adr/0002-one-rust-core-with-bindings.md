# 2. One Rust core with generated bindings

**Status:** accepted
**Date:** 2026-11-06

## Context
Libraries are wanted in Rust, Python and JavaScript, plus a CLI, a desktop app and a browser tool. Lossless, byte-exact parsing and writing is the hard part and must be identical everywhere.
## Decision drivers
- One codec to keep correct; a conformance corpus proves it once.
- Browser, Node, Python and desktop targets from the same code.
- Writers cannot be generated from a parse-only spec, so some hand-written code is unavoidable.
## Considered options
1. Independent implementations per language, validated against a shared corpus.
2. One Rust core; Python via PyO3/maturin, JavaScript via wasm-bindgen; CLI and Tauri use the crate directly.
3. Rust core plus a separately maintained pure-Python package.
## Decision
Option 2. Bindings are thin (type conversion only). The spec remains the thing others build from; the Kaitai layer and the conformance corpus let a third party validate an independent implementation.
## Consequences
- Good: one implementation, one test suite, identical behaviour.
- Bad: native build step for Python and wasm; CI matrix needed from day one.
