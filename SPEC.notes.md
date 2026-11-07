# SPEC.notes.md — decision log for SPEC.md

Append-only. Requirement-level decisions and their reasons; structural decisions are ADRs in `docs/adr/`.

## 2026-11-06 — bootstrap

- SPEC v1 written and accepted by the owner. Decisions taken in the planning session and recorded as ADRs 0001-0009.
- Name `jayt` ("just a Yaesu tool") chosen after checking crates.io, npm, PyPI and GitHub: free everywhere.
- Repository is private in the owner's GitHub organisation; releases to GitHub Releases/Packages only.
- The owner's reference implementation and real files are the oracle; they are never referenced from this repository (SPEC Constraints, AGENTS.md).
- Test policy: two tiers (unit, integration), both mandatory for every file read/write and radio-handling path; coverage floors 90 % lines for format/protocol/gate modules, 100 % of gate branches (R22).
- CI: third-party actions SHA-pinned, enforced by `tools/check_action_pins.py` (R19).
- Open: Q2 (per-channel CAT writes vs partial block writes), Q3 (operate tier), Q4 (Svelte vs React).

## 2026-11-07 — M0 first slice (FTX-1 image, ADMS-19 container)

- Dictionary shapes decided by the builder (SPEC Build handoff): `fields.json` holds formats, regions (one entry per placement; a region whose offset or size differs per layout has one entry per layout), records and fields; `enums.json` holds enums with per-program display text; both validate against `spec/schema/`. Records whose layout depends on content (NRBF strings, switch bodies) are `variable: true` and exempt from the tiling check; Kaitai value instances that re-read covered bytes are fields with `derived: true`. Bitmaps carry `bit_order` (`lsb0`).
- `.ksy` evidence marks are the Kaitai extension keys `-evidence` and `-source` on every `seq`/`instances` entry.
- Radio document: the derived `tx_hz`/`tx_derived_by` keys are optional until their rules are in `normalisation.json`; first-slice fixtures omit them.
- Conformance: six synthetic ADMS-19 fixtures; agreement with the owner's reference 12 / 12 (counts in `conformance/README.md`).
- Open for the owner: SPEC Context says the ADMS-19 image is "129,011 bytes (old layout)"; the spec records 129,011 bytes as the **new** layout (firmware 1.10 and later) and 117,248 bytes as the old one.
- Owner decisions (2026-11-07): the first format page is accepted as the style for the others. The docs build may use the network: Mermaid is a pinned build-time dependency (version + sha256 in `tools/build_deps.json`, fetched into `.cache/`), never vendored (R7 amended; ADR 0012 revised, proposed). `kaitai-struct-compiler` is a documented build/CI dependency; `tools/spec_check.py --kaitai` decodes every fixture with the generated parser (R1). ADR 0011 (uv, pre-commit, just) accepted.

## 2026-11-07 — owner decisions after the first-slice review

- The ADMS-19 container format key and file are renamed `ftx_dash1` -> `ftx1_adms` (`spec/ksy/ftx1_adms.ksy`, fixtures `synthetic_ftx1_adms_<case>`), in line with `ftx1_rt`; fixture bytes unchanged, R1 and the file list updated.
- R7 and ADR 0012: an offline build is not a requirement; offline reading of the generated docs and reports is preferred, not a knock-out criterion. ADR 0012 accepted by the owner (2026-11-07).
- The owner's callsign is not to appear in the repository for now: the organisation name was replaced by "the owner's GitHub organisation" in SPEC.md, in the bootstrap entry of this log and in ADR 0009. This is a redaction directed by the owner, not a change of either decision.
- GitHub Pages is not available for this private repository on the current plan (owner decision 2026-11-07, option 2): `docs.yml` uploads the built site as the workflow artifact `docs-site`; the Pages deploy stays in the workflow and runs only when the repository variable `PAGES_ENABLED` is `true` (R19 amended).

## 2026-11-07 — M0 second slice (rest of the FTX-1 image except the menu settings)

- Records reused: band stack (two stacks of 45 channel records plus 30 bytes), PMG, QMB and the VFO work channels are records of `ftx1.channel_record`; TEXT, PRESET, SCOPE, TOP, MODEL SELECT and the STATUS head have their own records. FUNCTION and the MENU-* blocks, MANAGEMENT, ADJUST, TUNER, BAND_SELECT, ADD and KEY stay undecoded regions.
- A field is `decoded` only when it has a `doc_key` in the radio document. Named fields of PRESET (names, settings) and the menu counters are menu items; they stay `unknown` until the menu dictionary exists. The `other` document section has strict groups for the image blocks of this slice and open placeholder groups (`menu_*`, `function`) for the rest.
- `other` carries the image bytes of the named fields; the vendor program keeps a second copy of them that is equal in an untouched file. Only the image copy is specified here.
- New region key `raw_in` (fields.schema.json): container formats whose documents leave a decoded region in `unknown_hex`. ADMS-19 neither transfers nor decodes the blocks of this slice, so its documents are unchanged (`make_fixtures.py --check` passes without regeneration).
- `undecoded.json` (+ schema) lists every unknown or zero range of `ftx1_image` with what has been seen; `spec_check.py` verifies it against the regions and fields and checks that `doc_key` paths of document-root records resolve in `radio.schema.json`. The ADMS-19 container has no undecoded ranges of its own; the ranges of the embedded image apply inside it.
- `radio.schema.json` entries gained an optional `record_hex` (the verbatim record when it does not rebuild from the keys, e.g. surrogate pairs in a name).
- `spec_version` 0.2.0: the newly decoded blocks change parse results (rule of spec/README.md); fixtures regenerated, only their `spec_version` changes.
- Channel record name: the 24 bytes are a raw `name_raw` field in `ftx1_image.ksy`, with `name` as a lazily decoded value instance (a `derived` field in fields.json). A generated parser no longer fails on a whole image because one stale or unused slot holds invalid UTF-16; the document still decodes the name with replacement characters, as the vendor-file evidence requires.
