# repository-hygiene Specification

## Purpose

Repository hygiene (SPEC R20): the files every checkout holds, the data policy and the deny-list check.

## Requirements

### Requirement: R20.1 Standard files
The repository SHALL hold `AGENTS.md`, `README.md`, `.gitignore` (real-data extensions, vendor material, `.local/`), `docs/ARCHITECTURE.md`, `docs/SAFETY.md`, `conformance/README.md` and `spec/README.md`.

Tests: tools/tests/test_check_no_radio_data.py

#### Scenario: The files exist
- **WHEN** a fresh checkout is listed
- **THEN** each named file exists

### Requirement: R20.2 Deny-list grep
The deny-list grep of `AGENTS.md` SHALL run in CI with the list supplied as a CI secret, not a file.

Tests: tools/tests/test_check_deny_list.py

#### Scenario: A deny-listed word blocks
- **WHEN** a diff contains a word of the deny list
- **THEN** the check fails

### Requirement: R20.3 Clean tree and history
`git status` after a full build SHALL show nothing but intended files, and a `git log -p` grep for the deny list SHALL be empty.

Tests: no test

#### Scenario: Clean after a build
- **WHEN** a full build has run
- **THEN** `git status` shows nothing but intended files

### Requirement: R20.4 No real data needed
Every test SHALL pass with no real data present.

Tests: tools/tests/test_check_no_radio_data.py

#### Scenario: A radio file is refused
- **WHEN** a staged file is a real radio file outside `conformance/`
- **THEN** the content check blocks it

### Requirement: R20.5 The requirements live in OpenSpec
The requirements SHALL live in `openspec/specs` as one capability per requirement R1 to R27 with rule IDs `R<n>.<m>`, the charter in `openspec/project.md` and the decision log in `openspec/notes.md`; the old single-file requirements document and its notes file SHALL NOT exist (ADR 0023).

Tests: tools/tests/test_requirements.py

#### Scenario: The old files are gone
- **WHEN** the repository root is listed
- **THEN** the two old file names are absent and the three new locations exist
