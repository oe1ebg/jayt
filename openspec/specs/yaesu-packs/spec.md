# yaesu-packs Specification

## Purpose

The Yaesu packs (SPEC R24): the FTX-1 and FT-3185 radio-specific code and embedded spec data as rigpack packs, and the product crates that link them.

## Requirements

### Requirement: R24.1 One pack per radio
The radio-specific Rust code and the embedded `spec/` data of the FTX-1 and the FT-3185 SHALL be rigpack packs in this repository, one pack per radio unless the kit's pack interface needs another split (ADR).

Tests: crates/jayt-pack-ftx1/src/tests.rs, crates/jayt-pack-ft3185/src/tests.rs

#### Scenario: A pack loads
- **WHEN** a pack is built
- **THEN** it supplies what the kit's pack traits ask for

### Requirement: R24.2 What a pack supplies
A pack SHALL supply what the kit's pack traits ask for: formats, field types, check rules, conversion and default rules, the protocol dictionaries with `read_allowlist`, `write_set` and the deny list, the gate refinements and the driver pack.

Tests: crates/jayt-pack-ftx1/tests/integration/main.rs, crates/jayt-pack-ft3185/tests/integration/main.rs

#### Scenario: The pack matches the reference
- **WHEN** the pack's findings are compared with the reference results
- **THEN** they are equal

### Requirement: R24.3 Kit schemas
jayt's dictionaries SHALL validate against the kit's schemas, and jayt SHALL keep only schemas the kit does not have.

Tests: no test

#### Scenario: Schemas are validated at the pin
- **WHEN** `tools/spec_check.py` validates a dictionary
- **THEN** the kit schema at the pinned commit is used

### Requirement: R24.4 Product crates
The product crates (CLI, Python, wasm, desktop) SHALL declare one static kit with the two packs, and the packs SHALL build with no dependency on a jayt crate that holds radio-neutral code.

Tests: no test

#### Scenario: A pack has no neutral dependency
- **WHEN** a pack crate's dependencies are listed
- **THEN** none is a jayt crate with radio-neutral code
