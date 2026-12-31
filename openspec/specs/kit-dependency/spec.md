# kit-dependency Specification

## Purpose

The kit dependency (SPEC R23): rigpack consumed as git dependencies pinned to one full commit SHA, recorded in tools/kit_pin.json.

## Requirements

### Requirement: R23.1 One pinned commit
jayt SHALL take rigpack as git dependencies pinned to one full commit SHA (the commit of a kit tag when the kit has one): Cargo `git` and `rev` for the kit crates, a pnpm git dependency with a sub-path for the kit's JS packages.

Tests: tools/tests/test_check_kit_pin.py

#### Scenario: A reference with a branch
- **WHEN** a Cargo reference names a branch instead of a SHA
- **THEN** the pin check fails

### Requirement: R23.2 The pin file
One file, `tools/kit_pin.json`, SHALL record the pinned SHA (and tag), and a check SHALL compare it with every Cargo and pnpm reference.

Tests: tools/tests/test_check_kit_pin.py

#### Scenario: Two different commits
- **WHEN** two references name different kit commits
- **THEN** `tools/ci.sh` fails

### Requirement: R23.3 Sources and pin changes
`deny.toml` SHALL allow the kit repository as the only git source; a pin change SHALL be one commit that names the old and the new SHA and the kit changes it takes in; there SHALL be no path dependency on a sibling checkout, no submodule and no copy.

Tests: tools/tests/test_check_kit_pin.py

#### Scenario: Sources are checked
- **WHEN** `cargo deny check sources` runs
- **THEN** the kit is the only git source and `cargo metadata` lists no path dependency outside the repository
