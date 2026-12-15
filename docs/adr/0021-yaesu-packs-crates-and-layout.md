# 21. Yaesu packs: crates and layout

**Status:** proposed
**Date:** 2026-12-15

## Context

jayt is a rigpack product (ADR 0020). A pack is the kit's unit for one radio: a spec, formats, field types and check
rules behind the kit's `Pack` trait. The first switchover slice (S1, codec) adds the FT-3185 pack beside `jayt-core`.
The shared dictionaries in `spec/dictionary` hold both radios and serve every other product. The kit reads a pack's spec
with `embed_spec!`, which since the kit commit pinned in `tools/kit_pin.json` also accepts a directory of `OUT_DIR`.

## Decision drivers

- `jayt-core` and every front end keep working unchanged until the codec switchover.
- One copy of every spec fact (AGENTS.md): no second dictionary for the pack.
- The pack's normal dependencies are the kit crates only, never a jayt crate (R24).

## Considered options

1. Split `spec/dictionary` per radio now: rejected for this slice; it changes every consumer of the spec.
2. Copy the FT-3185 dictionaries into the pack crate: rejected; a second copy drifts.
3. A build script that selects the radio's part of the shared files and embeds it: chosen.

## Decision

- One pack crate per radio, under `crates/`; the FT-3185 first: `jayt-pack-ft3185`. The FTX-1 pack follows the same
  layout, unless the kit's pack interface forces another split. Each pack supplies the formats of its radio; the
  FT-3185 pack starts with the bare image (`ft3185_image`) and gains the other two formats in later slices.
- During S1 `jayt-core` keeps every code path; the CLI, the bindings and the UI keep using it until the codec
  switchover. No product crate depends on a pack yet.
- The pack's `build.rs` reads the shared dictionaries (with `rerun-if-changed`) and writes the selection to
  `OUT_DIR/spec`. The formats of the pack are one constant; the selection holds those formats and every region, record,
  field, enum, undecoded range, check rule and normalisation rule that they need. The pack embeds the files with
  `embed_spec!`. The selection logic is a module of the pack (`select.rs`) that the build script includes and unit
  tests call.
- The selection changes no value. The shape changes are exactly these: `schema_version` is added to each file that a kit
  schema validates; `ksy` is left out; `radios` on fields and enums is left out; `countries` is left out of the
  normalisation file; each `formats` list keeps only the formats of the pack; `radios` in `version.json` names the
  FT-3185 only. A test compares each selected object with its source.
- The settings dictionary of the radio (`menu_ft3185.json`) is pack data and is embedded as it is.
- `jayt-core` is a dev-dependency of the pack for the parity test only.
- A later per-radio split of `spec/dictionary` is a separate decision.

## Consequences

- The pack's format duplicates `jayt-core`'s FT-3185 logic until the switchover; the parity test over `conformance/`
  keeps both equal, and the differences caused by the kit are recorded as kit findings (R26).
- A change in the shared dictionaries rebuilds the pack.
- A new format of a radio changes one constant and its code; the selection follows from the constant.
