# radio-document-schema Specification

## Purpose

The radio document schema (SPEC R4): the radio-centred JSON document that every library exports and imports, described by spec/schema/radio.schema.json.

## Requirements

### Requirement: R4.1 Document sections
`spec/schema/radio.schema.json` (JSON Schema 2020-12) SHALL describe the radio-centred document with the sections `radio`, `layout`, `source`, `channels`, `pms`, `special`, `home`, `memory_info`, `band_stack`, `vfo`, `qmb`, `pmg`, `settings` (nested by menu group), `other`, `vendor.<program>` (program-only data, isolated) and `unknown_hex`.

Tests: tools/tests/test_spec_check.py, tools/tests/test_output_schemas.py

#### Scenario: A section is described
- **WHEN** the schema is read
- **THEN** each listed section is defined

### Requirement: R4.2 Shared keys and absent sections
The document SHALL use the same keys and units for both radios where the concept is shared, and a section that a source lacks SHALL be absent, never empty.

Tests: tools/tests/test_make_fixtures.py

#### Scenario: A section the source lacks
- **WHEN** a document is exported from a file that has no such section
- **THEN** the section is absent from the document

### Requirement: R4.3 Every expected document validates
Every conformance expected JSON SHALL validate against the schema, and the schema SHALL document each key with its unit and the dictionary key it comes from.

Tests: tools/tests/test_spec_check.py, tools/tests/test_output_schemas.py

#### Scenario: An expected JSON is validated
- **WHEN** an expected radio JSON of a fixture is validated against `radio.schema.json`
- **THEN** validation passes

### Requirement: R4.4 Generated types
The TypeScript and Python types of the document SHALL be generated from the schema, not hand-written.

Tests: no test

#### Scenario: The types follow the schema
- **WHEN** the generated types are compared with the schema
- **THEN** they agree
