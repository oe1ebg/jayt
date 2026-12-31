# mcp-server Specification

## Purpose

The MCP server (SPEC R12): jayt mcp over stdio with tool groups for files, lookup, radio read and radio write, gated by tier.

## Requirements

### Requirement: R12.1 Transport and file tools
`jayt mcp` SHALL run over stdio (Rust MCP SDK) and SHALL provide the file tools `file_detect`, `file_check`, `file_info`, `file_export`, `file_import`, `file_diff`, `file_dump`, `channels_get`, `channels_set`, `channels_delete`, `settings_get`, `settings_set` and `convert`.

Tests: crates/jayt-cli/src/mcp_tests.rs, crates/jayt-cli/tests/mcp.rs

#### Scenario: File tools pass the fixtures
- **WHEN** a conformance fixture is passed to a file tool through the MCP transport
- **THEN** the result is the expected one

### Requirement: R12.2 Lookup tools
The server SHALL provide the lookup tools `dict_lookup`, `dict_search`, `cat_describe`, `tones` and `spec_version`.

Tests: crates/jayt-cli/src/mcp_tests.rs

#### Scenario: A lookup tool answers
- **WHEN** `dict_lookup` is called for a menu key
- **THEN** the dictionary entry is returned

### Requirement: R12.3 Radio read tools
The server SHALL provide the radio read tools `radio_list_ports`, `radio_identify`, `radio_read`, `radio_get_setting` and `radio_get_channel`.

Tests: crates/jayt-cli/src/mcp_tests.rs, crates/jayt-cli/tests/mcp.rs

#### Scenario: A read tool uses the read path
- **WHEN** `radio_read` is called against a fake radio
- **THEN** only allowlisted frames reach the transport

### Requirement: R12.4 Radio write tools and tokens
The server SHALL provide the radio write tools `radio_write_plan` (returns a token), `radio_write` (needs the token), `radio_set_setting` and `radio_set_channels`. Every write tool SHALL be refused without a plan token, without `--backup-dir`, with a model mismatch, or outside `write_set`, before any frame reaches the transport.

Tests: crates/jayt-cli/src/mcp_write_tests.rs, crates/jayt-cli/tests/mcp.rs

#### Scenario: A write without a token
- **WHEN** `radio_write` is called without a plan token
- **THEN** the tool refuses before any frame reaches the transport

#### Scenario: A write tier without a backup directory
- **WHEN** `jayt mcp --allow-write` is started without `--backup-dir`
- **THEN** the server refuses to start, so no write tool can be called and no frame reaches the transport

#### Scenario: A model mismatch
- **WHEN** `radio_write_plan` is called with an image that carries the model code of another radio
- **THEN** the tool refuses, issues no plan token, and no frame reaches the transport

#### Scenario: A frame outside the write set
- **WHEN** `radio_write_plan` or `radio_set_setting` is called with an item or a frame that `write_set` does not admit
- **THEN** the tool refuses, issues no plan token, and no frame reaches the transport

### Requirement: R12.5 Tiers by flag
The default `--read-only` SHALL register no write tool; `--allow-write --backup-dir DIR` SHALL be the only way to get the write tools, and tool descriptions SHALL state their tier.

Tests: crates/jayt-cli/src/mcp_write_tests.rs, crates/jayt-cli/tests/mcp.rs

#### Scenario: Tools per flag
- **WHEN** the server is started with each flag set
- **THEN** a stdio test lists the tools of that tier

### Requirement: R12.6 Channel writes by block
`radio_set_channels` SHALL write only the changed image blocks of the memory-channel and info regions with the vendor's block write (within `write_set`); per-channel CAT set commands SHALL NOT be used unless the owner widens `write_set`.

Tests: no test

#### Scenario: Only changed blocks
- **WHEN** `radio_set_channels` changes one channel
- **THEN** only the image blocks of that channel are written, within `write_set`

### Requirement: R12.7 Operate tier and deny list
An `--allow-operate` tier for live CAT set commands (frequency, mode, and others) SHALL stay reserved and off, with no allowlist until the owner defines one; the deny list (`TX`, power-off, reset, firmware, VOX on) SHALL be fixed in the spec.

Tests: crates/jayt-cli/tests/mcp.rs, crates/jayt-core/src/protocol/gate/tests.rs

#### Scenario: The operate tier is off
- **WHEN** the server is started with `--allow-operate`
- **THEN** it registers no operate tool
