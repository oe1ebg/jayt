# 3. Two-layer machine-readable spec: Kaitai Struct + JSON dictionaries

**Status:** accepted
**Date:** 2026-11-06

## Context
The spec must let others build their own libraries and must render into concise human documentation. Byte layouts, field semantics, menu dictionaries, protocol sequences and safety allowlists are different kinds of facts.
## Decision drivers
- Language-neutral, tool-supported byte layouts with generated parsers and a visual IDE.
- Units, enums, menu encodings, sequences and allowlists need a structure Kaitai does not offer.
- Validation (JSON Schema) and generated types.
## Considered options
1. Kaitai Struct only (parse-only, no semantics).
2. Prose documentation plus hand-written code tables.
3. Kaitai Struct for bytes + JSON dictionaries with JSON Schemas for semantics; a JSON Schema for the radio document as the interchange contract.
4. ImHex / 010 templates (visualisation only).
## Decision
Option 3. Every statement carries an evidence mark and a generic source. Code embeds the dictionaries; UI forms, types and the HTML docs are generated from them.
## Consequences
- Good: one source of truth; third parties get parsers for free; docs cannot drift.
- Bad: two notations to keep consistent (checked by `tools/spec_check.py`); writers still hand-written.
