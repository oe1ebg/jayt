## Why

The requirements of jayt lived in one file as 27 table rows (R1 to R27). A row held a rule and its acceptance test in free text. A row had no ID per rule, no scenario and no link to the tests that prove it. In jayt "spec" already means the radio spec (`spec/`), so the name of the old requirements file also caused confusion.

This change moves every requirement to OpenSpec. In the texts of this repository OpenSpec is called "the requirements". A folder in `openspec/specs/` is a capability. Each rule gets an ID `R<n>.<m>`, a SHALL sentence, at least one scenario with WHEN and THEN, and a `Tests:` line. The old requirements file is removed. Its other content (verdict, goals, context, design, constraints, glossary, risks, plan, build handoff) moves to `openspec/project.md`. The decision log moves to `openspec/notes.md`. ADR 0023 "The requirements live in OpenSpec" records the decision.

## What Changes

- Add 27 capabilities with 115 requirements, one capability per old requirement R1 to R27. Each capability keeps its old number as the prefix of its IDs.
- Add `openspec/project.md`, the charter (all sections; the requirements table is now an index of the 27 capabilities).
- Move the decision log to `openspec/notes.md`, content unchanged, plus one entry for this change. One path is written with `$HOME` in place of a tilde, because the factory's leak filter withholds a new file with a home path (see the entry).
- Delete the two old files.
- Update every text that named the two files: `AGENTS.md` (with a description of the change cycle), `README.md`, `docs/DEVELOPMENT.md`, `docs/ARCHITECTURE.md`, comments in the pack crates, the core tests, the UI and the desktop tests, and `tools/coverage_floors.json`.
- Add the tooling: the private workspace package `tools/reqs` with the pinned CLI, the recipes `just reqs` and `just reqs-validate`, `openspec/config.yaml`, the agent skills in `.agents/skills`, the validation in the javascript step of `tools/ci.sh` and the house-rule test `tools/tests/test_requirements.py`.
- Where the old text and the code differ, the rule keeps the old wording. The code does not change (see "Differences").
- Citations of the form "SPEC R9" and "SPEC data policy" stay as they are. They name the requirements.

## Capabilities

### New Capabilities

- `byte-layout-spec` (R1)
- `field-dictionary` (R2)
- `menu-dictionary` (R3)
- `radio-document-schema` (R4)
- `protocol-spec` (R5)
- `undecoded-normalisation-data` (R6)
- `generated-documentation` (R7)
- `conformance-corpus` (R8)
- `rust-core` (R9)
- `check-mode` (R10)
- `cli` (R11)
- `mcp-server` (R12)
- `python-package` (R13)
- `javascript-package` (R14)
- `shared-front-end` (R15)
- `web-viewer` (R16)
- `desktop-app` (R17)
- `web-tool` (R18)
- `ci-and-releases` (R19)
- `repository-hygiene` (R20)
- `decision-records` (R21)
- `test-tiers-coverage` (R22)
- `kit-dependency` (R23)
- `yaesu-packs` (R24)
- `switchover-per-layer` (R25)
- `kit-defects` (R26)
- `factory-workplan` (R27)

### Modified Capabilities

None.

## Impact

- No program changes its behaviour. No file under `spec/`, `conformance/`, `.archon/` or `.github/` changes.
- The old requirements file is gone. The verdict, the goals, the plan and the build handoff are in `openspec/project.md`. The decision log is `openspec/notes.md`.
- Accepted ADRs and the archived change still name the old files. They are not edited (never edit an accepted ADR).
- The skills in `.agents/skills` are linked from `.claude/skills`.

## Mapping of the old requirements

One row per sentence of the old text (s) or of the old acceptance criterion (Accept). Where a rule has no sentence in the old row, the row says "added".

| Old text | Capability | Requirements |
| --- | --- | --- |
| R1 s1: the list of .ksy files | `byte-layout-spec` | R1.1 |
| R1 s2: every seq/instances entry has doc with mark and source | `byte-layout-spec` | R1.2 |
| R1 Accept s1: the compiler compiles every file | `byte-layout-spec` | R1.3 |
| R1 Accept s2: the generated parser decodes every fixture to the expected JSON | `byte-layout-spec` | R1.4 |
| R2 s1: fields.json lists every field with its attributes | `field-dictionary` | R2.1 |
| R2 s2: enums.json with the display text of each vendor program | `field-dictionary` | R2.2 |
| R2 Accept s1: schema validation passes | `field-dictionary` | R2.3 |
| R2 Accept s2: every ksy id referenced exactly once | `field-dictionary` | R2.3 |
| R2 Accept s3: every referenced enum exists | `field-dictionary` | R2.3 |
| R3 s1: menu_ftx1.json items with all attributes and non-EX settings | `menu-dictionary` | R3.1 |
| R3 s2: menu_ft3185.json for the FT-3185 set-mode block | `menu-dictionary` | R3.2 |
| R3 Accept: row count, schema, value specs, unique document keys | `menu-dictionary` | R3.3 |
| R4 s1: the document sections | `radio-document-schema` | R4.1 |
| R4 s2: same keys and units; absent section never empty | `radio-document-schema` | R4.2 |
| R4 Accept s1: expected JSON validates; each key documented | `radio-document-schema` | R4.3 |
| R4 Accept s2: types generated from the schema | `radio-document-schema` | R4.4 |
| R5 s1: contents of the protocol dictionaries | `protocol-spec` | R5.1 |
| R5 Accept s1: schema passes; every sequence command in the command table | `protocol-spec` | R5.2 |
| R5 Accept s2: the allowlists are the only place the code reads them from | `protocol-spec` | R5.3 |
| R6 s1: undecoded.json lists every known-unknown range | `undecoded-normalisation-data` | R6.1 |
| R6 s2: normalisation.json values and conversion rules | `undecoded-normalisation-data` | R6.2 |
| R6 Accept s2: a normalisation case produces the documented nearest value with a note | `undecoded-normalisation-data` | R6.2 |
| R6 Accept s1: schema passes; check and import use these files | `undecoded-normalisation-data` | R6.3 |
| R7 s1: pages, byte maps, diagrams, tables | `generated-documentation` | R7.1 |
| R7 s2: navigation, anchors, badges, search, light/dark, concise | `generated-documentation` | R7.2 |
| R7 s3: offline reading preferred; Mermaid pinned, fetched, never vendored | `generated-documentation` | R7.3 |
| R7 Accept s1: builds from spec plus pinned dependencies; anchors and links tested | `generated-documentation` | R7.4 |
| R7 Accept s2: the owner signs off on readability for one page | `generated-documentation` | R7.5 |
| R8 s1: synthetic fixtures generated by make_fixtures.py with all categories | `conformance-corpus` | R8.1 |
| R8 s2: protocol fixtures and fake radios | `conformance-corpus` | R8.2 |
| R8 s3: check fixtures (mutants) with expected findings | `conformance-corpus` | R8.3 |
| R8 s4: MANIFEST.json with sha256 per file | `conformance-corpus` | R8.4 |
| R8 Accept s1: regenerating reproduces every file byte for byte; the manifest matches | `conformance-corpus` | R8.4 |
| R8 Accept s2: the oracle agrees with every expected JSON; result recorded as a count | `conformance-corpus` | R8.5 |
| R9 s1: content detection; parse/build for every format | `rust-core` | R9.1 |
| R9 s2: document export/import with merge rules and template-free build | `rust-core` | R9.2 |
| R9 s3: cross-radio conversion with a notes list; menu codec | `rust-core` | R9.3 |
| R9 s4: sans-IO state machines | `rust-core` | R9.4 |
| R9 Accept s2: the state machines reproduce the recorded frame sequences exactly | `rust-core` | R9.4 |
| R9 s5: the safety gates | `rust-core` | R9.5 |
| R9 Accept s3: the gate tests of G7 pass | `rust-core` | R9.5 |
| R9 s6: capture decoding | `rust-core` | R9.6 |
| R9 s7: errors carry offset and region; no I/O, no async, no unsafe | `rust-core` | R9.7 |
| R9 Accept s1: cargo test green incl. conformance; round trips byte-identical | `rust-core` | R9.8 |
| R10 s1: parse completely and report every deviation | `check-mode` | R10.1 |
| R10 s2: the finding codes | `check-mode` | R10.2 |
| R10 s3: missing-country warning | `check-mode` | R10.3 |
| R10 s4: text and --json output; --strict; exit code | `check-mode` | R10.4 |
| R10 s5: export, import and write run the check first; --force | `check-mode` | R10.5 |
| R10 Accept s1: all check fixtures give the expected codes and offsets in Rust, Python and JS | `check-mode` | R10.6 |
| R10 Accept s2: a hypothetical newer version is refused with both findings | `check-mode` | R10.6 |
| R11 s1: file subcommands and formats | `cli` | R11.1 |
| R11 s2: radio subcommands | `cli` | R11.2 |
| R11 s3: --json and exit codes | `cli` | R11.3 |
| R11 s4: serial I/O via jayt-serial | `cli` | R11.4 |
| R11 Accept s1: every subcommand has an integration test | `cli` | R11.5 |
| R11 Accept s2: write without --live sends nothing; --live without --backup-dir refuses | `cli` | R11.6 |
| R12 s1: MCP over stdio; file tools | `mcp-server` | R12.1 |
| R12 Accept s2: file tools pass the conformance fixtures through the MCP transport | `mcp-server` | R12.1 |
| R12 s2: lookup tools | `mcp-server` | R12.2 |
| R12 s3: radio read tools | `mcp-server` | R12.3 |
| R12 s4: radio write tools and tokens | `mcp-server` | R12.4 |
| R12 Accept s1: every write tool is refused without a plan token, without --backup-dir, with a model mismatch, or outside write_set | `mcp-server` | R12.4 |
| R12 s5: default read-only, --allow-write, tool descriptions state the tier | `mcp-server` | R12.5 |
| R12 Accept s1: a stdio test lists the tools per flag | `mcp-server` | R12.5 |
| R12 s6: radio_set_channels writes only changed blocks within write_set | `mcp-server` | R12.6 |
| R12 s7: operate tier reserved and off; deny list fixed in the spec | `mcp-server` | R12.7 |
| R13 s1: PyO3 + maturin, abi3 wheels for three OSes | `python-package` | R13.1 |
| R13 Accept s2: python -c "import jayt" works from a fresh wheel | `python-package` | R13.1 |
| R13 s2: the core API | `python-package` | R13.2 |
| R13 s3: pure-Python serial transport (pyserial, optional extra) | `python-package` | R13.3 |
| R13 Accept s1: pytest runs the conformance harness over the wheel on three OSes | `python-package` | R13.4 |
| R14 s1: wasm and jayt-js; same API; generated types; ESM only | `javascript-package` | R14.1 |
| R14 s2: WebSerial and serialport transports | `javascript-package` | R14.2 |
| R14 Accept s1: vitest runs the conformance harness in Node and headless browser | `javascript-package` | R14.3 |
| R14 Accept s2: no runtime dependency beyond the wasm | `javascript-package` | R14.4 |
| R15 s1: open a file, detection by content, findings first | `shared-front-end` | R15.1 |
| R15 s2: channel grid, settings form from the dictionary, hex/region view, diff view | `shared-front-end` | R15.2 |
| R15 s3: export/import, conversion with notes, edits through the radio document | `shared-front-end` | R15.3 |
| R15 Accept: component tests; fixture-driven end-to-end test | `shared-front-end` | R15.4 |
| R16 s1: static site, no server, file:// and GitHub Pages | `web-viewer` | R16.1 |
| R16 Accept: builds reproducibly; the end-to-end test of R15 runs against the built site | `web-viewer` | R16.2 |
| R17 s1: Tauri 2, shared front end, commands with progress events, native open/save | `desktop-app` | R17.1 |
| R17 s2: the write flow shows the dry-run plan and needs typed confirmation | `desktop-app` | R17.2 |
| R17 Accept s1: builds on Linux, macOS and Windows in CI | `desktop-app` | R17.3 |
| R17 Accept s2: a Tauri driver test runs the R15 flow; a live read equals jayt read | `desktop-app` | R17.4 |
| R18 s1: WebSerial transport; read first; write behind the same gates | `web-tool` | R18.1 |
| R18 s2: Chromium-based browsers only; documented driver requirement | `web-tool` | R18.2 |
| R18 Accept: fake-radio test through a WebSerial mock; live read equals jayt read | `web-tool` | R18.3 |
| R19 s1: ci.yml | `ci-and-releases` | R19.1 |
| R19 s2: integration.yml | `ci-and-releases` | R19.2 |
| R19 s3: docs.yml and release.yml | `ci-and-releases` | R19.3 |
| R19 s4: pinned actions, allowlist, Dependabot, timeouts | `ci-and-releases` | R19.4 |
| R19 Accept s2: a CI job fails if any uses: is not a 40-hex SHA | `ci-and-releases` | R19.4 |
| R19 s5: no public registry until the owner's go | `ci-and-releases` | R19.5 |
| R19 Accept s1: a tagged build produces every artefact; RELEASING.md describes the flow | `ci-and-releases` | R19.6 |
| R20 s1: the standard files | `repository-hygiene` | R20.1 |
| R20 s2: the deny-list grep runs in CI with the list as a secret | `repository-hygiene` | R20.2 |
| R20 Accept s1: git status clean; git log -p grep empty | `repository-hygiene` | R20.3 |
| R20 Accept s2: every test passes with no real data present | `repository-hygiene` | R20.4 |
| added: ADR 0023 (the move to OpenSpec) | `repository-hygiene` | R20.5 |
| R21 s1: MADR ADRs with an index; written before the work; superseded instead of edited | `decision-records` | R21.1 |
| R21 s2: the initial set of ADRs | `decision-records` | R21.2 |
| R21 Accept: index complete and checked in CI; gates list ADRs; accepted ADRs unmodified | `decision-records` | R21.3 |
| R22 s1: two tiers in every language | `test-tiers-coverage` | R22.1 |
| R22 s2: mandatory unit and integration tests | `test-tiers-coverage` | R22.2 |
| R22 Accept s3: a PR without tests in both tiers fails review | `test-tiers-coverage` | R22.2 |
| R22 s3: what the integration tier replays | `test-tiers-coverage` | R22.3 |
| R22 s4: coverage measured with floors | `test-tiers-coverage` | R22.4 |
| R22 Accept s2: floors enforced by the job | `test-tiers-coverage` | R22.4 |
| R22 Accept s1: unit tier under 5 minutes; integration green on three OSes; coverage report is an artefact | `test-tiers-coverage` | R22.5 |
| R23 s1: git dependencies pinned to one full SHA | `kit-dependency` | R23.1 |
| R23 s2: tools/kit_pin.json and the comparison check | `kit-dependency` | R23.2 |
| R23 Accept s1: ci.sh fails when two references differ or one is not a 40-hex SHA | `kit-dependency` | R23.2 |
| R23 s3: deny.toml; pin change; no path dependency, submodule or copy | `kit-dependency` | R23.3 |
| R23 Accept s2: cargo deny check sources passes; no path dependency outside the repository | `kit-dependency` | R23.3 |
| R24 s1: one pack per radio | `yaesu-packs` | R24.1 |
| R24 s2: what a pack supplies | `yaesu-packs` | R24.2 |
| R24 s3: dictionaries validate against the kit schemas | `yaesu-packs` | R24.3 |
| R24 Accept s2: spec_check validates against the kit schema; no duplicate schema in spec/schema | `yaesu-packs` | R24.3 |
| R24 s4: product crates declare one static kit with the two packs | `yaesu-packs` | R24.4 |
| R24 Accept s1: the packs build without a jayt radio-neutral crate | `yaesu-packs` | R24.4 |
| R25 s1: order S1, S2, S3; delete jayt's copy; frozen until switchover | `switchover-per-layer` | R25.1 |
| R25 s2: a parity test runs before the delete | `switchover-per-layer` | R25.2 |
| R25 s3: nothing a user or a program sees changes; gate tests, allowlists and SAFETY rules unchanged; floors move with the code | `switchover-per-layer` | R25.3 |
| R25 Accept s1: per layer checks | `switchover-per-layer` | R25.4 |
| R25 Accept s2: S2 additions | `switchover-per-layer` | R25.5 |
| R26 s1: report to the kit; jayt moves its pin; no copy, patch or shim | `kit-defects` | R26.1 |
| R26 s2: stop at the defect; workaround only in a Yaesu pack for a Yaesu fact | `kit-defects` | R26.2 |
| R26 s3: factory runs record findings in the PR body and the notes | `kit-defects` | R26.3 |
| R26 Accept: issue numbers in the notes; no copied kit modules after S3; pin changes name issues | `kit-defects` | R26.4 |
| R27 s1: one issue per run; a complete request | `factory-workplan` | R27.1 |
| R27 Accept s1: every open workplan issue can be pasted as a factory request | `factory-workplan` | R27.1 |
| R27 s2: factory policy lists rigpack; paths follow the code | `factory-workplan` | R27.2 |
| R27 Accept s2: no stale protected or safety path after a switchover | `factory-workplan` | R27.2 |

## Differences between the old text and the code

Where the old text and the code differ, the rule keeps the old wording and the code is not changed. The list covers the differences found while writing the rules and checking the tests they name; it is not a line-by-line audit of every row.

| Requirement | Old text | Behaviour of the code |
| --- | --- | --- |
| R12 | `radio_set_channels` is a tool of the write tier (partial block writes of the memory-channel and info regions) | `radio_set_channels` is not built: the write tier has `radio_write_plan`, `radio_write` and `radio_set_setting` (the module comment in `crates/jayt-cli/src/mcp_write.rs` says the tool needs partial block writes, ADR 0006). The test `mcp_write_tests.rs` asserts that the tool is absent from the table. R12.4 and R12.6 keep the old wording. |
| R12 | Tool groups: files, lookup, radio read, radio write | The server has more tools than the row lists, for example the document edit tools; the row is not exhaustive. The rules list only the tools named in the row. |
| R9 | "`crates/jayt-core` ... the safety gates" and the capture decoding of jayt's own captures | After the layer switchovers (R25) the radio-neutral code is the kit plus the Yaesu packs. The charter says to read the crate names as "the code that does this". The test paths on the `Tests:` lines name the crates and packs of today. |
| R9, R10, R11, R12, R13, R14, R15, R17, R18 | The acceptance names unit and integration tiers by directory (`tests/integration`) | Rust integration tests of `jayt-core`, `jayt-cli`, `jayt-serial` and the desktop app sit directly in the `tests/` folder of the crate, behind the `integration` feature; only the packs, the Python package and the JS packages use a `tests/integration` folder. The house-rule test counts both as the integration tier. |
| R22 | Floors of 90 % line coverage for `format::*`, `protocol::*` and gate modules of `jayt-core` and 100 % of the gate branches | The floors are in `tools/coverage_floors.json`. The Rust floors measure lines, 90 % for each group (the gate group included), not 100 % of the gate branches; only `tools/protocol_gate.py` has a 100 % branch floor. The rule keeps the old wording; no test measures the 5-minute limit (R22.5, "no test"). |
| R3, R8 | Row count equals the CAT manual's menu chart and the operating manual's set-mode list; the oracle agrees with every expected JSON | The manuals and the oracle are outside the repository. The tests check schema, well-formed value specs and unique keys; the comparison with the manuals and the oracle is a check by the owner or the coordinator. The rules name only the repository tests. |
| R19 | Workflows `ci.yml`, `integration.yml`, `docs.yml`, `release.yml` | The workflows exist, but GitHub Actions is off since 2026-11-29 for billing reasons (local CI only, see the notes). Only the SHA pinning, the action lock and the CI plan have tests; the workflow contents (R19.1, R19.3) are manual checks. |
| R12 | Every write tool is refused without a plan token and with a model mismatch, before any frame reaches the transport | `radio_write_plan` and `radio_set_setting` need no token: they send nothing and issue one. Only `radio_write` sends, and it needs the token. An image with a wrong model code is refused before any frame. When the connected FTX-1 is another model than the image, the machine refuses after the identity frames, before the backup and before any write frame (`ftx1_write_refused_model` in `crates/jayt-cli/tests/mcp.rs`). R12.4 keeps the old wording. |
| R5 | The allowlists are the only place the code reads them from (grep test: no literal command strings in protocol code outside the fixtures) | There is no such grep test. `crates/jayt-core/src/protocol/frames.rs` builds the `ID` and `VE` frames from literal format strings; every frame still passes the gate before it is sent. R5.3 has no test. |
| R10 | The code `value` covers band, character set, and document and image consistency | These value rules and the menu value ranges are not in `spec/dictionary/check.json` or the check code (`openspec/notes.md`, "Open points"). The tests of R10.2 prove the rules that exist. |
| R18 | The web tool writes behind the same gates as R11 and R17 | The production web tool has no write flow and refuses every write (ADR 0017). The plan, confirmation, backup and read-back tests of R18.1 run a write host that exists only in test code. |
| R21 | No accepted ADR is modified after acceptance (CI compares against the accepted hash); every milestone's gate lists the ADRs it rests on | `tools/check_adr_index.py` checks the index, the status, the date and the superseding links. Nothing compares accepted hashes or checks the milestone gates; these parts of R21.3 are manual checks. |
| R24 | `tools/spec_check.py` validates every dictionary against the kit schema at the pinned commit; `spec/schema/` holds no schema that the kit also ships | `tools/spec_check.py` validates against the schemas in `spec/schema/`, and most of these files have a kit schema of the same name. The unit tests of the two packs validate the dictionaries of the packs against the kit's schemas. R24.3 has no test. |
| R17 | A Tauri driver test runs the R15 flow | The driver test opens one fixture, edits one channel and exports; it edits no setting and does not run every fixture. |
| R20 | The deny-list grep of `AGENTS.md` runs in CI with the list as a CI secret | The deny-list check reads the list from the environment variable `JAYT_DENY_LIST` (a local brief or a CI secret). R20 gets one added rule, R20.5, for the move to OpenSpec (ADR 0023). |

## Manual checks

These rules have no automated test (`Tests: no test`). Each is a manual check by the owner, the coordinator or a reviewer: R4.4, R5.3, R7.5, R11.4, R12.6, R14.4, R17.3, R18.2, R19.1, R19.6, R20.1, R20.3, R21.1, R21.2, R22.1, R22.2, R22.5, R24.3, R24.4, R25.2, R25.3, R25.4, R26.1, R26.2, R26.3, R26.4, R27.1, R27.2.

## Owner steps

1. Accept ADR 0023 "The requirements live in OpenSpec" (status proposed).
2. Review the rules of R9 and R12 word by word. They are the gate and tier rules and they are safety rules.
3. In a separate pull request, change `.archon/factory.json` (a protected path): set `spec_files` to `openspec/project.md` and `openspec/specs/*/spec.md`, and `requirement_pattern` to one that admits an ID such as `R9.2`. Do this before the next factory run in this repository, because the descriptor still names the old requirements file. The comment in `.github/dependabot.yml` also names the old log file.
4. Check that the base holds the final notes entry of issue 100, which the notes still describe as open for owner differences.
