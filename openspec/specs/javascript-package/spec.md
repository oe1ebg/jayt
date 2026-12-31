# javascript-package Specification

## Purpose

The JavaScript package (SPEC R14): jayt on npm, built from the wasm crate and packages/jayt-js, with generated types and serial transports.

## Requirements

### Requirement: R14.1 Build and API
The JavaScript package `jayt` SHALL be built from `crates/jayt-wasm` (wasm-bindgen and wasm-pack) and `packages/jayt-js` with the same API as the other bindings, with TypeScript types generated from `spec/schema/`, and SHALL be ESM only.

Tests: packages/jayt-js/tests/unit/api.test.ts, packages/jayt-js/tests/unit/wasmPackages.test.ts

#### Scenario: The API matches
- **WHEN** the exported names are compared with the binding API contract
- **THEN** they are the same

### Requirement: R14.2 Transports
The package SHALL provide transports for WebSerial (browser) and `serialport` (Node, optional peer).

Tests: packages/jayt-js/tests/unit/webserial.test.ts, packages/jayt-js/tests/unit/node-serial.test.ts

#### Scenario: The Node peer is optional
- **WHEN** `serialport` is not installed
- **THEN** the package loads and only the Node transport is unavailable

### Requirement: R14.3 Conformance in Node and browser
`vitest` SHALL run the conformance harness in Node and in a headless browser.

Tests: packages/jayt-js/tests/integration/files.test.ts, packages/jayt-js/tests/integration/protocol.test.ts, packages/jayt-js/tests/browser/files.test.ts

#### Scenario: The corpus is replayed
- **WHEN** the integration project runs
- **THEN** the files and protocol sequences equal the expected results

### Requirement: R14.4 No runtime dependency
The package SHALL have no runtime dependency beyond the wasm.

Tests: packages/jayt-js/tests/unit/wasmPackages.test.ts

#### Scenario: Dependencies are empty
- **WHEN** the package manifest is read
- **THEN** it lists no runtime dependency
