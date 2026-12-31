# web-viewer Specification

## Purpose

The web viewer (SPEC R16): apps/web, a static site made of packages/ui and wasm.

## Requirements

### Requirement: R16.1 Static site
The web viewer `apps/web` SHALL be a static site made of `packages/ui` and wasm, with no server, working from `file://` and GitHub Pages.

Tests: apps/web/tests/integration/site.test.ts, apps/web/tests/unit/inline.test.ts

#### Scenario: Opened from file
- **WHEN** the built site is opened from `file://`
- **THEN** it loads without a server

### Requirement: R16.2 Reproducible build and end-to-end test
The build SHALL be reproducible, and the end-to-end test of R15 SHALL run against the built site.

Tests: apps/web/tests/integration/site.test.ts, packages/ui/tests/e2e/flow.spec.ts

#### Scenario: The e2e test uses the built site
- **WHEN** the end-to-end test of R15 is run
- **THEN** it opens the built `apps/web/dist/index.html`
