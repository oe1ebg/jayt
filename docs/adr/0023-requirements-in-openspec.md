# 23. The requirements live in OpenSpec

**Status:** proposed
**Date:** 2026-12-31

## Context

The requirements R1 to R27 sit in one table in the old requirements file, next to the charter (goals, non-goals, glossary, risks, milestones and the build handoff). The decision log was a second file. This has three weak points:

- A change of behaviour has no place of its own. Its proposal, its design and its tasks live in an issue, a PR body or a run log, and they are gone from the tree after the merge.
- One file mixes rules that a test checks with text about the project. A reader cannot tell which part is a requirement.
- Nothing checks the form of a requirement, or that it names the tests that prove it.

OpenSpec keeps requirements as capabilities in `openspec/specs/<capability>/spec.md` and each change as a folder with a proposal, a design, tasks and the delta of the requirements. An archived change stays in the tree. A CLI validates the files. rigpack made this move in its ADR 0051; jayt follows it in its own words.

In jayt the word "spec" already means the radio spec: `spec/`, `tools/spec_check.py`, `just spec` and the CI step "spec". That name must not be used for anything else.

## Decision drivers

- A rule of behaviour is stated once, in one place, with the tests that prove it.
- A change of behaviour leaves a record: why, how and what was built.
- Hard-to-reverse decisions stay in ADRs (ADR 0001). No second record for them.
- The tool is pinned and sends nothing out. CI needs no network beyond `pnpm install`.
- No existing name changes. The two meanings of "spec" never meet.

## Considered options

1. **Keep the table in one file.** Nothing changes. The weak points above stay.
2. **OpenSpec only for the requirements of behaviour, the old file kept for the rest.** Two homes for requirements.
3. **OpenSpec for everything.** One capability per requirement R1 to R27. The charter goes to one free-form file. The old file is removed.

## Decision

Option 3.

- The requirements live in OpenSpec capabilities `openspec/specs/<capability>/spec.md`, one capability per requirement R1 to R27.
- A rule has the ID `R<n>.<m>`. `R<n>` is the old requirement number, and it is never renumbered. `<m>` counts the rules of the capability.
- The charter (status line, goals, non-goals, context, design, constraints, glossary, risks, assumptions, open questions, plan, build handoff and verification) moves to the free-form file `openspec/project.md`. OpenSpec does not read that file.
- The decision log moves to `openspec/notes.md`. It stays append-only.
- ADRs stay the record of hard-to-reverse decisions. The `design.md` of a change links the ADR and never restates it.
- Naming: OpenSpec is always called "the requirements". The recipes are `just reqs` and `just reqs-validate`. The test file is `tools/tests/test_requirements.py`. Nothing that exists is renamed.
- The CLI `@fission-ai/openspec` is a dev dependency of the private workspace package `tools/reqs`, pinned to an exact version. It runs through `just reqs`, with `OPENSPEC_TELEMETRY=0` and `DO_NOT_TRACK=1`. `tools/ci.sh` validates inside its javascript step, which is the only step with `node_modules`.
- The house rules sit in `openspec/config.yaml` and are checked without Node by `tools/tests/test_requirements.py`: each rule has `SHALL` and a scenario with WHEN and THEN, and exactly one `Tests:` line that names existing paths or says `no test`. A capability of the tiered requirements (R9 to R15, R17, R18) names tests of both tiers (R22).
- A change of behaviour is an OpenSpec change `openspec/changes/<issue>-<slug>/`, archived in the same pull request that builds it. A refactor, a tooling, CI or docs change needs none.

## Consequences

- Good: each requirement has an ID, a scenario and named tests, and a check enforces this.
- Good: the proposal, the design and the tasks of a change stay in the tree after the merge.
- Bad: a new dev dependency, and a node install is needed to validate the requirements. The house-rule test runs without it.
- The move is built in the pull request of this ADR: 27 capabilities, the charter, the log, the references in `AGENTS.md`, `README.md`, the docs, code comments and tests, and the removal of the old files. The archived change `openspec/changes/archive/2026-12-31-baseline/` maps every sentence of the old rows to its rule ID and lists where the old text and the code differ.
- Open: the factory descriptor `.archon/factory.json` is a protected path that still names the old file. The owner changes `spec_files` and `requirement_pattern` in a separate pull request before the next factory run in this repository.
- Accepted ADRs that name the old files keep their wording as history.
