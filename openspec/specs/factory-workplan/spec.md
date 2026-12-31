# factory-workplan Specification

## Purpose

The workplan as issues, built by the factory (SPEC R27): how the work of R23 to R25 is requested and delivered.

## Requirements

### Requirement: R27.1 One issue per run
The work of R23 to R25 SHALL be delivered by the `radio-cps-factory` workflow (`rcf-deliver`), one issue per run; an issue SHALL be a complete request: problem, scope, what is not in scope, requirement IDs, acceptance, the base to stack on, and the seed input (`seed=rigpack@<pinned SHA>`, `seed_paths`) when the run needs kit documents.

Tests: no test

#### Scenario: An issue is a request
- **WHEN** a workplan issue is pasted as a factory request
- **THEN** it holds no reference that the agents cannot read

### Requirement: R27.2 Factory policy
The factory policy (the descriptor `.archon/factory.json` over the pack's `product` profile, a protected path that only the owner changes) SHALL list `rigpack` in `seed_sources`, and its `protected_paths` and `safety_paths` SHALL follow the gate, session and write code to its new location before the switchover that moves it.

Tests: no test

#### Scenario: Paths follow the code
- **WHEN** a switchover moves the gate code
- **THEN** after it no entry of `protected_paths` or `safety_paths` names a path that no longer exists and the pack's gate data and write code are covered by them
