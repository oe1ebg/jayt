# kit-defects Specification

## Purpose

Kit defects go to the kit (SPEC R26): how jayt handles a defect, gap or unclear contract of rigpack.

## Requirements

### Requirement: R26.1 Report and fix in the kit
A defect, a missing feature or an unclear contract of rigpack that jayt work finds SHALL be reported as an issue on the rigpack repository and fixed there; jayt then moves its pin (R23). jayt SHALL NOT copy, patch or shim kit code.

Tests: no test

#### Scenario: A kit defect
- **WHEN** jayt work finds a kit defect
- **THEN** an issue is filed on rigpack, the pin moves after the fix, and no kit code is patched in jayt

### Requirement: R26.2 Stop and deliver
The work that hit the defect SHALL stop at it and deliver what is complete; a workaround SHALL be allowed only in a Yaesu pack and only when the cause is a Yaesu fact, not a kit fault.

Tests: no test

#### Scenario: Workaround limits
- **WHEN** a defect has a workaround
- **THEN** the workaround is allowed only in a Yaesu pack for a Yaesu fact

### Requirement: R26.3 Factory runs
A factory run cannot open issues: it SHALL write each finding to its PR body (section "Kit findings") and to `openspec/notes.md`, with the kit commit, the smallest synthetic reproduction and the expected behaviour, in generic words (no Yaesu fact that the data policy or the kit's "no real radio facts" rule forbids); the coordinating session files the issue and adds its number to the notes entry.

Tests: no test

#### Scenario: A finding in a factory run
- **WHEN** a factory run finds a kit defect
- **THEN** the PR body and `openspec/notes.md` record it with the kit commit and a synthetic reproduction

### Requirement: R26.4 Acceptance
Every "Kit findings" entry in a merged PR SHALL have a rigpack issue number in `openspec/notes.md`, or be recorded there as documented kit behaviour that the owner accepted, with the date; a grep for patched or copied kit modules (file names of the kit's crates under `crates/` or `packages/`) SHALL find none after S3; every pin change SHALL name the kit issues it resolves.

Tests: no test

#### Scenario: A merged finding
- **WHEN** a PR with a kit finding is merged
- **THEN** `openspec/notes.md` holds its rigpack issue number or the dated acceptance
