# cli Specification

## Purpose

The command line tool (SPEC R11): the jayt binary with its subcommands, global options, exit codes and serial I/O.

## Requirements

### Requirement: R11.1 File subcommands
The CLI `crates/jayt-cli` (binary `jayt`) SHALL provide `detect`, `check`, `info`, `dump FILE REGION`, `diff OLD NEW` (named differences first, byte ranges for the rest), `export`, `import` and `convert`; `export` SHALL take `--format json|yaml` (JSON by default), and `import`, `convert` and `check` SHALL read JSON and YAML documents by content, never by file name.

Tests: crates/jayt-cli/tests/file_commands.rs, crates/jayt-cli/src/yaml_tests.rs

#### Scenario: YAML is read by content
- **WHEN** a YAML document with an unexpected file name is given to `import`
- **THEN** it is read as YAML

### Requirement: R11.2 Radio subcommands
The CLI SHALL provide `ports`, `identify` (allowlisted identity reads only), `read` (allowlist only; the image goes to `-o FILE` or, when stdout is not a terminal, to stdout; the protocol opt-ins as flags), `write` (dry run default; `--live --backup-dir DIR` plus typed confirmation), `capture decode` and `mcp`.

Tests: crates/jayt-cli/src/radio_tests.rs, crates/jayt-cli/tests/radio.rs, crates/jayt-cli/tests/write.rs

#### Scenario: Read to stdout
- **WHEN** `jayt read` runs against a fake radio and stdout is not a terminal
- **THEN** the image goes to stdout

### Requirement: R11.3 Output and exit codes
The CLI SHALL have a global `--json` for machine-readable output and the exit codes 0 ok, 1 errors or findings, 2 usage, 3 written but the read-back differs, and 4 refused by a safety gate before anything was sent.

Tests: crates/jayt-cli/tests/cli.rs, crates/jayt-cli/tests/write.rs

#### Scenario: A refusal exits 4
- **WHEN** a write is refused by a safety gate
- **THEN** the exit code is 4 and nothing was sent

### Requirement: R11.4 Serial I/O
Serial I/O SHALL go through `crates/jayt-serial` (the `serialport` crate).

Tests: crates/jayt-serial/tests/transcripts.rs

#### Scenario: Serial code is in one crate
- **WHEN** the CLI opens a port
- **THEN** it uses the transport of `jayt-serial`

### Requirement: R11.5 Tests per subcommand
Every subcommand SHALL have an integration test against fixtures and the fake radios.

Tests: crates/jayt-cli/tests/cli.rs, crates/jayt-cli/tests/file_commands.rs, crates/jayt-cli/tests/radio.rs, crates/jayt-cli/tests/mcp.rs, crates/jayt-cli/src/radio_tests.rs

#### Scenario: A subcommand is covered
- **WHEN** the integration tests of `jayt-cli` run
- **THEN** each subcommand runs against a fixture or a fake radio

### Requirement: R11.6 Dry run and backup directory
`jayt write` without `--live` SHALL send nothing, and with `--live` and no `--backup-dir` it SHALL refuse.

Tests: crates/jayt-cli/tests/write.rs, crates/jayt-cli/src/write_tests.rs

#### Scenario: No live flag
- **WHEN** `jayt write` runs without `--live`
- **THEN** no frame is sent

#### Scenario: No backup directory
- **WHEN** `jayt write --live` runs without `--backup-dir`
- **THEN** it refuses
