# 6. Channel updates on the radio by partial image block writes

**Status:** proposed
**Date:** 2026-11-06

## Context
The MCP server and the UI should update single channels on the radio. The vendor programs write channels only as whole-image block writes; the documented per-channel set commands are not in the vendor write set.
## Decision drivers
- Stay inside `write_set` (ADR 0005) unless the owner widens it.
- Per-channel set commands may not carry every field the image record holds.
## Considered options
1. Read the memory-channel and info regions, patch the slots, write back only the changed image blocks with the vendor's block write, read back those blocks. Within today's rules; needs one live check that a partial block sequence takes effect.
2. Widen `write_set` with the per-channel set commands (owner decision, probe needed; SPEC Q2).
## Decision
Option 1 proposed as the default. Option 2 remains open as SPEC Q2.
## Consequences
- Good: no widening of the write set; same frames as the vendor's full write, fewer of them.
- Bad: a live verification is required before it is enabled; a change of one channel still moves 1-2 KiB.
