#!/usr/bin/env python3
"""Check .github/workflows/actions.lock with the pinned gh-actions-lock binary (ADR 0016).

    uv run tools/check_action_lock.py            offline: every `uses:` of every workflow has a lock entry (--verify-local)
    uv run tools/check_action_lock.py --online   also ask GitHub: each pinned commit belongs to its repository and is
                                                 reachable from the recorded tag, owner and repository ids unchanged (--verify)
    uv run tools/check_action_lock.py --write    regenerate the lock after a workflow change (`just lock-actions`); needs a token

The binary is the release pinned by version and sha256 in tools/build_deps.json (`gh_actions_lock`), fetched by
tools/fetch_build_deps.py; it always runs with --no-narrow, so it never rewrites our `owner/repo@<sha> # vX.Y.Z` pins.

Under --no-narrow the tool warns `sha-as-ref` for every pin of our form and has no option to silence it. That one
finding code is filtered out of the --json report; any other finding (any severity), a tool failure or an invalid
report fails the check. `--online` needs a token (GH_TOKEN/GITHUB_TOKEN or a `gh auth login`); without network or
credentials it is the caller's business to skip (tools/ci.sh does).
"""
import argparse
import json
import os
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
LOCK = ROOT / '.github' / 'workflows' / 'actions.lock'
IGNORED_CATEGORIES = frozenset({'sha-as-ref'})


def binary():
    """Path of the pinned binary (downloaded and sha256-checked on first use)."""
    sys.path.insert(0, str(ROOT / 'tools'))
    import fetch_build_deps
    return fetch_build_deps.fetch('gh_actions_lock')


def command(exe, online):
    return [str(exe), '--no-narrow', '--no-interactive', '--verify' if online else '--verify-local', '--json']


def workflow_texts(root=ROOT):
    return {p: p.read_bytes() for p in sorted((root / '.github' / 'workflows').glob('*.y*ml'))}


def write(exe, root=ROOT, run_=subprocess.run):
    """Regenerate the lock (network). The tool must not touch a workflow file: if it does, restore them and fail."""
    before = workflow_texts(root)
    env = dict(os.environ, GH_ACTIONS_LOCK_REPO_ROOT=str(root))
    r = run_([str(exe), '--no-narrow', '--no-interactive'], env=env, cwd=root)
    changed = [p for p, data in before.items() if not p.exists() or p.read_bytes() != data]
    for p in changed:
        p.write_bytes(before[p])
    if changed:
        print('gh-actions-lock changed %s; restored (it must never rewrite our pins)' % ', '.join(p.name for p in changed))
        return 1
    return r.returncode


def run(exe, online, root=ROOT, run_=subprocess.run):
    env = dict(os.environ, GH_ACTIONS_LOCK_REPO_ROOT=str(root))
    return run_(command(exe, online), capture_output=True, text=True, encoding='utf-8', env=env, cwd=root)


def judge(returncode, stdout, stderr=''):
    """(problems, ignored count) for one run of the tool; problems is a list of printable lines."""
    try:
        report = json.loads(stdout)
    except ValueError:
        return ['gh-actions-lock exit %d, no JSON report: %s' % (returncode, (stderr or stdout).strip()[:500])], 0
    problems, ignored = [], 0
    for f in report.get('findings') or []:
        if f.get('category') in IGNORED_CATEGORIES:
            ignored += 1
            continue
        problems.append('%s: %s [%s, %s]: %s%s' % (
            f.get('workflow', '?'), f.get('dependency', '?'), f.get('category', '?'), f.get('severity', '?'),
            f.get('detail', ''), ' (%s)' % f['remediation'] if f.get('remediation') else ''))
    if not report.get('valid', False) and not problems:
        problems.append('gh-actions-lock reports the lock as not valid, without a finding')
    if returncode != 0 and not problems:
        problems.append('gh-actions-lock exit %d: %s' % (returncode, stderr.strip()[:500]))
    return problems, ignored


def main(argv=None, binary_=None, run_=subprocess.run):
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('--write', action='store_true', help='regenerate the lock (network, token), then check it offline')
    ap.add_argument('--online', action='store_true', help='verify against GitHub (needs a token); default is offline')
    a = ap.parse_args(argv)
    if a.write:
        rc = write((binary_ or binary)(), run_=run_)
        if rc:
            return rc
    elif not LOCK.is_file():
        print('%s is missing: run `just lock-actions`' % LOCK.relative_to(ROOT))
        return 1
    exe = (binary_ or binary)()
    r = run(exe, a.online, run_=run_)
    problems, ignored = judge(r.returncode, r.stdout, r.stderr)
    for p in problems:
        print(p)
    print('action lock (%s): %d problem(s); %d sha-as-ref warning(s) ignored (our pin form, ADR 0016)' % (
        'online' if a.online else 'offline', len(problems), ignored))
    if problems:
        print('fix: `just lock-actions` regenerates .github/workflows/actions.lock (never edit it by hand)')
    return 1 if problems else 0


if __name__ == '__main__':
    sys.exit(main())
