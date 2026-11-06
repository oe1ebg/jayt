# 1. Record architecture decisions as ADRs

**Status:** accepted
**Date:** 2026-11-06

## Context
The project spans a spec, a Rust core, three language bindings, a CLI/MCP server, a desktop app and a web tool. Decisions taken in planning sessions would otherwise exist only in chat transcripts.
## Decision drivers
- Later readers (and agents) must be able to see why, not only what.
- Decisions must be hard to change by accident.
## Considered options
1. A free-form decisions log.
2. MADR-style ADRs, one file per decision, indexed, immutable once accepted.
## Decision
Option 2. `docs/adr/NNNN-title.md`, template in `0000-template.md`, index in `README.md`, checked by `tools/check_adr_index.py`. An ADR is written before the dependent work; the owner's go accepts it; accepted ADRs are superseded, never edited. Requirement-level decisions stay in `SPEC.notes.md`.
## Consequences
- Good: every structural choice is reviewable and dated.
- Bad: a little ceremony per decision.
