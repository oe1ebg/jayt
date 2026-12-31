# conformance-corpus Specification

## Purpose

The conformance corpus (SPEC R8): synthetic fixtures, expected results, protocol fixtures, fake radios and check mutants in conformance/, generated deterministically.

## Requirements

### Requirement: R8.1 Synthetic fixtures
`conformance/` SHALL hold synthetic fixtures generated deterministically by `tools/make_fixtures.py`: every format and layout, every slot category, every field value class, comments (empty, long, non-ASCII), the container's variable parts, every menu encoding, normalisation cases and cross-radio cases; for each fixture the bytes, plain and lossless radio JSON, and `info` facts.

Tests: tools/tests/test_make_fixtures.py

#### Scenario: A fixture has its expected files
- **WHEN** a fixture of the corpus is listed
- **THEN** it has bytes, plain and lossless radio JSON and `info` facts

### Requirement: R8.2 Protocol fixtures and fake radios
The corpus SHALL include protocol fixtures (recorded request and answer frame sequences for read, write and settings) and fake radios that answer them.

Tests: tools/tests/test_fake_radio.py, tools/tests/test_protocol_sequences.py

#### Scenario: A fake radio answers a recorded sequence
- **WHEN** a fake radio receives a recorded request
- **THEN** it answers with the recorded frame

### Requirement: R8.3 Check fixtures
The corpus SHALL include check fixtures: mutants of valid fixtures (bumped version string, non-zero byte in a zero region, out-of-range enum, extra trailing bytes, truncated file, inconsistent bitmaps) with expected findings.

Tests: tools/tests/test_check_fixtures.py

#### Scenario: A mutant has its expected findings
- **WHEN** a check mutant is checked
- **THEN** the findings equal the expected findings of the fixture

### Requirement: R8.4 Manifest and reproduction
`MANIFEST.json` SHALL give a sha256 per file, and regenerating SHALL reproduce every file byte for byte.

Tests: tools/tests/test_make_fixtures.py, tools/tests/test_check_fixtures.py

#### Scenario: Regeneration is byte-identical
- **WHEN** `tools/make_fixtures.py` regenerates the corpus
- **THEN** every file equals the committed file and the manifest matches

### Requirement: R8.5 The oracle agrees
The oracle SHALL agree with every expected JSON, checked by the coordinator, with the result recorded as a pass or fail count in `conformance/README.md` without naming the oracle.

Tests: tools/tests/test_oracle_check.py

#### Scenario: The count is recorded
- **WHEN** the oracle check has run
- **THEN** a pass and fail count is recorded in `conformance/README.md` without the oracle's name
