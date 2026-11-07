# 11. Repository tooling: uv scripts, pre-commit hooks, a Justfile

**Status:** accepted
**Date:** 2026-11-07

## Context
The spec tooling (`tools/*.py`) runs through uv. Several checks must run before every commit (deny-list grep of the staged diff, spec check, fixture regeneration, action pins, ADR index), and a handful of recurring tasks (build the docs, regenerate fixtures, run both test tiers) need one obvious entry point for people and agents.
## Decision drivers
- One definition of each check, shared by the commit hook, `tools/ci.sh` and CI.
- No new runtime dependency of the libraries; developer tools only.
- Works the same on Linux, macOS and Windows (Git Bash).
## Considered options
1. Hand-written `.git/hooks` scripts and shell aliases (not versioned, drift between machines).
2. `pre-commit` (run via `uvx pre-commit`) with **local** hooks only, each calling the existing `tools/*.py`; a `Justfile` (`just`) as the runbook for recurring tasks, each recipe a one-liner over `uv run`, `cargo` or `pnpm`.
3. A Makefile (no Windows without extra tooling; tab/escaping pitfalls).
## Decision
Option 2. `.pre-commit-config.yaml` holds only `repo: local` hooks (no third-party hook repositories, so nothing to pin); `tools/ci.sh` stays the CI entry point and `just ci` calls it. The deny-list hook fails when `JAYT_DENY_LIST` is unset, so a commit without the list loaded is blocked rather than silently unchecked.
## Consequences
- Good: `just` lists every task; `uvx pre-commit install` once per clone enforces the commit checks.
- Bad: two developer tools to install (`just`, and `pre-commit` through uv).
- Follow-ups: when Rust/JS workspaces exist, add their format/lint hooks as further local hooks.
