# 19. Paths shared with rigpack are frozen per layer, with a Kit-Port trailer

**Status:** accepted
**Date:** 2026-11-22

## Context

rigpack is the radio-neutral kit that jayt and the planned Hytera product will build on. It seeded jayt's codec layer
from jayt `645c729` and generalised it. Until jayt switches to the kit's copy, the same code lives in two places. In
the 12 days after the seed, jayt changed `spec.rs`, `lib.rs` and the field schema in 4 commits without telling the
kit. rigpack's ADR 0010 (accepted by the owner on 2026-11-22) decides to seed and freeze per layer.

## Decision drivers

- No change to the shared code may be lost before the switchover.
- jayt work on layers that the kit has not seeded must not slow down.
- The rule must hold for factory runs and for agents in a session alike.

## Considered options

1. Freeze every radio-neutral path now.
2. No freeze; the kit compares and ports everything right before the switchover.
3. Freeze per layer, when the kit seeds it, enforced by a commit trailer.

## Decision

Option 3, decided by the owner on 2026-11-22:

- `tools/kit_frozen_paths.json` lists the frozen paths per layer, with the seed SHA. Now: the codec layer.
- A commit that touches a frozen path ends with a `Kit-Port:` trailer: `rigpack@<sha>`, `rigpack#<pr>`, `pending` or
  `not-needed: <reason>`.
- `tools/check_kit_port.py` enforces it in the commit-msg hook and in `tools/ci.sh`, for every non-merge commit since
  the merge base with `origin/main`. Without history (a shallow clone) the range check is skipped with a note.
- A layer is added to the list when the kit seeds it (K2: comms, K3: shells). A layer leaves the list at its
  switchover, when jayt uses the kit's copy.

## Consequences

- Good: every change to shared code is either ported or explained, and the kit sees it.
- Bad: commits that touch the radio dispatch in `lib.rs` or `spec.rs` need a `not-needed:` trailer.
- Bad: CI checks out one commit, so on GitHub the range check is skipped. The hook and local `tools/ci.sh` runs (also
  in factory runs) enforce it.
- Follow-ups: existing clones re-run `uvx pre-commit install` once.
