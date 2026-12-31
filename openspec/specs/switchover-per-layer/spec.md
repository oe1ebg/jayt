# switchover-per-layer Specification

## Purpose

The switchover per layer (SPEC R25): the move from jayt's copy of a layer to the kit's, in the order codec, comms, shells, with nothing a user sees changing.

## Requirements

### Requirement: R25.1 Order and deletion
The switchover SHALL go in the order S1 codec, S2 comms, S3 shells (owner's go for all three: 2026-11-29); in a layer's switchover jayt's copy of that layer SHALL be deleted and the kit's used, with the layer's entry removed from `tools/kit_frozen_paths.json`; the layers S2 and S3 SHALL stay frozen (ADR 0019) until their switchover.

Tests: tools/tests/test_check_kit_port.py

#### Scenario: A frozen path changes
- **WHEN** a commit changes a frozen path without a `Kit-Port:` trailer
- **THEN** the commit-msg hook refuses it

### Requirement: R25.2 Parity before deletion
Before the delete, a parity test SHALL run the old and the new path over the whole conformance corpus.

Tests: no test

#### Scenario: Parity over the corpus
- **WHEN** the old and the new path run over the conformance corpus
- **THEN** the results are equal

### Requirement: R25.3 Nothing a user sees changes
Nothing a user or a program sees SHALL change: CLI subcommands, options, output and exit codes; MCP tool names, tiers and results; the Python and JavaScript APIs; the radio document; findings; frames on the wire. The gate tests, the allowlist data and the `docs/SAFETY.md` rules SHALL NOT change, and R22's coverage floors move with the code (packs and product crates: 90 % lines; gate branches: 100 %).

Tests: no test

#### Scenario: Conformance files stay
- **WHEN** a layer is switched over
- **THEN** no file under `conformance/` and no expected output in a test changes, other than paths and crate names

### Requirement: R25.4 Acceptance per layer
For each layer, `tools/ci.sh --integration --coverage` and `tools/ci.sh --e2e` SHALL pass with no change to a file under `conformance/` and no change to an expected output in a test, other than paths and crate names; the oracle check SHALL pass; the layer's frozen paths SHALL no longer exist; the owner SHALL merge.

Tests: no test

#### Scenario: A layer is accepted
- **WHEN** a switchover pull request is reviewed
- **THEN** both tiers pass, the oracle check passes and the frozen paths are gone

### Requirement: R25.5 Comms layer and writes
For S2 also, every protocol fixture SHALL replay frame-identical, the gate differential corpus SHALL pass, and a live read of each radio with the owner present SHALL equal a read with the release before the switchover; no live write SHALL be enabled by a switchover: `LIVE_WRITE_RADIOS` keeps its value, and the two write conditions of `AGENTS.md` are shown again on the kit's write path before the first live write.

Tests: crates/jayt-core/tests/protocol.rs, crates/jayt-core/tests/session.rs

#### Scenario: A fixture replays frame-identical
- **WHEN** a protocol fixture is replayed after S2
- **THEN** the frames are identical to the recorded ones
