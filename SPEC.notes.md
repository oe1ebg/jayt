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
