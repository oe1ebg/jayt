# test-tiers-coverage Specification

## Purpose

Test tiers and mandatory coverage (SPEC R22): the unit and the integration tier in every language, and the coverage floors.

## Requirements

### Requirement: R22.1 Two tiers
There SHALL be two tiers in every language: unit (fast, data-free, runs locally in seconds: `cargo test`, `pytest -m "not integration"`, `vitest`) and integration (`cargo test --features integration`, `pytest -m integration`, `vitest --project integration`, plus the end-to-end UI and Tauri tests; on demand with `tools/ci.sh --integration` and in CI per R19).

Tests: tools/tests/test_ci_plan.py

#### Scenario: The integration tier is separate
- **WHEN** `tools/ci.sh` runs without `--integration`
- **THEN** the integration tests do not run

### Requirement: R22.2 Mandatory coverage of paths
Every file read and write path (detect, parse, build, export, import, convert, check, template merge, normalisation) and every radio-handling path (state machines, transports, gates, backup, read-back, MCP radio tools, Tauri commands, WebSerial) SHALL have unit tests and integration tests.

Tests: no test

#### Scenario: A new path without tests
- **WHEN** a pull request adds a read, write or radio code path without tests in both tiers
- **THEN** the review fails it (checklist in the PR template)

### Requirement: R22.3 What the integration tier replays
The integration tier SHALL replay the full conformance corpus, all protocol fixtures against the fake radios (including error injection: NAK, timeout, short answer, wrong model, checksum error, disconnect mid-write), the CLI end to end, the MCP server over stdio, and the UI flows.

Tests: crates/jayt-core/tests/conformance.rs, crates/jayt-core/tests/session.rs, crates/jayt-cli/tests/mcp.rs, packages/ui/tests/integration/flow.test.ts

#### Scenario: Error injection
- **WHEN** a protocol fixture with an injected NAK is replayed against the fake radio
- **THEN** the session ends with the documented error

### Requirement: R22.4 Coverage floors
Coverage SHALL be measured (`cargo llvm-cov`, `coverage.py`, vitest `--coverage`) with a hard floor of 90 % line coverage for the `format::*`, `protocol::*` and gate modules of `jayt-core` and 100 % of the allowlist and gate branches; CI SHALL fail below the floor.

Tests: tools/tests/test_check_coverage_rust.py, tools/tests/test_check_coverage_js.py, tools/coverage_floors.json

#### Scenario: Below the floor
- **WHEN** a measured coverage is below a floor of `tools/coverage_floors.json`
- **THEN** the coverage check fails

### Requirement: R22.5 Timing and reports
`tools/ci.sh` (unit) SHALL finish in under 5 minutes on a laptop, `tools/ci.sh --integration` SHALL be green on all three OSes, and the coverage report SHALL be a CI artefact.

Tests: no test

#### Scenario: Unit tier time
- **WHEN** `tools/ci.sh` runs on a laptop
- **THEN** it finishes in under 5 minutes
