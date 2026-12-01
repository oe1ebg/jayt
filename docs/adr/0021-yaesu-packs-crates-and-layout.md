# 21. Yaesu packs: one crate per radio, spec derived at build time

**Status:** proposed
**Date:** 2026-12-01

## Context

jayt is a rigpack product (ADR 0020). A pack is the kit's unit for one radio: a spec, formats, field types and check
rules behind the kit's `Pack` trait. The first switchover slice (S1, codec) adds the FT-3185 pack beside `jayt-core`.
The shared dictionaries in `spec/dictionary` hold both radios, and the kit's `embed_spec!` accepts only a literal
directory. The owner chose "option B" for the spec source (2026-12-01).

## Decision drivers

- `jayt-core` and every front end keep working unchanged until the codec switchover.
- One copy of every spec fact (AGENTS.md): no second dictionary for the pack.
- The pack's normal dependencies are the kit crates only, never a jayt crate (R24).

## Considered options

1. Split `spec/dictionary` per radio now: rejected for this slice; it changes every consumer of the spec.
2. Copy the FT-3185 dictionaries into the pack crate: rejected; a second copy drifts.
3. A build script that derives the radio's subset from the shared files (option B): chosen.

## Decision

- One pack crate per radio, under `crates/`; the FT-3185 first: `jayt-pack-ft3185`. The FTX-1 pack follows the same
  layout, unless the kit's pack interface forces another split.
- During S1 `jayt-core` keeps every code path; the CLI, the bindings and the UI keep using it until the codec
  switchover.
- The pack's `build.rs` reads the shared dictionaries (with `rerun-if-changed`), derives the FT-3185 subset, reshapes
  it to the kit schemas at the pin and writes it to `OUT_DIR`. The pack loads it with the kit's `Spec::new` over
  `include_str!` entries.
- `jayt-core` is a dev-dependency of the pack for the parity test only.
- A later per-radio split of `spec/dictionary` is a separate decision.

## Consequences

- The pack's formats duplicate `jayt-core`'s FT-3185 logic until the switchover; the parity test over `conformance/`
  keeps both equal, and the differences caused by the kit are recorded as kit findings (R26).
- A change in the shared dictionaries rebuilds the pack.
