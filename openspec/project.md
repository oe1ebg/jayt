# jayt

**Status:** v2 · **Owner:** repo owner · **Updated:** 2026-11-29
**Verdict:** M0 to M6 are built on jayt's own code. v2 adds the change to the rigpack kit (G8, R23 to R27, milestones P0 and S1 to S3): ready to build P0 and S1. Functions, interfaces and safety rules do not change.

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

**Built on rigpack (v2).** jayt started with its own radio-neutral code. That code seeded **rigpack**, the
radio-neutral kit that a second product will use, too. jayt now becomes a rigpack **product**: the kit supplies
the radio-neutral layers, and jayt holds the Yaesu facts (`spec/`), the Yaesu packs, the product crates and the
apps. What jayt does, and every interface a user or a program sees, stays the same.

## Goals

- **G1** One authoritative, machine-readable spec in `spec/`: byte layouts, field semantics, menu dictionary, protocol, safety data. Every statement carries an evidence mark.
- **G2** A concise, generated, human-readable HTML documentation of the formats and protocols with diagrams, navigable by region, record and field.
- **G3** One Rust core that reads and writes every format losslessly, exports/imports a radio-centred JSON/YAML document, converts between formats and radios, and drives the radio protocols without owning any I/O.
- **G4** Python and JavaScript libraries that expose the same API and pass the same conformance suite, built as bindings of the core (no second implementation).
- **G5** `jayt`: a CLI with the full feature set, including a strict `check` mode and an MCP server mode that lets a local agent read, write and manipulate codeplug files, look up the dictionary, and read and (gated) write the radio.
- **G6** A desktop application (Tauri) and a web viewer sharing one front end; the web viewer grows into a WebSerial tool behind the same gates.
- **G7** Safety: the read path can only read; the write path only does what the vendor programs do, with backup, dry run, confirmation and read-back; nothing at run time can widen that.

- **G8** jayt is a rigpack product. Every radio-neutral layer (field codec, lossless documents, check framework, protocol machines, gate mechanism, transports, driver, CLI and MCP shells, binding helpers, JS API, UI shell) comes from the kit at one pinned version. jayt holds no second copy of kit code. A kit defect is reported to the kit and fixed there.

## Non-goals

- Firmware update, reading or writing firmware, factory adjustment data.
- Radios other than the FTX-1 and the FT-3185 (the spec is structured so a third radio is an addition, not a redesign).
- Compatibility with any third-party codeplug format or programmer beyond the two vendor programs.
- Publishing to public registries (crates.io, PyPI, npmjs): the owner decides later. The build produces the packages; releases go to GitHub Releases and GitHub Packages (ADR 0022).
- Documenting how the facts were found. This repository states what the formats and protocols *are*. Research notes, probe methodology and reverse-engineering tooling are out of scope and are not referenced.
- A change of behaviour in the switchover to rigpack: no new function, no changed output shape, exit code, tool name or gate rule. A difference that the kit forces goes back to the owner.
- Fixing, patching or copying kit code inside jayt (R26). Changes to the rigpack repository are made there, not by jayt work.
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

### rigpack

- **rigpack** (repository `rigpack` in the owner's GitHub organisation, public since 2026-11-29, a sibling checkout `../rigpack` on the owner's machine) is a radio-neutral library and shell kit. A product adds a radio family as a **pack**: the radio's spec data, embedded at compile time, plus its radio-specific Rust code. The kit never loads a spec at run time, so jayt's rule that nothing at run time can widen a gate holds.
- **Kit crates and packages:** `rigpack-spec`, `rigpack-codec` (codec layer), `rigpack-proto`, `rigpack-io` (comms layer), `rigpack-cli` (CLI and MCP shell, a library), `rigpack-py`, `rigpack-wasm` (binding helpers), `rigpack-conformance` (shared test runner), `packages/rigpack-js`, `packages/rigpack-ui` (Svelte UI shell). Its synthetic packs `toyclone` and `toypacket` and its test product `products/testkit` show how a product is built. Its `docs/PACKS.md` is the guide for writing a pack. The kit owns the radio-neutral JSON Schemas; a product's dictionaries validate against them.
- **What the kit does not supply:** Yaesu facts, the Kaitai layouts, the generated format documentation, the conformance fixtures of the Yaesu formats, the web app and the Tauri desktop app. These stay in jayt.
- **State on 2026-11-29:** the kit's codec, comms, shell and UI layers are built and seeded from jayt (codec at jayt `645c729`, comms at `ab883f2`, shells at `a781aa1`), with the drift up to jayt `a781aa1` recorded as none. jayt's codec paths are frozen (ADR 0019); the comms and shell freezes are not installed yet. The kit is released as `v0.1.0` (signed tag, commit `fd0c1b7`). Its JS packages are unpublished, and the kit leaves open how a product in another repository builds them (Q6).
- **Switchover:** the kit's `docs/SWITCHOVER.md` lists jayt's frozen paths per layer and three switch steps: S1 codec, S2 comms, S3 shells. The owner gave the go for all three, in this order, on 2026-11-29.

### Inputs available to the builder

- The vendor programs and the CAT reference manual, on the owner's machines, **outside the repository**.
- The owner's radios, for live checks with the owner present.
- The rigpack sources at the pinned commit: through the Cargo and pnpm dependencies, and in a factory run through a seed of the kit's documents (`docs/PACKS.md`, `docs/SWITCHOVER.md`, `docs/SEED.md`, `docs/ARCHITECTURE.md`).
- A private reference implementation and real files (the **oracle**, see `AGENTS.md`), reachable only through a local, uncommitted brief. The oracle is consulted for facts and used as the source of truth in conformance; it is never referenced or copied.

## Requirements

The requirements R1 to R27 live in OpenSpec: one capability per requirement in `openspec/specs/<capability>/spec.md`, with the rule IDs `R<n>.<m>`. `R<n>` is the old requirement number and is never renumbered. The text of a rule keeps the wording of the old table row, and its acceptance criterion is the scenarios and the `Tests:` line. In this repository "spec" means the radio spec in `spec/`; these files are called "the requirements" (ADR 0023). The archived change `openspec/changes/archive/2026-12-31-baseline/` maps every sentence of the old rows to its rule.

R1 to R22 describe what jayt does; they stay in force. Where they name a crate or a path (`crates/jayt-core`, `crates/jayt-serial`, ...), read it as "the code that does this": after a layer's switchover (R25) that code is the kit plus the Yaesu packs, and `docs/ARCHITECTURE.md` gives the current location. R23 to R27 are new in v2.

| ID | Capability | Rules |
|---|---|---|
| R1 | `byte-layout-spec` | 4 |
| R2 | `field-dictionary` | 3 |
| R3 | `menu-dictionary` | 3 |
| R4 | `radio-document-schema` | 4 |
| R5 | `protocol-spec` | 3 |
| R6 | `undecoded-normalisation-data` | 3 |
| R7 | `generated-documentation` | 5 |
| R8 | `conformance-corpus` | 5 |
| R9 | `rust-core` | 8 |
| R10 | `check-mode` | 6 |
| R11 | `cli` | 6 |
| R12 | `mcp-server` | 7 |
| R13 | `python-package` | 4 |
| R14 | `javascript-package` | 4 |
| R15 | `shared-front-end` | 4 |
| R16 | `web-viewer` | 2 |
| R17 | `desktop-app` | 4 |
| R18 | `web-tool` | 3 |
| R19 | `ci-and-releases` | 6 |
| R20 | `repository-hygiene` | 5 |
| R21 | `decision-records` | 3 |
| R22 | `test-tiers-coverage` | 5 |
| R23 | `kit-dependency` | 3 |
| R24 | `yaesu-packs` | 4 |
| R25 | `switchover-per-layer` | 5 |
| R26 | `kit-defects` | 4 |
| R27 | `factory-workplan` | 2 |

## Design

**Monorepo.** Cargo workspace + pnpm workspace, layout in `AGENTS.md`. The spec is the root of the dependency graph. Until the switchover: `spec/` → `conformance/` → `jayt-core` → (`jayt-cli`, `jayt-py`, `jayt-wasm`) → (`jayt-js`, `ui`) → (`web`, `desktop`). After S3: (`spec/`, rigpack at the pin) → Yaesu packs → product crates (CLI with MCP, Python, wasm, desktop) → (JS package, apps).

**A rigpack product.** The kit holds the mechanisms; the packs hold the Yaesu facts and rules; the product crates hold one static list of packs, the binary and package names, and what only jayt has (Kaitai check, format documentation, Tauri and web apps). The seam is the kit's pack interface. Safety is split the same way: the kit enforces the gate, the backup, the read-back and the plan tokens; the packs supply the allowlists as embedded spec data. The switchover moves the mechanism, never the rules.

**Spec in two layers.** Kaitai Struct describes bytes (parse-only by design; writers are implemented in the core from the same layout). The JSON dictionaries describe meaning and behaviour. The JSON Schema of the radio document is the interchange contract. Everything else (code tables, UI forms, docs) is derived.

**One core, sans-IO.** The Rust core never opens a port: protocol logic is a state machine that yields the next request and consumes answers; transports (serialport, WebSerial, node-serialport, pyserial, fake radio) are thin and live outside. This is why one implementation serves CLI, Python, Node, browser and Tauri.

**Radio document.** Radio first: top-level sections are the radio's memories and menu with the radio's names and units; program-only data is isolated under `vendor.<program>`; deleting `vendor` leaves a complete radio description; `unknown_hex` keeps undecoded bytes; `lossless` adds what a byte-identical rebuild needs. Import without a matching `vendor` section uses a template file supplied by the user at run time (never stored); values a program cannot represent are normalised with a note per `normalisation.json`.

**Safety as data.** `read_allowlist`, `write_set` and the deny list are spec data; code reads them, tests prove nothing else gets through, and no runtime input can extend them. The MCP server's write tier exists only when started with `--allow-write --backup-dir`; the operate tier is reserved and empty.

**Check mode** is the gate for unknown program versions: every container fact, version string, region, enum and bitmap must match the spec; everything unexplained is an error with an offset.

**Docs are generated.** `tools/spec_docs.py` is the only source of the format documentation; hand-written docs cover architecture, safety, decisions and releasing.

**Stack.** Rust stable (`serde`, `serde_json`, `saphyr-parser` for YAML, `thiserror`, `bitflags`, `clap`, `serialport`, `pcap-parser`, Rust MCP SDK `rmcp`, `pyo3`/`maturin`, `wasm-bindgen`/`wasm-pack`); TypeScript + Vite + Svelte (owner's choice; React acceptable) + vitest; Tauri 2; Python via uv; Mermaid (pinned) for diagrams, SVG generated by the doc tool for byte maps.

## Constraints

- Repository in the owner's GitHub organisation, MIT licence (ADR 0022); releases to GitHub Releases / GitHub Packages only; no public registry.
- **No file in this repository may reference the oracle, the owner's research material or probe identifiers, by name, path or quotation.** Facts are restated in this repository's own words with a generic evidence source. Enforced by review and the CI deny-list grep (R20).
- No real codeplug data, vendor software, manuals or decompiled material in the repository; conformance data is synthetic.
- Radio safety rules of `AGENTS.md` (G7) are hard; every allowlist change and every live session needs the owner's go in the session.
- Python tooling via uv only; new Rust or JS dependencies beyond the stack above go back to the owner.
- Work is carried out by subagents (`AGENTS.md`); the rigpack work of v2 by the `radio-cps-factory` workflow (R27).
- rigpack is used only at the pinned commit (R23). jayt work changes nothing in the rigpack repository; it reports (R26).
- A switchover changes no safety behaviour. Any difference in a gate decision, a frame, a refusal or a backup step between jayt's copy and the kit stops the work and goes to the owner.
- Text written for the kit (issues on rigpack) holds no Yaesu fact that jayt's data policy forbids and nothing from the oracle; reproductions use the kit's synthetic packs.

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
- **Kit**: rigpack, the radio-neutral library and shells.
- **Pack**: a radio family's spec data and radio-specific code, linked into a product at compile time.
- **Product**: an application repository built on the kit; jayt is one.
- **Pin**: the one rigpack commit jayt builds against (`tools/kit_pin.json`).
- **Layer**: codec, comms or shells; the unit of seed, freeze and switchover.
- **Frozen path**: a jayt file whose radio-neutral code the kit has seeded; it changes only with a `Kit-Port:` trailer until its layer's switchover deletes it.
- **Switchover**: the change of one layer from jayt's copy to the kit's (S1, S2, S3).
- **Kit finding**: a defect or gap of the kit found by jayt work, reported as a rigpack issue (R26).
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
| The kit behaves differently from jayt's copy in a detail (it was generalised after the seed) | medium | changed output, or a changed gate decision | R25: parity test over the whole corpus before a layer's copy is deleted; conformance files and expected outputs must not change; safety differences stop the work. |
| A kit finding blocks a slice for long (R26 forbids workarounds) | medium | the workplan stalls | Slices are small and stacked; the finding is filed the same day with a synthetic reproduction; work continues on slices that do not need the fix. |
| The pin lags the kit while the kit moves fast | medium | fixes arrive late, large pin jumps | A pin change is its own small PR with the full suite; pin to kit tags once they exist. |

## Assumptions

- **A1** The oracle is complete for both radios' formats and protocols; where it is silent, the spec marks the item [?] and the core keeps the bytes raw.
- **A2** Both FTX-1 programs and the FT-3185 program are available to the owner for round-trip checks of generated files (open without a message, re-save equal).
- **A3** Name: **`jayt`** — "just a Yaesu tool" (the README's first line expands it). Checked 2026-11-06: `jayt` is free on crates.io, npm and PyPI and no tool of that name exists on GitHub. Packages: crates `jayt-core`, `jayt-serial`, `jayt-cli` (binary `jayt`), `jayt-py`, `jayt-wasm`; Python `jayt`; npm `jayt` (library) and `@jayt/ui` (front end); repository `jayt` in the owner's GitHub organisation. Recorded in the naming ADR.
- **A4** Front end framework: Svelte unless the owner says React.
- **A5** The kit at the pin covers everything jayt's radio-neutral code does (the kit records no drift up to jayt `a781aa1` and marks its capability rows covered). Where it does not, that is a kit finding (R26), not a reason to keep jayt's copy.
- **A6** The crate and package names a user sees do not change: binary `jayt`, Python `jayt`, npm `jayt`. Internal crate names and the number of pack crates are the builder's choice (ADR).
- **A7** jayt's conformance corpus and `tools/make_fixtures.py` stay in jayt and stay the acceptance test. The kit's `rigpack-conformance` runner may replace jayt's harness code, not its data.
- **A8** `rigpack` is a registered Archon project on the factory machine, so it can be a seed source.

## Open questions

- **Q1** ~~Names~~ decided: `jayt` (A3).
- **Q2** ~~Should `radio_set_channels` be allowed to use per-channel CAT set commands (would widen `write_set`), or stay with partial image block writes (default)?~~ Owner decision 2026-11-18: allowed in principle. Nothing changes yet: the deny entry D3 (`M[WTR].*`) and `write_set` stay as they are, and `radio_set_channels` keeps the block writes, until the parameter layout of `MW`/`MT` is verified from the CAT manual and checked in a live session with the owner. That later change widens `write_set` and narrows D3 in one reviewed PR.
- **Q3** Is the operate tier wanted at all, and with which allowlist?
- **Q4** Svelte or React.
- **Q5** ~~How do the factory sandbox and GitHub CI fetch the private rigpack repository?~~ Closed (owner, 2026-11-29): rigpack is public, so Cargo and pnpm fetch it over HTTPS with no credential, in the factory, in CI and locally.
- **Q6** How does a product in another repository build and use the kit's JS packages (`rigpack-js` runs its wasm build on a product crate; `rigpack-ui` exports Svelte sources; both are private and unpublished)? A kit finding (R26), filed on 2026-11-29 as rigpack#164. Blocks the JS part of S3 only.
- **Q7** ~~The kit has no tag.~~ Closed (owner, 2026-11-29): rigpack `v0.1.0`, a signed tag on commit `fd0c1b7fb500a681418197062837d359c7dc9586`. jayt pins that commit (R23).

## Plan

- **M0 Spec** (R1–R8, R20, R21, R19/R22 skeleton): the initial ADRs; `spec/` complete for both radios, generated docs (R7) signed off on one page, conformance corpus generated and agreed with the oracle, the four workflows with SHA-pinned actions and the unit/integration split in place from the first commit. *Gate:* nothing else starts before the spec sections it needs exist.
- **M1 Core, files** (R9 file parts, R10, R11 file subcommands): detection, parse/build, document export/import, convert, check; conformance green.
- **M2 Core, protocols** (R9 protocol parts, R11 `read`/`write`/`capture`, R12 read-only MCP): state machines frame-identical on the protocol fixtures; live read with the owner equals the owner's existing read; MCP files/lookup/read tools.
- **M3 Bindings** (R13, R14): Python wheels and the npm package pass the same harness in CI on three OSes.
- **M4 UI** (R15, R16, R17): shared front end, web viewer, desktop app; live read in the desktop app.
- **M5 Writes** (R11 `--live`, R12 write tier, R17 write flow): after the live unchanged-backup write succeeds with the owner; then one edited value; then `radio_set_channels`.
- **M6 Web tool** (R18) and **release automation** (R19).

M0 to M6 are done (see `openspec/notes.md` and `docs/SAFETY.md`). v2 adds:

- **P0 Preparation** (R23, R26, R27): the ADR "jayt is a rigpack product" (dependency form, pin, kit findings); the comms and shell freeze entries in `tools/kit_frozen_paths.json` (owner's go 2026-11-29); `AGENTS.md` and `docs/ARCHITECTURE.md` say how jayt uses the kit; by the owner: `seed_sources` in the factory policy. *Gate:* a comms or shell path cannot change without a `Kit-Port:` trailer; the ADR is accepted.
- **S1 Codec** (R23, R24, R25): the kit dependency and the pin check; the Yaesu packs with the embedded spec and the kit schemas; the formats, field types, check rules, normalisation, conversion and defaults of both radios through the kit; parity over the corpus; then jayt's codec copy is deleted. *Gate:* R25 for the codec layer.
- **S2 Comms** (R24, R25, R27): protocol dictionaries, gate refinements and driver pack in the packs; state machines, gate, transports, backup and read-back from the kit; the policy's protected and safety paths moved first; a live read per radio with the owner. *Gate:* R25 for the comms layer, with its additions.
- **S3 Shells** (R24, R25): CLI and MCP on `rigpack-cli`; Python and wasm on the kit's binding helpers; the JS package and the UI on `rigpack-js` and `rigpack-ui` (after Q6); the desktop and web apps on top; `tools/kit_frozen_paths.json`, `tools/check_kit_port.py` and the `Kit-Port:` hook removed, ADR 0019 superseded. *Gate:* R25 for the shells; no frozen path is left.

Open items of v1 (Q2 per-channel CAT set, Q3 operate tier) are not part of v2 and wait until S3 is merged.

## Build handoff

- **First slice (M0):** `spec/README.md` with the evidence and source conventions; `ftx1_image.ksy` with the 89-byte channel record and the info bitmaps; `fields.json`, `enums.json` for those; `radio.schema.json` for `channels`; `tools/spec_check.py`; `tools/make_fixtures.py` producing the first ADMS-19 fixtures; `tools/spec_docs.py` rendering one format page with the byte map and the record packet diagram. The owner reviews that page before the rest.
- **First slice (v2):** P0, then the first S1 slice: the kit dependency with the pin check and the FT-3185 pack (the smaller radio: image, RT document, wire stream) parsing and rebuilding every FT-3185 fixture through the kit, beside jayt's unchanged code, with a parity test. It proves the dependency, the pack interface and the kit schemas on real jayt data before the FTX-1 follows.
- **Builder may decide alone (v2):** the number and names of the pack and product crates (with an ADR); the order of work inside a layer; how the parity tests are built; which kit crate features to enable; the wording of a kit finding.
- **Must come back to the owner (v2):** every pin change that is not a plain move to a newer kit commit on `main` or to a tag; any difference between jayt's copy and the kit in output, frames, gate decisions or refusals; any change to the factory policy, `.github/**` or the allowlist data; each layer's merge; every live radio session; any workaround for a kit finding; anything in the rigpack repository.
- **Builder may decide alone:** module, file and crate layout inside the structure above; the dictionary JSON shapes (within the acceptance criteria); the order of work inside a milestone; how work is split across subagents; UI component structure; CI details.
- **Must come back to the owner:** any new dependency beyond the stack above; any change to `read_allowlist`, `write_set` or the deny list; any live session against a radio; committing or pushing; anything that would publish outside the repository; changes to scope, non-goals or the no-reference constraint; a format fact that contradicts the oracle; the four open questions.

## Verification

- G1: `tools/spec_check.py` passes; the oracle agrees with all expected JSON (R8); every spec statement has an evidence mark.
- G2: the docs build (offline reading preferred), every link resolves, the owner signs off on readability.
- G3/G4: the conformance harness is green in Rust, Python and JavaScript on three OSes; byte-identical round trips on every fixture and on the owner's real files (run locally, results reported as counts only).
- G5: `jayt check` refuses every check fixture with the expected findings; `jayt mcp` tool-gating tests pass.
- G6: the end-to-end UI test runs on the web build (Playwright) and in the desktop app (WebDriver, scripted radio) on all three OSes.
- G7: allowlist and gate tests pass in every implementation; live checks happen only with the owner present and are recorded in `docs/SAFETY.md` as dates and outcomes.
- R21: every structural decision has an accepted ADR before its code is merged.
- R22: both test tiers green on three OSes; coverage floors met; every action SHA-pinned (CI job).
- G8 / R23 to R27: the pin check, `cargo deny`, the parity tests and the unchanged conformance corpus (R25); after S3, `tools/kit_frozen_paths.json` is gone and no radio-neutral module of the kit exists a second time in jayt; every kit finding has a rigpack issue.
- The owner signs off on each milestone.
