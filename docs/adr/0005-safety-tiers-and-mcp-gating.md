# 5. Safety tiers as spec data; MCP write tools gated

**Status:** accepted
**Date:** 2026-11-06

## Context
Software that writes to a radio can damage its configuration. A local MCP server exposes that capability to an agent.
## Decision drivers
- The read path must be provably read-only; the write path must do only what the vendor programs do.
- No run-time input may widen what can be sent.
- An agent must be able to use the tools without being able to skip the safeguards.
## Considered options
1. Conventions in documentation.
2. Allowlists hard-coded per implementation.
3. Tiers (read / write / operate / deny) as spec data in `protocol_*.json`; gates in the core; MCP registers write tools only with `--allow-write --backup-dir`; a write needs a plan token from a preceding dry run; the operate tier is reserved and empty; the deny list never changes.
## Decision
Option 3, with the full procedure in `docs/SAFETY.md` (dry run default, backup, model/size/firmware check, read-back, typed confirmation).
## Consequences
- Good: one data source, tested in every implementation (100 % gate-branch coverage, SPEC R22).
- Bad: widening a tier is a spec change with owner approval, by design.
