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
