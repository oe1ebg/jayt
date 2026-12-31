# python-package Specification

## Purpose

The Python package (SPEC R13): jayt, built with PyO3 and maturin as abi3 wheels, with a thin pure-Python serial transport.

## Requirements

### Requirement: R13.1 Wheels
The Python package `jayt` (`crates/jayt-py`, PyO3 and maturin) SHALL be built as abi3 wheels for Linux, macOS and Windows.

Tests: crates/jayt-py/tests/unit/test_package.py, tools/tests/test_check_python_wheel.py

#### Scenario: A fresh wheel imports
- **WHEN** a wheel is installed in a fresh environment
- **THEN** `python -c "import jayt"` works

### Requirement: R13.2 Core API
The package SHALL expose the core API: detect, check, parse, build, document to and from dict, JSON and YAML, convert and the protocol state machines.

Tests: crates/jayt-py/tests/unit/test_files.py, crates/jayt-py/tests/unit/test_documents.py, crates/jayt-py/tests/unit/test_machines.py, crates/jayt-py/tests/integration/test_conformance_files.py

#### Scenario: A document round trip
- **WHEN** a fixture is read and the document is converted to JSON and back
- **THEN** the document is unchanged

### Requirement: R13.3 Serial transport
The package SHALL add a thin pure-Python serial transport (`pyserial`, optional extra).

Tests: crates/jayt-py/tests/unit/test_serial.py

#### Scenario: The extra is optional
- **WHEN** `pyserial` is not installed
- **THEN** the package imports and only the serial transport is unavailable

### Requirement: R13.4 Conformance harness
`pytest` SHALL run the conformance harness over the wheel on all three OSes in CI.

Tests: crates/jayt-py/tests/integration/test_conformance_files.py, crates/jayt-py/tests/integration/test_conformance_check.py, crates/jayt-py/tests/integration/test_conformance_protocol.py

#### Scenario: The harness replays the corpus
- **WHEN** the integration tier runs over the wheel
- **THEN** files, check findings and protocol sequences equal the expected results
