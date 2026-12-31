# field-dictionary Specification

## Purpose

The field dictionary and the enums (SPEC R2): every field of every record and block with its key, location, type, unit, range and evidence, and the enums with the display text of each vendor program.

## Requirements

### Requirement: R2.1 Every field is in the dictionary
`spec/dictionary/fields.json` SHALL list every field of every record and block with its key, location (`ksy` id), type, unit, enum, range, applicability per radio and evidence.

Tests: tools/tests/test_spec_check.py

#### Scenario: A field has all its attributes
- **WHEN** a field of a record is looked up in `fields.json`
- **THEN** it has a key, a `ksy` location, a type, a unit where one applies, an applicability per radio and an evidence mark

### Requirement: R2.2 Enums carry the vendor display text
`spec/dictionary/enums.json` SHALL define the enums (modes, tone modes, repeater shift, AGC, IPO, 50 CTCSS tones, 104 DCS codes, FT-3185 power and step, and others) with the display text each vendor program uses.

Tests: tools/tests/test_spec_check.py

#### Scenario: An enum has its display texts
- **WHEN** an enum such as the CTCSS tones is read from `enums.json`
- **THEN** it lists 50 tones, each with the display text of the vendor programs

### Requirement: R2.3 The dictionary validates and cross-references resolve
The field dictionary SHALL pass JSON Schema validation, every `ksy` id SHALL be referenced exactly once, and every enum that a field references SHALL exist.

Tests: tools/tests/test_spec_check.py

#### Scenario: A duplicate ksy reference fails
- **WHEN** two fields reference the same `ksy` id
- **THEN** the spec check fails and names the id

#### Scenario: A missing enum fails
- **WHEN** a field references an enum that `enums.json` does not define
- **THEN** the spec check fails and names the enum
