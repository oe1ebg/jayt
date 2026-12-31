# check-mode Specification

## Purpose

The strict check mode (SPEC R10): jayt check, check_file in every binding and the MCP file_check parse completely and report every deviation from the spec.

## Requirements

### Requirement: R10.1 Complete parse and report
The check mode (`jayt check`, `check_file` in every binding, MCP `file_check`) SHALL parse completely and report every deviation.

Tests: crates/jayt-core/tests/check.rs, crates/jayt-pack-ftx1/tests/integration/main.rs

#### Scenario: A deviation is reported
- **WHEN** a file with an unexplained byte is checked
- **THEN** the finding names the offset

### Requirement: R10.2 Finding codes
The check mode SHALL report each finding with one of the codes `unknown-version`, `structure`, `unknown-bytes`, `known-undecoded` (a warning), `value` and `round-trip`.

Tests: crates/jayt-core/tests/check.rs, crates/jayt-core/src/check/rt_tests.rs, crates/jayt-pack-ftx1/tests/integration/main.rs

#### Scenario: Each code has its meaning
- **WHEN** a finding is reported
- **THEN** `unknown-version` covers container facts, version strings, ids and sizes not equal to known values; `structure` covers tiling gaps, trailing or missing bytes and unparsable structure; `unknown-bytes` covers non-zero bytes in a `zero` region or outside the known-undecoded ranges; `known-undecoded` covers listed ranges; `value` covers enum, range, band, character set, padding, bitmap, document and image consistency; `round-trip` means the rebuild differs, and its message says this points at a spec gap

#### Scenario: A mutant gives its code
- **WHEN** a check fixture with a non-zero byte in a zero region is checked
- **THEN** the finding has the code `unknown-bytes` and the expected offset

### Requirement: R10.3 Missing country
A radio document (not a file) with a `vendor.rtsystems` section and no recorded RadioCountry SHALL get the warning `missing-country`.

Tests: crates/jayt-core/tests/check.rs, tools/tests/test_check_fixtures.py

#### Scenario: The warning appears
- **WHEN** a document has a `vendor.rtsystems` section and no RadioCountry
- **THEN** the check reports `missing-country` as a warning

### Requirement: R10.4 Output and exit code
The check mode SHALL give text and `--json` output; `--strict` SHALL make warnings errors; the exit code SHALL be 0 only with no error.

Tests: crates/jayt-cli/tests/cli.rs, crates/jayt-cli/tests/file_commands.rs

#### Scenario: Strict makes warnings errors
- **WHEN** a file has only warnings and `--strict` is given
- **THEN** the exit code is 1

### Requirement: R10.5 Check before export, import and write
`export`, `import` and `write` SHALL run the check first and refuse on error (`--force` for export and import only, never for write).

Tests: crates/jayt-cli/tests/cli.rs, crates/jayt-cli/tests/write.rs, crates/jayt-cli/src/write_tests.rs, crates/jayt-core/src/api/tests.rs

#### Scenario: Write has no force
- **WHEN** `write` is run on a file that the check refuses and `--force` is given
- **THEN** the command is refused before anything is sent

### Requirement: R10.6 Fixtures and newer versions
All check fixtures SHALL produce the expected codes and offsets in Rust, Python and JS, and a fixture from a hypothetical newer program version (bumped version string and one new non-zero byte) SHALL be refused with both findings named.

Tests: crates/jayt-py/tests/integration/test_conformance_check.py, packages/jayt-js/tests/integration/files.test.ts, crates/jayt-pack-ftx1/tests/integration/main.rs

#### Scenario: A newer version is refused
- **WHEN** a file has a bumped version string and one new non-zero byte
- **THEN** the check refuses it with an `unknown-version` and an `unknown-bytes` finding
