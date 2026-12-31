# web-tool Specification

## Purpose

The web tool (SPEC R18): apps/web phase 2, a WebSerial transport that reads first and then writes behind the same gates as the CLI and the desktop app.

## Requirements

### Requirement: R18.1 WebSerial read and write
The web tool (`apps/web`, phase 2) SHALL have a WebSerial transport, read first, then write behind the same gates as R11 and R17: plan, confirmation, backup download before writing, and read-back.

Tests: apps/web/tests/unit/webwrite.test.ts, apps/web/tests/integration/webradio-replay.test.ts, apps/web/tests/integration/writeFlow.ftx1.test.ts, apps/web/tests/integration/webwrite-refused.test.ts

#### Scenario: A refused write
- **WHEN** a write is started without the backup download or the confirmation
- **THEN** the web tool refuses it before any frame is sent

### Requirement: R18.2 Browser support
The web tool SHALL support Chromium-based browsers only, with a documented driver requirement per OS.

Tests: no test

#### Scenario: Documented requirement
- **WHEN** the web tool's README is read
- **THEN** it names the browsers and the driver requirement per OS

### Requirement: R18.3 Fake radio and live read
A fake-radio test through a WebSerial mock SHALL pass, and a live read with the owner SHALL equal `jayt read`.

Tests: apps/web/tests/integration/webradio-replay.test.ts, apps/web/tests/unit/webRadio.test.ts

#### Scenario: Replay through the mock
- **WHEN** a recorded read is replayed through the WebSerial mock
- **THEN** the image equals the expected one
