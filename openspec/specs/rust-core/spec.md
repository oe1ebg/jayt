# rust-core Specification

## Purpose

The Rust core (SPEC R9): detection, parse and build, the radio document, conversion, the menu codec, the sans-IO protocol state machines, the safety gates and capture decoding. After a layer's switchover (R25) the code is the kit plus the Yaesu packs.

## Requirements

### Requirement: R9.1 Detection, parse and build
The core SHALL detect a format by content, and SHALL parse and build every format.

Tests: crates/jayt-core/src/api/tests.rs, crates/jayt-pack-ftx1/tests/integration/main.rs

#### Scenario: Detection ignores the file name
- **WHEN** a fixture is renamed and detected
- **THEN** the format is the same

### Requirement: R9.2 Radio document export and import
The core SHALL provide the radio document (serde) with export (`lossless`, `all`) and import (`to`, `template`, `country`, `region`) following the merge rules in `spec/`; without a template an allowed format SHALL be built from the spec defaults, rule `template_free`.

Tests: crates/jayt-core/tests/export.rs, crates/jayt-core/tests/import.rs, crates/jayt-core/tests/template_free.rs

#### Scenario: Import without a template
- **WHEN** a document is imported to an allowed format without a template
- **THEN** the file is built from the spec defaults

### Requirement: R9.3 Conversion and menu codec
The core SHALL convert between radios with a notes list, and SHALL provide the menu codec from the dictionary.

Tests: crates/jayt-core/tests/convert.rs

#### Scenario: Conversion yields notes
- **WHEN** a document is converted across radios
- **THEN** the result has a notes list

### Requirement: R9.4 Sans-IO protocol state machines
The core SHALL provide sans-IO protocol state machines (`next_request` and `feed`) for read, write (backup, write, read-back, compare), settings and single-item get and set.

Tests: crates/jayt-core/src/protocol/session/tests.rs, crates/jayt-core/tests/session.rs, crates/jayt-core/tests/protocol.rs

#### Scenario: A machine reproduces a recording
- **WHEN** a state machine is driven with the recorded answers
- **THEN** it yields exactly the recorded request frames

### Requirement: R9.5 Safety gates
The core SHALL provide the safety gates, and the gate tests of G7 SHALL pass.

Tests: crates/jayt-core/src/protocol/gate/tests.rs, crates/jayt-core/src/protocol/session/tests.rs, crates/jayt-core/tests/protocol.rs

#### Scenario: A frame outside the allowlists
- **WHEN** the gate checks a frame outside `read_allowlist` and `write_set`
- **THEN** it is refused before any transport

### Requirement: R9.6 Capture decoding
The core SHALL decode captures (jayt's own captures and transcripts, into frames with gate verdicts); pcap and pcapng of foreign USB traffic are deferred (owner decision 2026-11-08).

Tests: crates/jayt-serial/tests/transcripts.rs, crates/jayt-cli/tests/radio.rs

#### Scenario: A transcript decodes
- **WHEN** a jayt transcript is decoded
- **THEN** the frames come with their gate verdicts

### Requirement: R9.7 Errors and purity
Errors SHALL carry an offset and a region, and the core SHALL have no I/O, no async and no `unsafe`.

Tests: crates/jayt-core/src/api/tests.rs

#### Scenario: A parse error has an offset
- **WHEN** a damaged file is parsed
- **THEN** the error carries an offset and a region name

### Requirement: R9.8 Conformance and round trips
`cargo test --workspace` SHALL be green including `tests/conformance.rs` over all of R8, and `parse` then `build` and `export` then `import` then `build` SHALL be byte-identical on all fixtures.

Tests: crates/jayt-core/tests/conformance.rs, crates/jayt-core/tests/image_ftx1.rs, crates/jayt-core/tests/import.rs, crates/jayt-core/tests/import_rt.rs, crates/jayt-core/tests/import_sd.rs, crates/jayt-core/tests/import_ft3185.rs

#### Scenario: Round trip
- **WHEN** a fixture is parsed and built again
- **THEN** the bytes are identical to the fixture
