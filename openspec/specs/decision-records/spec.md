# decision-records Specification

## Purpose

Decision records (SPEC R21): the ADRs in docs/adr in MADR format, with an index, written before the work that depends on them.

## Requirements

### Requirement: R21.1 MADR with index
`docs/adr/` SHALL hold decision records in MADR format with an index, one ADR per structural decision (see `AGENTS.md`), written before the dependent work, accepted by the owner, and superseded instead of edited.

Tests: no test

#### Scenario: A decision has an ADR
- **WHEN** a structural decision is taken
- **THEN** an ADR is written before the dependent work and the index lists it

### Requirement: R21.2 Initial set
The initial set SHALL cover the decisions already taken in the charter: Rust core with bindings, two-layer spec, sans-IO, safety tiers and MCP gating, partial block writes, Tauri, private releases and naming.

Tests: no test

#### Scenario: The initial ADRs exist
- **WHEN** the ADR index is read
- **THEN** it lists an ADR for each of these decisions

### Requirement: R21.3 Index check and accepted hashes
The index SHALL be complete and checked in CI, every milestone's gate SHALL list the ADRs it rests on, and no accepted ADR SHALL be modified after acceptance (CI compares against the accepted hash).

Tests: tools/check_adr_index.py

#### Scenario: An ADR missing from the index
- **WHEN** an ADR file is not listed in `docs/adr/README.md`
- **THEN** the ADR index check fails
