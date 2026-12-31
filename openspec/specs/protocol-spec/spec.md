# protocol-spec Specification

## Purpose

The protocol spec (SPEC R5): protocol_ftx1.json and protocol_ft3185.json with link settings, frames, commands, sequences and the safety allowlists.

## Requirements

### Requirement: R5.1 Contents of a protocol dictionary
`protocol_ftx1.json` and `protocol_ft3185.json` SHALL hold the link settings, the frame layouts (by `ksy` reference), the command table with `documented: true/false`, the address map, the read, write and settings sequences as ordered steps with timing and error handling, the `read_allowlist` and the `write_set` (commands and address ranges), and the deny list that never changes.

Tests: tools/tests/test_spec_check.py, tools/tests/test_protocol_sequences.py

#### Scenario: A sequence step names a known command
- **WHEN** a sequence of a protocol dictionary is read
- **THEN** its steps are ordered and each command is in the command table

### Requirement: R5.2 Schema and command table
The protocol dictionaries SHALL pass the schema, and every command in the sequences SHALL be in the command table.

Tests: tools/tests/test_spec_check.py, tools/tests/test_protocol_sequences.py

#### Scenario: An unknown command fails
- **WHEN** a sequence uses a command that the command table lacks
- **THEN** the spec check fails

### Requirement: R5.3 The allowlists are the only source
The allowlists SHALL be the only place the code reads them from: no literal command strings in protocol code outside the fixtures (grep test).

Tests: no test

#### Scenario: A literal command string in protocol code
- **WHEN** protocol code outside the fixtures holds a literal command string
- **THEN** the grep test fails
