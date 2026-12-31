# 22. MIT licence and public repository (supersedes 0008)

**Status:** accepted (owner, 2026-12-31)
**Date:** 2026-12-31

## Context
ADR 0008 left the licence and the publication of the repository open. The manifests said `MIT OR Apache-2.0`, but no licence file existed. A check of the whole history, the PRs, the issues and the CI logs on 2026-12-31 found no private radio data and no secret.
## Decision drivers
- One simple licence, the same as rigpack (ADR 0020).
- Others can use the spec and build their own libraries from it.
- No accidental publication to a package registry.
## Considered options
1. Keep the repository private and the licence open (ADR 0008).
2. `MIT OR Apache-2.0`.
3. MIT only, public repository, history unchanged.
## Decision
Option 3. The copyright holder is "the jayt authors". The owner changes the visibility by hand, after this ADR is merged.

These rules of ADR 0008 stay: releases go to GitHub Releases and GitHub Packages only, and nothing goes to crates.io, PyPI or npmjs without the owner's go. A new registry needs a new ADR. The oracle rule (ADR 0010), the deny list and the data policy do not change.
## Consequences
- Good: everybody can use, change and distribute jayt under one short licence.
- Good: the release targets do not change.
- Bad: with the repository, its history, PRs, issues and CI logs become visible. A mistake in a push is visible at once.
- The licence policy for dependencies in `deny.toml` does not change.
