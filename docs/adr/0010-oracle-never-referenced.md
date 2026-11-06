# 10. The oracle is consulted, never referenced

**Status:** accepted
**Date:** 2026-11-06

## Context
The owner holds a private reference implementation and real files that are the source of truth for the formats and protocols. This repository must be usable, and possibly published later, without exposing any of it.
## Decision drivers
- No path, name, probe identifier or quotation from the reference material may appear in any file here.
- Agents still need the reference to verify the spec and the conformance corpus.
## Considered options
1. Include the reference as a submodule or copied snapshot.
2. Restate every fact in this repository's own words with generic evidence sources; reach the reference only through a local, uncommitted brief (`.local/`, git-ignored); a deny-list grep (list supplied as a CI secret and in the brief) blocks commits that mention it; conformance agreement recorded as counts only.
## Decision
Option 2.
## Consequences
- Good: the repository is self-contained; publication later needs no scrubbing.
- Bad: facts are written twice (there and here); the coordinator must cross-check each spec file.
