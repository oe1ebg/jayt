# 18. An internal crate `jayt-spec` embeds the spec

**Status:** accepted
**Date:** 2026-11-17

## Context
`jayt-core` embedded the spec with `include_str!` paths that leave the crate directory (`../../../spec/...`). A Python sdist of `crates/jayt-py` holds only that crate and the crates it needs. The spec files sit outside them, so the sdist could not be built on its own. The release workflow therefore has no sdist step (`TODO(sdist)`, see `docs/RELEASING.md`).

The spec stays the single source of truth (SPEC R5). The sdist needs the files inside a package root that maturin packs.

## Decision drivers
- One copy of the spec, in `spec/` (R5).
- No new third-party dependency.
- The sdist builds on its own, from the archive alone.
- The public API and behaviour of `jayt-core` stay the same.
- A check can show that the embedded files and the packed files agree.

## Considered options
1. Keep `include_str!` with `..` paths and add them to the maturin `include` list. Rejected: maturin 1.15 rejects `..` in `include`.
2. Copy the spec into `crates/jayt-core`. Rejected: a second copy of the spec, against R5. The two copies can drift.
3. A build script that copies the spec files into the crate. Rejected: the script reads from outside the crate, so it fails in the unpacked sdist, where the files are not present. It also hides the real source of the data.
4. A third-party crate that embeds files. Rejected: a new dependency for something `include_str!` does.
5. An internal workspace crate `jayt-spec` whose package root is `spec/`.

## Decision
Option 5.
- The crate `jayt-spec` has its package root at `spec/` (`spec/Cargo.toml`, `spec/src/lib.rs`). It sets `publish = false` and has no dependencies.
- `spec/Cargo.toml` has an explicit `include` list: the manifest, `src/lib.rs`, the dictionary files that the code embeds and the radio schema. No entry contains `..`.
- `spec/src/lib.rs` embeds each file with `include_str!` relative to its own manifest and exposes one `pub const` per file.
- `jayt-core` takes the spec texts from `jayt-spec`. It has no `include_str!` of a spec file outside its own directory in non-test code.
- A unit test in `jayt-spec` checks that every `include_str!` path is in the `include` list and that every `include` entry exists.
- An integration test builds an sdist, unpacks it into an empty directory outside the repository, builds a wheel from it and imports the module.
- The release workflow is not changed by this decision. Adding the sdist step to `release.yml` is the owner's change.

## Consequences
- Good: the sdist builds on its own, and the spec has one copy.
- Good: no new third-party dependency.
- Good: a file that code embeds but the `include` list lacks fails a fast unit test, not only the sdist build.
- Bad: a new embedded file needs an entry in two places in `spec/` (the constant and the `include` list). The unit test catches a missing entry.
- Bad: `spec/` now holds a `Cargo.toml` and `src/`, which tools that scan `spec/` must tolerate.
- Not changed: `read_allowlist`, `write_set`, `LIVE_WRITE_RADIOS` and the spec files themselves.

## Amendment 2026-11-18
Each text and `DICTIONARY_FILES` are now `pub static`, not `pub const`. Names and types stay the same.

A const is inlined at each use, so the wasm module held several copies of each text. A static has one address, so the module holds each text once.
