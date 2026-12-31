# 8. Private release targets until the owner decides otherwise

**Status:** superseded by 0022
**Date:** 2026-11-06

## Context
The repository is private; the licence question and whether to publish are open.
## Decision drivers
- Build the real packages now; decide publication later.
## Considered options
1. Publish to crates.io, PyPI, npmjs from the start.
2. Publish only to GitHub Releases and GitHub Packages of the private repository.
## Decision
Option 2. Switching registries is a configuration change recorded in a new ADR when the owner decides.
## Consequences
- Good: nothing leaves the organisation by accident.
- Bad: consumers need a GitHub token to install packages meanwhile.
