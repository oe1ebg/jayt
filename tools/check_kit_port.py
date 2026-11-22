#!/usr/bin/env python3
"""Frozen paths shared with the kit (ADR 0019): a commit that touches a path of tools/kit_frozen_paths.json needs a
`Kit-Port:` trailer.

    uv run tools/check_kit_port.py                  every non-merge commit of <merge-base with origin/main>..HEAD
    uv run tools/check_kit_port.py --base REF       every non-merge commit of REF..HEAD
    uv run tools/check_kit_port.py --commit-msg F   the staged files against the message in F (commit-msg hook)

Trailer values: `rigpack@<sha>` or `rigpack#<pr>` (the port), `pending` (the port follows; find them with
`git log --grep='^Kit-Port: pending'`), or `not-needed: <reason>` (the change is radio-specific).
Without history (a shallow clone, no origin/main) the range check is skipped with a note.
"""
import argparse
import fnmatch
import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
LIST = ROOT / 'tools' / 'kit_frozen_paths.json'
VALUE = re.compile(r'^(rigpack@[0-9a-f]{7,40}|rigpack#\d+|pending|not-needed: \S.*)$')


def frozen_paths(path=LIST):
    data = json.loads(path.read_text(encoding='utf-8'))
    return [p for layer in data['layers'] for p in layer['paths']]


def frozen_hits(files, patterns):
    return sorted(f for f in files if any(fnmatch.fnmatchcase(f, p) for p in patterns))


def trailer_problem(message):
    """None when the message has one valid Kit-Port trailer, else the reason."""
    paragraphs = [p for p in re.split(r'\n\s*\n', message.strip()) if p.strip()]
    lines = paragraphs[-1].splitlines() if len(paragraphs) > 1 else []
    values = [ln.split(':', 1)[1].strip() for ln in lines if ln.lower().startswith('kit-port:')]
    if not values:
        return 'no Kit-Port: trailer'
    bad = [v for v in values if not VALUE.match(v)]
    if bad:
        return 'Kit-Port: %r is not rigpack@<sha>, rigpack#<pr>, pending or "not-needed: <reason>"' % bad[0]
    return None


def git(*args):
    return subprocess.run(['git', *args], cwd=ROOT, capture_output=True, text=True, encoding='utf-8')


def check_range(base, patterns):
    """Problems of the non-merge commits in base..HEAD, or None when the history is not there."""
    if base is None:
        mb = git('merge-base', 'origin/main', 'HEAD')
        if mb.returncode != 0:
            return None
        base = mb.stdout.strip()
    revs = git('rev-list', '--no-merges', '%s..HEAD' % base)
    if revs.returncode != 0:
        return None
    problems = []
    for sha in revs.stdout.split():
        files = git('diff-tree', '--no-commit-id', '--name-only', '-r', sha).stdout.split()
        hits = frozen_hits(files, patterns)
        if hits:
            why = trailer_problem(git('log', '-1', '--format=%B', sha).stdout)
            if why:
                problems.append('%s: %s (touches %s)' % (sha[:9], why, ', '.join(hits)))
    return problems


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument('--base', help='check REF..HEAD instead of the merge base with origin/main')
    ap.add_argument('--commit-msg', metavar='FILE', help='check the staged files against this commit message')
    a = ap.parse_args(argv)
    patterns = frozen_paths()
    if a.commit_msg:
        staged = git('diff', '--cached', '--name-only').stdout.split()
        hits = frozen_hits(staged, patterns)
        why = trailer_problem(pathlib.Path(a.commit_msg).read_text(encoding='utf-8')) if hits else None
        if why:
            print('kit freeze: %s; the commit touches frozen paths: %s' % (why, ', '.join(hits)))
            print('see ADR 0019 and AGENTS.md "Code shared with rigpack"')
            return 1
        return 0
    problems = check_range(a.base, patterns)
    if problems is None:
        print('kit freeze: skipped, no history to compare (shallow clone or no origin/main)')
        return 0
    for line in problems:
        print(line)
    print('kit freeze: %d problem(s)' % len(problems))
    return 1 if problems else 0


if __name__ == '__main__':
    sys.exit(main())
