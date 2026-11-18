# jayt

**Status:** draft v1 · **Owner:** repo owner · **Updated:** 2026-11-07
**Verdict:** nothing built yet. M0 (the spec) is the first deliverable and the gate for everything else.

## Summary

A **machine-readable specification** of the Yaesu FTX-1 and FT-3185 codeplug file formats
(the files the vendor programs ADMS-19 and RT Systems save, and the microSD files the FTX-1 writes itself) and of the USB protocols those
programs use to read and write the radios, plus the software built from it: a **Rust core**,
**Python** and **JavaScript** libraries, the **`jayt` CLI** (also a local **MCP server**), a
**desktop application** for Linux/macOS/Windows and a **web viewer** that later becomes a
**web tool over WebSerial**. Every implementation is checked against one shared conformance
corpus and a strict **check mode** refuses any file the spec does not fully explain.

The spec is written so that **others can build their own libraries from it** without this
code: Kaitai Struct for byte layouts, JSON dictionaries with JSON Schemas for everything a byte
layout cannot say (units, enums, menu items, protocol sequences, normalisation rules, safety
allowlists), and a generated, navigable HTML documentation with diagrams.

## Goals

- **G1** One authoritative, machine-readable spec in `spec/`: byte layouts, field semantics, menu dictionary, protocol, safety data. Every statement carries an evidence mark.
- **G2** A concise, generated, human-readable HTML documentation of the formats and protocols with diagrams, navigable by region, record and field.
- **G3** One Rust core that reads and writes every format losslessly, exports/imports a radio-centred JSON/YAML document, converts between formats and radios, and drives the radio protocols without owning any I/O.
- **G4** Python and JavaScript libraries that expose the same API and pass the same conformance suite, built as bindings of the core (no second implementation).
- **G5** `jayt`: a CLI with the full feature set, including a strict `check` mode and an MCP server mode that lets a local agent read, write and manipulate codeplug files, look up the dictionary, and read and (gated) write the radio.
- **G6** A desktop application (Tauri) and a web viewer sharing one front end; the web viewer grows into a WebSerial tool behind the same gates.
- **G7** Safety: the read path can only read; the write path only does what the vendor programs do, with backup, dry run, confirmation and read-back; nothing at run time can widen that.

## Non-goals

- Firmware update, reading or writing firmware, factory adjustment data.
- Radios other than the FTX-1 and the FT-3185 (the spec is structured so a third radio is an addition, not a redesign).
- Compatibility with any third-party codeplug format or programmer beyond the two vendor programs.
- Publishing to public registries, making the repository public, or any licence decision: the owner decides later. The build produces the packages; release targets are private until then.
- Documenting how the facts were found. This repository states what the formats and protocols *are*. Research notes, probe methodology and reverse-engineering tooling are out of scope and are not referenced.
- Screen layouts, display graphics and screenshots of the radio (may return later; owner decision 2026-11-07).

## Context

### The radios and the vendor programs

| Radio | Vendor program | File | Container | Radio image |
|---|---|---|---|---|
| FTX-1 | Yaesu ADMS-19 (Windows, .NET) | `.FTX-1` | .NET BinaryFormatter (MS-NRBF) stream holding one object with the image as a byte array, a model code, a size and a comments dictionary; the image sits verbatim at a fixed offset | 129,011 bytes (old layout) |
| FTX-1 | RT Systems FTX-1 Programmer (Java + native library, macOS/Windows) | `.FTX1` | raw struct dump: header, document records (channel/HOME/VFO), common block, DTMF, a "radio specific" settings copy, the embedded radio image; two layouts exist (old: 536,433 bytes; new: 559,460 bytes) distinguished by content | 129,011 / 129,024 bytes |
| FTX-1 | none: the radio itself (MEM LIST SAVE / MENU SAVE to its microSD card; LOAD reads them back) | `MemList/*.dat`, `Menu/*.dat` | 101,592 bytes: an ASCII banner naming the kind, a version and a CRC-32, then an obfuscated body: a short header and a copy of image regions (MEM LIST: the memory-channel blocks; MENU: the menu, text and function blocks). Read and written by `jayt` | the same 129,011-byte image, in part |
| FT-3185 | RT Systems FT-3185 Programmer | `.FT3185` | raw struct dump with the embedded image | 6,356 bytes; also seen bare and as the framed clone wire stream |

The FTX-1 image is a block map (management, adjust, model select, band stack, memory-channel info bitmaps, HOME, PMG, QMB, text messages, tuner, menu blocks, preset, function, scope, VFO, status, memory channels). Memory channels are 1,125 slots of an 89-byte record (999 normal, 100 PMS, 15 five-MHz, 1 emergency, 10 weather). The ADMS-19 file carries no menu settings (that program sets them live); the RT Systems file carries them in its settings copy and in the image. The FT-3185 image holds 200 channels, 20 PMS entries, HOME, VFO, PMG, a flat set-mode block and DTMF. The FTX-1 comes as Field and Optima (the Field head plus the SPA-1 amplifier); the image and the files are the same, and telling the two apart is a protocol matter (VE4) handled with the protocol spec.

### The protocols

- **FTX-1:** USB is a Silicon Labs dual CP210x bridge exposing two virtual COM ports; CAT-1 (Enhanced, default 38,400 bps) is the programming port. Commands are two ASCII letters plus fixed-width parameters ending in `;`. The vendor programs move the image with the undocumented block commands `A0R`/`A0W` (random tag byte, 3-byte address, 2-byte length, up to 1,024 data bytes, checksum, ACK) plus `A1`/`A2`/`ID`/`VE`, and set menu items with the documented `EX` command (P1/P2/P3 → P4). RT Systems additionally sends a fixed set of non-`EX` settings commands after a write. ADMS-19 sends a power/save command after a write.
- **FT-3185:** a clone-mode transfer over its cable: framed blocks with address, length and checksum, acknowledged per block.

Both protocols, their sequences, timings and the exact command/address sets are known and verified; the spec records them.

### Inputs available to the builder

- The vendor programs and the CAT reference manual, on the owner's machines, **outside the repository**.
- The owner's radios, for live checks with the owner present.
- A private reference implementation and real files (the **oracle**, see `AGENTS.md`), reachable only through a local, uncommitted brief. The oracle is consulted for facts and used as the source of truth in conformance; it is never referenced or copied.

## Requirements

| ID | Requirement | Acceptance criterion |
|---|---|---|
| R1 | **Byte-layout spec** in Kaitai Struct: `spec/ksy/ftx1_adms.ksy` (ADMS-19 `.FTX-1` container), `ftx1_image.ksy` (FTX-1 image, both layouts, every block, the 89-byte record, the info bitmaps), `ftx1_rt.ksy` (RT document), `ftx1_sd.ksy` (FTX-1 microSD MEM LIST and MENU files: banner and obfuscated body) with `ftx1_sd_body.ksy` (their decoded body; the key, checksum and banner template are data in `fields.json`, `codec`), `ft3185_image.ksy`, `ft3185_rt.ksy`, `ft3185_wire.ksy`, `cat_block_frame.ksy`. Every `seq`/`instances` entry has `doc` with an evidence mark and generic source. | `kaitai-struct-compiler` compiles every file to Python and JavaScript without error; the generated Python parser decodes every conformance fixture to the values in its expected JSON (`tools/spec_check.py --kaitai`). |
| R2 | **Field dictionary** `spec/dictionary/fields.json`: every field of every record and block: key, location (`ksy` id), type, unit, enum, range, applicability per radio, evidence. **Enums** `enums.json` (modes, tone modes, repeater shift, AGC, IPO, 50 CTCSS tones, 104 DCS codes, FT-3185 power/step, …) with the display text each vendor program uses. | JSON Schema validation passes; every `ksy` id is referenced exactly once; a data-free test checks uniqueness and that every enum referenced exists. |
| R3 | **Menu dictionary** `menu_ftx1.json` (every `EX` item: key `P1-P2-P3`, group/subgroup/item, parsed value spec `{type,min,max,step,unit}` or enum, digit count, storage encoding and offsets in the RT settings copy and the image, which program carries it, radio document key, evidence) including the non-`EX` function settings; `menu_ft3185.json` for the FT-3185 set-mode block. | Row count equals the CAT manual's menu chart (FTX-1) and the operating manual's set-mode list (FT-3185); schema passes; every item has a well-formed value spec; every document key is unique. |
| R4 | **Radio document schema** `spec/schema/radio.schema.json` (JSON Schema 2020-12): the radio-centred document every library exports/imports: `radio`, `layout`, `source`, `channels`, `pms`, `special`, `home`, `memory_info`, `band_stack`, `vfo`, `qmb`, `pmg`, `settings` (nested by menu group), `other`, `vendor.<program>` (program-only data, isolated), `unknown_hex`. Same keys and units for both radios where the concept is shared; a section a source lacks is absent, never empty. | Every conformance expected JSON validates; the schema documents each key with its unit and the dictionary key it comes from; TypeScript and Python types are generated from it, not hand-written. |
| R5 | **Protocol spec** `protocol_ftx1.json`, `protocol_ft3185.json`: link settings, frame layouts (by `ksy` reference), command table with `documented: true/false`, address map, the read, write and settings sequences as ordered steps with timing and error handling, **`read_allowlist`** and **`write_set`** (commands and address ranges), the deny list that never changes. | Schema passes; every command in the sequences is in the command table; the allowlists are the only place the code reads them from (grep test: no literal command strings in protocol code outside the fixtures). |
| R6 | **Undecoded and normalisation data**: `undecoded.json` (every known-unknown range per format with the byte values seen so far and the kind `zero`/`unknown`); `normalisation.json` (values a vendor program cannot represent and the nearest value it accepts; document ↔ radio conversion rules of the RT programs, including country/ARS tables). | Schema passes; `check` (R10) and `import` (R9) use these files; a test shows a normalisation case produces the documented nearest value with a note. |
| R7 | **Generated documentation**: `tools/spec_docs.py` renders `spec/` into a static HTML site: an index; per format a proportional, clickable **byte map** (SVG, coloured by region kind), the block table, per record a **packet diagram** (Mermaid `packet-beta`, bit-level diagrams for flag bytes) and field table, enums, the menu as a collapsible tree, protocol **sequence diagrams** and frame diagrams, a relationship page (file ↔ image ↔ document ↔ radio; FTX-1 ↔ FT-3185 shared fields). Sidebar navigation, anchors per region/record/field, cross-links between diagram, table, schema and menu, evidence badges, client-side search, light/dark; offline reading of the built site is preferred, not required, and an offline build is not required (Mermaid is a pinned build-time dependency fetched when building, never vendored; ADR 0012). Concise: tables and diagrams, not prose. | `tools/spec_docs.py` builds from the spec plus the pinned build-time dependencies; a test asserts every region, record, field and menu item has an anchor and every internal link resolves; the owner signs off on readability for one format page before the others are styled the same. |
| R8 | **Conformance corpus** `conformance/`: synthetic fixtures generated deterministically by `tools/make_fixtures.py`: every format and layout, every slot category, every field value class, comments (empty, long, non-ASCII), the container's variable parts, every menu encoding, normalisation cases, cross-radio cases; for each fixture the bytes, plain and lossless radio JSON, `info` facts; protocol fixtures (recorded request/answer frame sequences for read, write, settings) and **fake radios** that answer them; **check fixtures**: mutants of valid fixtures (bumped version string, non-zero byte in a zero region, out-of-range enum, extra trailing bytes, truncated file, inconsistent bitmaps) with expected findings. `MANIFEST.json` with sha256 per file. | Regenerating reproduces every file byte for byte; the manifest matches; the oracle agrees with every expected JSON (checked by the coordinator, result recorded as a pass/fail count in `conformance/README.md` without naming the oracle). |
| R9 | **Rust core** `crates/jayt-core`: content detection; parse/build for every format; the radio document (serde) with export (`lossless`, `all`) and import (`to`, `template`, `country`, `region`) following the merge rules in `spec/` (without a template an allowed format is built from the spec defaults, rule `template_free`); cross-radio conversion with a notes list; menu codec from the dictionary; sans-IO protocol state machines (`next_request`/`feed`) for read, write (backup → write → read-back → compare), settings and single-item get/set; the safety gates; capture decoding (jayt's own captures and transcripts → frames with gate verdicts; pcap/pcapng of foreign USB traffic deferred, owner decision 2026-11-08). Errors carry offset and region. No I/O, no async, no `unsafe`. | `cargo test --workspace` green incl. `tests/conformance.rs` over all of R8; `parse → build` and `export → import → build` byte-identical on all fixtures; the state machines reproduce the recorded frame sequences exactly; the gate tests of G7 pass. |
| R10 | **Strict check mode** (`jayt check`, `check_file` in every binding, MCP `file_check`): parse completely and report every deviation: `unknown-version` (container facts, version strings, ids, sizes not equal to known values), `structure` (tiling gaps, trailing or missing bytes, unparsable structure), `unknown-bytes` (non-zero bytes in a `zero` region or outside the known-undecoded ranges) — warnings `known-undecoded` for listed ranges, `value` (enum, range, band, character set, padding, bitmap consistency, document/image consistency), `round-trip` (rebuild differs; the message says this points at a spec gap). A radio document (not a file) with a `vendor.rtsystems` section and no recorded RadioCountry gets the warning `missing-country`. Text and `--json` output; `--strict` makes warnings errors; exit code 0 only with no error. `export`, `import` and `write` run it first and refuse on error (`--force` for export/import only, never write). | All check fixtures produce the expected codes and offsets in Rust, Python and JS; a fixture from a hypothetical newer program version (bumped version string + one new non-zero byte) is refused with both findings named. |
| R11 | **CLI** `crates/jayt-cli` → binary `jayt`: `detect`, `check`, `info`, `dump FILE REGION`, `diff OLD NEW` (named differences first, byte ranges for the rest), `export` (`--format json|yaml`, JSON by default; `import`, `convert` and `check` read JSON and YAML documents by content, never by file name), `import`, `convert` (cross-radio conversion with its notes), `ports`, `identify` (allowlisted identity reads only), `read` (allowlist only; the image goes to `-o FILE` or, when stdout is not a terminal, to stdout; the protocol opt-ins as flags), `write` (dry run default; `--live --backup-dir DIR` plus typed confirmation), `capture decode`, `mcp`; a global `--json` for machine-readable output; exit codes 0 ok, 1 errors or findings, 2 usage, 3 written but the read-back differs, 4 refused by a safety gate before anything was sent. Serial I/O via `crates/jayt-serial` (the `serialport` crate). | Every subcommand has an integration test against fixtures and the fake radios; `jayt write` without `--live` sends nothing; with `--live` and no `--backup-dir` it refuses. |
| R12 | **MCP server** `jayt mcp` (stdio; Rust MCP SDK): tool groups **files** (`file_detect`, `file_check`, `file_info`, `file_export`, `file_import`, `file_diff`, `file_dump`, `channels_get/set/delete`, `settings_get/set`, `convert`), **lookup** (`dict_lookup`, `dict_search`, `cat_describe`, `tones`, `spec_version`), **radio read** (`radio_list_ports`, `radio_identify`, `radio_read`, `radio_get_setting`, `radio_get_channel`), **radio write** (`radio_write_plan` → token, `radio_write` needs the token, `radio_set_setting`, `radio_set_channels`). Default `--read-only` registers no write tool; `--allow-write --backup-dir DIR` is the only way to get them; tool descriptions state their tier. `radio_set_channels` writes only the changed image blocks of the memory-channel and info regions with the vendor's block write (within `write_set`); per-channel CAT set commands are **not** used unless the owner widens `write_set`. An `--allow-operate` tier for live CAT set commands (frequency, mode, …) is reserved, off, and has no allowlist until the owner defines one; the deny list (`TX`, power-off, reset, firmware, VOX on) is fixed in the spec. | A stdio test lists the tools per flag, proves every write tool is refused without a plan token, without `--backup-dir`, with a model mismatch, or outside `write_set`, before any frame reaches the transport; file tools pass the conformance fixtures through the MCP transport. |
| R13 | **Python package** `jayt` (`crates/jayt-py`, PyO3 + maturin, abi3 wheels for Linux/macOS/Windows): the core API (detect, check, parse, build, document to/from dict/JSON/YAML, convert, protocol state machines) plus a thin pure-Python serial transport (`pyserial`, optional extra). | `pytest` runs the conformance harness over the wheel on all three OSes in CI; `python -c "import jayt"` works from a fresh wheel. |
| R14 | **JavaScript package** `jayt` on npm (`crates/jayt-wasm` via wasm-bindgen/wasm-pack + `packages/jayt-js`): same API, TypeScript types generated from `spec/schema/`, transports for WebSerial (browser) and `serialport` (Node, optional peer). ESM only. | `vitest` runs the conformance harness in Node and in a headless browser; the package has no runtime dependency beyond the wasm. |
| R15 | **Shared front end** `packages/ui`: open a file (detection by content, `check` findings shown first), channel grid for all slot categories, HOME/PMS/special, settings form **generated from the menu dictionary**, hex/region view coloured like the byte map with coverage legend, diff view, export/import, cross-radio conversion with its notes, all edits through the radio document. | Component tests; a fixture-driven end-to-end test opens every fixture, edits one channel and one setting, exports, and the core reports the expected document. |
| R16 | **Web viewer** `apps/web`: static site = `packages/ui` + wasm; no server; works from `file://` and GitHub Pages (private). | Builds reproducibly; the end-to-end test of R15 runs against the built site. |
| R17 | **Desktop app** `apps/desktop` (Tauri 2): `packages/ui` front end; Rust side = core + serial as Tauri commands with progress events (`list_ports`, `identify`, `read`, `write_plan`, `write`); native open/save; the write flow shows the dry-run plan and needs typed confirmation. | Builds on Linux (AppImage, deb), macOS (dmg), Windows (msi/nsis) in CI; a Tauri driver test runs the R15 flow; a live read with the owner equals a `jayt read` of the same state. |
| R18 | **Web tool** (`apps/web`, phase 2): WebSerial transport; read first, then write behind the same gates as R11/R17 (plan, confirmation, backup download before writing, read-back). Chromium-based browsers only; documented driver requirement per OS. | Fake-radio test through a WebSerial mock; live read with the owner equals `jayt read`. |
| R19 | **CI and releases** (GitHub Actions): workflows `ci.yml` (every PR: build, lint, unit tests, spec checks, fixture regeneration check, docs build + link check, ADR index check, oracle deny-list grep on Ubuntu, and the unit tier on Windows in parallel; push to `main`: Ubuntu only), `integration.yml` (the integration tier of R22: Ubuntu and Windows nightly and all three OSes weekly, each OS skipped when it already ran on the same commit; all three OSes on demand via `workflow_dispatch` and on PRs labelled `full-ci`; PRs to `main` get its Ubuntu leg once the integration tier holds tests beyond the unit tier), `docs.yml` (build the generated site; upload it as a workflow artifact, and publish it to the private GitHub Pages when the repository variable `PAGES_ENABLED` is set), `release.yml` (tag-driven: `jayt` binaries, wheels, npm tarball, Tauri bundles to **GitHub Releases** and **GitHub Packages**). **Every action, GitHub-owned ones included, is pinned to a full commit SHA with the version in a comment**; the repository allows only allowlisted actions; Dependabot keeps the pins current (grouped, monthly while private). Every job has a timeout. No public registry until the owner's go. | A tagged build produces every artefact; a CI job fails if any `uses:` of an action is not a 40-hex SHA; `docs/RELEASING.md` describes the flow; switching a registry is a one-line config change documented there. |
| R22 | **Test tiers and mandatory coverage.** Two tiers in every language: **unit** (fast, data-free, runs locally in seconds: `cargo test`, `pytest -m "not integration"`, `vitest`) and **integration** (`cargo test --features integration` / `pytest -m integration` / `vitest --project integration`, plus the end-to-end UI and Tauri tests; runs on demand with `tools/ci.sh --integration` and in CI per R19). **Mandatory coverage:** every file read/write path (detect, parse, build, export, import, convert, check, template merge, normalisation) and every radio-handling path (state machines, transports, gates, backup, read-back, MCP radio tools, Tauri commands, WebSerial) has unit tests **and** integration tests; the integration tier replays the full conformance corpus, all protocol fixtures against the fake radios (including error injection: NAK, timeout, short answer, wrong model, checksum error, disconnect mid-write), the CLI end to end, the MCP server over stdio, and the UI flows. Coverage is measured (`cargo llvm-cov`, `coverage.py`, vitest `--coverage`) with a hard floor of **90 % line coverage for the `format::*`, `protocol::*` and gate modules of `jayt-core` and 100 % of the allowlist/gate branches**; CI fails below the floor. | `tools/ci.sh` (unit) finishes in under 5 minutes on a laptop; `tools/ci.sh --integration` is green on all three OSes; the coverage report is a CI artefact and the floors are enforced by the job; a PR that adds a read/write or radio code path without tests in both tiers fails review (checklist in the PR template). |
| R20 | **Repository hygiene**: `AGENTS.md`, `README.md`, `.gitignore` (real-data extensions, vendor material, `.local/`), `docs/ARCHITECTURE.md`, `docs/SAFETY.md`, `conformance/README.md`, `spec/README.md`; the deny-list grep of `AGENTS.md` runs in CI with the list supplied as a CI secret, not a file. | `git status` after a full build shows nothing but intended files; `git log -p` grep for the deny list is empty; every test passes with no real data present. |
| R21 | **Decision records**: `docs/adr/` in MADR format with an index, one ADR per structural decision (see `AGENTS.md`), written before the dependent work, accepted by the owner; superseding instead of editing. The initial set covers the decisions already taken in this SPEC (Rust core + bindings, two-layer spec, sans-IO, safety tiers and MCP gating, partial block writes, Tauri, private releases, naming). | Index complete and checked in CI; every milestone's gate lists the ADRs it rests on; no accepted ADR is modified after acceptance (CI compares against the accepted hash). |

## Design

**Monorepo.** Cargo workspace + pnpm workspace, layout in `AGENTS.md`. The spec is the root of the dependency graph: `spec/` → `conformance/` → `jayt-core` → (`jayt-cli`, `jayt-py`, `jayt-wasm`) → (`jayt-js`, `ui`) → (`web`, `desktop`).

**Spec in two layers.** Kaitai Struct describes bytes (parse-only by design; writers are implemented in the core from the same layout). The JSON dictionaries describe meaning and behaviour. The JSON Schema of the radio document is the interchange contract. Everything else (code tables, UI forms, docs) is derived.

**One core, sans-IO.** The Rust core never opens a port: protocol logic is a state machine that yields the next request and consumes answers; transports (serialport, WebSerial, node-serialport, pyserial, fake radio) are thin and live outside. This is why one implementation serves CLI, Python, Node, browser and Tauri.

**Radio document.** Radio first: top-level sections are the radio's memories and menu with the radio's names and units; program-only data is isolated under `vendor.<program>`; deleting `vendor` leaves a complete radio description; `unknown_hex` keeps undecoded bytes; `lossless` adds what a byte-identical rebuild needs. Import without a matching `vendor` section uses a template file supplied by the user at run time (never stored); values a program cannot represent are normalised with a note per `normalisation.json`.

**Safety as data.** `read_allowlist`, `write_set` and the deny list are spec data; code reads them, tests prove nothing else gets through, and no runtime input can extend them. The MCP server's write tier exists only when started with `--allow-write --backup-dir`; the operate tier is reserved and empty.

**Check mode** is the gate for unknown program versions: every container fact, version string, region, enum and bitmap must match the spec; everything unexplained is an error with an offset.

**Docs are generated.** `tools/spec_docs.py` is the only source of the format documentation; hand-written docs cover architecture, safety, decisions and releasing.

**Stack.** Rust stable (`serde`, `serde_json`, `saphyr-parser` for YAML, `thiserror`, `bitflags`, `clap`, `serialport`, `pcap-parser`, Rust MCP SDK `rmcp`, `pyo3`/`maturin`, `wasm-bindgen`/`wasm-pack`); TypeScript + Vite + Svelte (owner's choice; React acceptable) + vitest; Tauri 2; Python via uv; Mermaid (pinned) for diagrams, SVG generated by the doc tool for byte maps.

## Constraints

- Private repository in the owner's GitHub organisation; releases to GitHub Releases / GitHub Packages only; no public registry, no public repository, no licence decision in scope.
- **No file in this repository may reference the oracle, the owner's research material or probe identifiers, by name, path or quotation.** Facts are restated in this repository's own words with a generic evidence source. Enforced by review and the CI deny-list grep (R20).
- No real codeplug data, vendor software, manuals or decompiled material in the repository; conformance data is synthetic.
- Radio safety rules of `AGENTS.md` (G7) are hard; every allowlist change and every live session needs the owner's go in the session.
- Python tooling via uv only; new Rust or JS dependencies beyond the stack above go back to the owner.
- Work is carried out by subagents (`AGENTS.md`).

## Glossary

- **Codeplug**: the radio's complete programmable state: memories, HOME/VFO, menu, other blocks.
- **Image**: the byte block the radio transfers; the vendor files embed it.
- **Document (RT)**: the RT Systems program's own channel records, converted to and from the image.
- **Radio document**: this project's JSON/YAML representation (R4).
- **Region / kind**: a byte range of a file, one of `structure`, `decoded`, `unused`, `zero`, `unknown`.
- **Lossless**: an export that allows a byte-identical rebuild.
- **Template**: a user-supplied vendor file (or factory image) that provides the vendor-only parts on import.
- **Oracle**: the owner's private reference implementation and real files; source of truth, never referenced.
- **Fixture**: a synthetic file or frame sequence in `conformance/` with its expected results.
- **Tier**: read / write / operate — what a tool is allowed to send to a radio.

## Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| The spec drifts from the oracle while being restated | medium | wrong parsers in every language | R8: the oracle must agree with every expected JSON before M0 closes; the coordinator cross-checks each dictionary file. |
| Kaitai cannot express a layout detail (layout-dependent offsets, derived addresses) | medium | `.ksy` incomplete | Use `instances`, parameters and `switch-on`; where impossible, state the rule in the dictionary and mark the `.ksy` field `doc: see dictionary`. The core implements the dictionary rule. |
| Writer frames differ from the vendor's in a detail the fixtures do not cover | low–medium | radio state damaged | Writer stays dry-run-only until frame-identical on all protocol fixtures and a live unchanged-backup write reads back identical with the owner present. |
| A newer vendor version changes the format | medium | silent misparse | R10 refuses on any unexplained byte or version string; `undecoded.json` is the only tolerance. |
| wasm/PyO3 build complexity on three OSes | medium | release friction | CI matrix from day one (R19); abi3 wheels; wasm built once per release. |
| WebSerial/CP210x driver issues on Windows | medium | web tool unusable for some | Documented requirement; the desktop app is the fallback. |
| The ADMS-19 licence's reverse-engineering clause | — | publication | Out of scope here (private repo); the owner decides later. |

## Assumptions

- **A1** The oracle is complete for both radios' formats and protocols; where it is silent, the spec marks the item [?] and the core keeps the bytes raw.
- **A2** Both FTX-1 programs and the FT-3185 program are available to the owner for round-trip checks of generated files (open without a message, re-save equal).
- **A3** Name: **`jayt`** — "just a Yaesu tool" (the README's first line expands it). Checked 2026-11-06: `jayt` is free on crates.io, npm and PyPI and no tool of that name exists on GitHub. Packages: crates `jayt-core`, `jayt-serial`, `jayt-cli` (binary `jayt`), `jayt-py`, `jayt-wasm`; Python `jayt`; npm `jayt` (library) and `@jayt/ui` (front end); repository `jayt` in the owner's GitHub organisation. Recorded in the naming ADR.
- **A4** Front end framework: Svelte unless the owner says React.

## Open questions

- **Q1** ~~Names~~ decided: `jayt` (A3).
- **Q2** ~~Should `radio_set_channels` be allowed to use per-channel CAT set commands (would widen `write_set`), or stay with partial image block writes (default)?~~ Owner decision 2026-11-18: allowed in principle. Nothing changes yet: the deny entry D3 (`M[WTR].*`) and `write_set` stay as they are, and `radio_set_channels` keeps the block writes, until the parameter layout of `MW`/`MT` is verified from the CAT manual and checked in a live session with the owner. That later change widens `write_set` and narrows D3 in one reviewed PR.
- **Q3** Is the operate tier wanted at all, and with which allowlist?
- **Q4** Svelte or React.

## Plan

- **M0 Spec** (R1–R8, R20, R21, R19/R22 skeleton): the initial ADRs; `spec/` complete for both radios, generated docs (R7) signed off on one page, conformance corpus generated and agreed with the oracle, the four workflows with SHA-pinned actions and the unit/integration split in place from the first commit. *Gate:* nothing else starts before the spec sections it needs exist.
- **M1 Core, files** (R9 file parts, R10, R11 file subcommands): detection, parse/build, document export/import, convert, check; conformance green.
- **M2 Core, protocols** (R9 protocol parts, R11 `read`/`write`/`capture`, R12 read-only MCP): state machines frame-identical on the protocol fixtures; live read with the owner equals the owner's existing read; MCP files/lookup/read tools.
- **M3 Bindings** (R13, R14): Python wheels and the npm package pass the same harness in CI on three OSes.
- **M4 UI** (R15, R16, R17): shared front end, web viewer, desktop app; live read in the desktop app.
- **M5 Writes** (R11 `--live`, R12 write tier, R17 write flow): after the live unchanged-backup write succeeds with the owner; then one edited value; then `radio_set_channels`.
- **M6 Web tool** (R18) and **release automation** (R19).

## Build handoff

- **First slice (M0):** `spec/README.md` with the evidence and source conventions; `ftx1_image.ksy` with the 89-byte channel record and the info bitmaps; `fields.json`, `enums.json` for those; `radio.schema.json` for `channels`; `tools/spec_check.py`; `tools/make_fixtures.py` producing the first ADMS-19 fixtures; `tools/spec_docs.py` rendering one format page with the byte map and the record packet diagram. The owner reviews that page before the rest.
- **Builder may decide alone:** module, file and crate layout inside the structure above; the dictionary JSON shapes (within the acceptance criteria); the order of work inside a milestone; how work is split across subagents; UI component structure; CI details.
- **Must come back to the owner:** any new dependency beyond the stack above; any change to `read_allowlist`, `write_set` or the deny list; any live session against a radio; committing or pushing; anything that would publish outside the private repository; changes to scope, non-goals or the no-reference constraint; a format fact that contradicts the oracle; the four open questions.

## Verification

- G1: `tools/spec_check.py` passes; the oracle agrees with all expected JSON (R8); every spec statement has an evidence mark.
- G2: the docs build (offline reading preferred), every link resolves, the owner signs off on readability.
- G3/G4: the conformance harness is green in Rust, Python and JavaScript on three OSes; byte-identical round trips on every fixture and on the owner's real files (run locally, results reported as counts only).
- G5: `jayt check` refuses every check fixture with the expected findings; `jayt mcp` tool-gating tests pass.
- G6: the end-to-end UI test runs on the web build (Playwright) and in the desktop app (WebDriver, scripted radio) on all three OSes.
- G7: allowlist and gate tests pass in every implementation; live checks happen only with the owner present and are recorded in `docs/SAFETY.md` as dates and outcomes.
- R21: every structural decision has an accepted ADR before its code is merged.
- R22: both test tiers green on three OSes; coverage floors met; every action SHA-pinned (CI job).
- The owner signs off on each milestone.
