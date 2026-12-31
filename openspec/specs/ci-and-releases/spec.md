# ci-and-releases Specification

## Purpose

CI and releases (SPEC R19): the GitHub Actions workflows, SHA pinning of actions, and the release flow to GitHub Releases and GitHub Packages.

## Requirements

### Requirement: R19.1 ci.yml
The workflow `ci.yml` SHALL run on every PR: build, lint, unit tests, spec checks, fixture regeneration check, docs build and link check, ADR index check, the oracle deny-list grep on Ubuntu, and the unit tier on Windows in parallel; on a push to `main` it SHALL run on Ubuntu only.

Tests: no test

#### Scenario: A pull request runs the checks
- **WHEN** a pull request is opened
- **THEN** the workflow runs the listed checks on Ubuntu and the unit tier on Windows

### Requirement: R19.2 integration.yml
The workflow `integration.yml` SHALL run the integration tier of R22: Ubuntu and Windows nightly and all three OSes weekly, each OS skipped when it already ran on the same commit; all three OSes on demand via `workflow_dispatch` and on PRs labelled `full-ci`; PRs to `main` get its Ubuntu leg once the integration tier holds tests beyond the unit tier.

Tests: tools/tests/test_ci_plan.py

#### Scenario: An OS that already ran is skipped
- **WHEN** an OS has already run on the same commit
- **THEN** the plan skips it

### Requirement: R19.3 docs.yml and release.yml
The workflow `docs.yml` SHALL build the generated site, upload it as a workflow artifact and publish it to GitHub Pages when the repository variable `PAGES_ENABLED` is set; the workflow `release.yml` SHALL be tag-driven and SHALL build the `jayt` binaries, wheels, npm tarball and Tauri bundles to GitHub Releases and GitHub Packages.

Tests: tools/tests/test_release.py

#### Scenario: A tag builds the artefacts
- **WHEN** a release tag is pushed
- **THEN** the binaries, wheels, npm tarball and Tauri bundles are built and published

### Requirement: R19.4 Pinned actions and timeouts
Every action, GitHub-owned ones included, SHALL be pinned to a full commit SHA with the version in a comment; the repository SHALL allow only allowlisted actions; Dependabot SHALL keep the pins current (grouped, monthly while private); every job SHALL have a timeout.

Tests: tools/tests/test_check_action_pins.py, tools/tests/test_check_action_lock.py

#### Scenario: A tag instead of a SHA
- **WHEN** a workflow uses an action with a tag
- **THEN** a CI job fails because the `uses:` is not a 40-hex SHA

### Requirement: R19.5 No public registry
No public registry SHALL be used until the owner's go.

Tests: tools/tests/test_release.py

#### Scenario: Release targets
- **WHEN** a release is built
- **THEN** it goes to GitHub Releases and GitHub Packages only

### Requirement: R19.6 Release flow
A tagged build SHALL produce every artefact, `docs/RELEASING.md` SHALL describe the flow, and switching a registry SHALL be a one-line config change documented there.

Tests: tools/tests/test_release.py

#### Scenario: The flow is documented
- **WHEN** `docs/RELEASING.md` is read
- **THEN** it describes the flow and the one-line registry switch
