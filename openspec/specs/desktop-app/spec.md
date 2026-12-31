# desktop-app Specification

## Purpose

The desktop app (SPEC R17): apps/desktop, a Tauri 2 application with the shared front end and the core and serial code as Tauri commands.

## Requirements

### Requirement: R17.1 Tauri 2 with commands
The desktop app `apps/desktop` (Tauri 2) SHALL use the `packages/ui` front end, and its Rust side (core and serial) SHALL provide Tauri commands with progress events (`list_ports`, `identify`, `read`, `write_plan`, `write`) and native open and save.

Tests: apps/desktop/src-tauri/src/commands_tests.rs, apps/desktop/src-tauri/tests/replay.rs, apps/desktop/tests/integration/readflow.test.ts

#### Scenario: A read emits progress
- **WHEN** `read` runs against a scripted radio
- **THEN** progress events are emitted and the image equals the expected one

### Requirement: R17.2 Write flow
The write flow SHALL show the dry-run plan and SHALL need typed confirmation.

Tests: apps/desktop/src-tauri/src/commands/write_tests.rs, apps/desktop/src-tauri/tests/replay_write.rs, apps/desktop/tests/integration/writeflow.test.ts

#### Scenario: No confirmation
- **WHEN** a write is requested without the typed confirmation
- **THEN** it is refused and nothing is sent

### Requirement: R17.3 Bundles
The app SHALL build on Linux (AppImage, deb), macOS (dmg) and Windows (msi, nsis) in CI.

Tests: apps/desktop/src-tauri/tests/config.rs, tools/tests/test_app_build_scripts.py

#### Scenario: Bundle targets are configured
- **WHEN** the Tauri configuration is read
- **THEN** it lists the bundle formats of the three systems

### Requirement: R17.4 Driver test and live read
A Tauri driver test SHALL run the R15 flow, and a live read with the owner SHALL equal a `jayt read` of the same state.

Tests: apps/desktop/tests/e2e/flow.test.ts, apps/desktop/src-tauri/tests/e2e_hook.rs

#### Scenario: The driver runs the flow
- **WHEN** the desktop e2e tier is run
- **THEN** the R15 flow passes in the app
