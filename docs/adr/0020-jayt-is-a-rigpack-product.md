# 20. jayt is a rigpack product

**Status:** accepted
**Date:** 2026-11-29

## Context

rigpack is the radio-neutral kit. It has seeded jayt's codec, comms and shell layers (ADR 0019 freezes the seeded jayt
paths per layer). SPEC v2 makes jayt a product built on the kit: the kit supplies the radio-neutral layers and
schemas, and jayt keeps the Yaesu spec, the Yaesu packs, the product crates and the apps. The kit is public and tagged
`v0.1.0` (commit `fd0c1b7fb500a681418197062837d359c7dc9586`). The owner decided the points below in the planning
session of 2026-11-29.

## Decision drivers

- A build must be reproducible: one kit version, named by one commit.
- Each layer is switched on its own, so a failure shows which layer caused it.
- A kit defect must reach the kit, not hide in jayt.
- Safety behaviour and gate tests do not change in a switchover (ADR 0004).

## Considered options

1. Git submodule: rejected; it adds a second checkout state, fails in shallow and factory clones, and the pin is not
   visible in the dependency files.
2. Sibling path dependency (`../rigpack`): rejected; the build depends on what happens to be checked out next door and
   is not reproducible.
3. Marked temporary workarounds in jayt for kit gaps: rejected; they become a second copy that drifts, which ADR 0019
   exists to prevent.
4. One big switch of all layers at once: rejected; a failure cannot be traced to a layer, and the safety layers would
   change together with the rest.
5. Git dependencies pinned to one full commit, layer by layer: chosen.

## Decision

- **Pin (R23).** rigpack is consumed as git dependencies pinned to one full 40-hex commit SHA, recorded in
  `tools/kit_pin.json` together with the tag. The current pin is rigpack `v0.1.0`, commit
  `fd0c1b7fb500a681418197062837d359c7dc9586`. A pin change is one commit that names the old and the new SHA.
- **Order (R25).** The switchover goes layer by layer: codec (S1), comms (S2), shells (S3). Each layer stays frozen
  (ADR 0019) until its switchover and then leaves `tools/kit_frozen_paths.json`.
- **Kit findings (R26).** A kit defect or gap is reported to the kit and waited for. jayt does not copy, patch or shim
  kit code. The report goes to the "Kit findings" section of the PR body and to `SPEC.notes.md`.
- **Schemas (R24).** The kit owns the radio-neutral schemas.

## Consequences

- Good: one pinned kit version per build; every switchover is a reviewable step; kit bugs are fixed once, in the kit.
- Bad: work that needs a kit fix waits for the kit; the pin file is created with S1 and must be kept current.
- ADR 0019 stays as it is; this ADR sets the order in which its frozen layers leave.
