## What

<!-- one paragraph: what changes and which SPEC requirement (R-id) / ADR it serves -->

## Checklist (SPEC R19-R22, AGENTS.md)

- [ ] Every new or changed **file read/write path** and **radio-handling path** has tests in **both** tiers (unit + integration).
- [ ] Spec changed first, code second: no table or constant duplicated outside `spec/`.
- [ ] Every new spec statement has an evidence mark with a generic `source`.
- [ ] No reference to the oracle or research material (deny-list check passed locally).
- [ ] No real data, vendor material or derived files added; `conformance/` regenerates byte-identically.
- [ ] Structural decision? ADR written and listed in `docs/adr/README.md`.
- [ ] New third-party GitHub Action? SHA-pinned with version comment.
- [ ] `tools/ci.sh` green locally (`--integration` if radio/file paths changed).
- [ ] Touches `read_allowlist`, `write_set` or the deny list? Owner's explicit approval linked here.
