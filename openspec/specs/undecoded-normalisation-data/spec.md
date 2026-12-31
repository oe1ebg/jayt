# undecoded-normalisation-data Specification

## Purpose

The undecoded ranges and the normalisation rules (SPEC R6): undecoded.json and normalisation.json, used by the check mode and by import.

## Requirements

### Requirement: R6.1 Undecoded ranges
`undecoded.json` SHALL list every known-unknown range per format with the byte values seen so far and the kind `zero` or `unknown`.

Tests: tools/tests/test_spec_check.py

#### Scenario: A range has its kind
- **WHEN** a range of `undecoded.json` is read
- **THEN** it has a kind of `zero` or `unknown` and the values seen

### Requirement: R6.2 Normalisation rules
`normalisation.json` SHALL list the values a vendor program cannot represent and the nearest value it accepts, and the document to radio conversion rules of the RT programs, including the country and ARS tables.

Tests: tools/tests/test_normalise.py

#### Scenario: A value is normalised
- **WHEN** a value that the vendor program cannot represent is imported
- **THEN** the nearest accepted value results, with a note

### Requirement: R6.3 Schema and users
The schemas of both files SHALL pass, and `check` (R10) and `import` (R9) SHALL use these files.

Tests: tools/tests/test_spec_check.py, crates/jayt-core/tests/check.rs, crates/jayt-core/tests/import.rs

#### Scenario: check uses the undecoded list
- **WHEN** a file has a non-zero byte in a listed undecoded range
- **THEN** `check` reports the warning `known-undecoded`
