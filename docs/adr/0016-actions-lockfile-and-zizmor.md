# 16. Workflow lockfile (gh-actions-lock) next to SHA pins, and the zizmor workflow linter

**Status:** accepted (owner, 2026-11-12)
**Date:** 2026-11-12

## Context
Every action is pinned to a full commit SHA with a `# vX.Y.Z` comment, and `tools/check_action_pins.py` checks the form (SPEC R19). That check has three gaps:
- It does not look inside composite actions. Today `actions/upload-pages-artifact` calls `actions/upload-artifact@v4`, a floating tag.
- A SHA also matches a commit that exists only in a fork, because GitHub serves fork commits under the upstream name.
- Nothing checks the version comment.

GitHub ships workflow lockfiles (`.github/workflows/actions.lock`) and the `gh-actions-lock` tool (v0.4.1, released 2026-11-02, 0.x) that record every direct and transitive action with its commit, owner id and repository id, and verify them. The workflow linter zizmor (v1.32.0 is the first version that understands lockfiles) finds unsafe workflow patterns. The repository is private; CI minutes are limited (ADR 0008, SPEC.notes.md 2026-11-10). Issue #41.

## Decision drivers
- Close the transitive and impostor-commit gaps.
- Keep the visible SHA pins, the allowlist model and the existing pin check.
- Pin every new tool by version and sha256; no vendoring (ADR 0012).
- No new CI job, no new third-party action (each needs an allowlist entry from the owner).
- Checks that run offline in `tools/ci.sh` and in the pre-commit hooks.

## Considered options
1. A. Keep `owner/repo@<sha> # vX.Y.Z` and add the lock beside it; run the tool with `--no-narrow`, so it never rewrites our pins.
2. B. Move to tag form (`owner/repo@vX.Y.Z`) and let the lock be the pin record (the tool's default). This replaces the pin check and the R19 acceptance test, and hides the SHA in the workflow files.
3. C. Do nothing.

## Decision
Option A.
- `.github/workflows/actions.lock` is generated with `gh-actions-lock --no-narrow` (`just lock-actions`, `tools/check_action_lock.py --write`) and never edited by hand. The wrapper refuses a run that changes a workflow file.
- The tool is the release binary, pinned per platform by version and sha256 in `tools/build_deps.json` (`gh_actions_lock`) and fetched by `tools/fetch_build_deps.py`. `gh extension install` is not used: it checks no checksum.
- `tools/check_action_lock.py` runs `--verify-local` (offline) in `tools/ci.sh` and as a pre-commit hook, and `--verify` (online, `GITHUB_TOKEN` with `contents: read`) as one step of the Ubuntu job of `ci.yml`. The tool warns `sha-as-ref` for every pin of our form and cannot be told not to; the wrapper filters that one finding code and fails on every other finding.
- zizmor 1.32.0 is a dev dependency (`pyproject.toml`, exact `==`, hashes in `uv.lock`; Python 3.11 or newer). It runs over `.github/` in `tools/ci.sh` and as a pre-commit hook. `.github/zizmor.yml` holds the ignores, each for one rule and one file, with its reason.
- Not decided here: a Dependabot `cooldown`, and the repository policy "Require lockfile".

## Consequences
- Good: transitive actions are recorded and verified; a SHA from a fork or an orphaned commit is refused; the tag behind each version comment is checked; workflow patterns such as persisted checkout credentials and cache use in release jobs are linted.
- Bad: one more generated file, which two PRs that change `uses:` can conflict on (regenerate, never merge by hand); a 0.x tool whose JSON report and lock format may change (the pin limits this, a bump is a reviewed change); the `sha-as-ref` warning stays for ever; Dependabot's regeneration of the lock for the SHA form is not yet shown (the first Dependabot PR after this decides; fallback `just lock-actions`).
- Not covered by the lock: reusable workflows from other repositories (we use none); composite actions, which are locked only through the workflows that call them; container images; the `runs-on:` runner image.
- Follow-ups: the Dependabot cooldown and the "Require lockfile" policy (owner decisions); after the allowlist check on the first run with the lock (matching moves to the locked SHA), confirm the allowlist entries still match.
