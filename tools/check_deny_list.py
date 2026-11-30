#!/usr/bin/env python3
"""Grep the tracked files (and, with --diff, the lines the staged diff adds) for the deny list of AGENTS.md.

The list itself is never stored in the repository: it comes from the environment variable
JAYT_DENY_LIST (newline- or |-separated regular expressions), set from the CI secret or from the
owner's local brief. A hit fails the check and prints file:line without the matched text's context
beyond the line itself.

A radio-cps-factory gate does not hand the list to project hooks: its leak filter has already checked every change of
the implementer against the deny lists, and it says so with RCF_DIFF_FILTERED=1. With that variable and no list, the
check notes it and passes. Without either, it fails as before. A list that is set is always checked.
"""
import os
import re
import subprocess
import sys


def patterns():
    raw = os.environ.get('JAYT_DENY_LIST', '')
    pats = [p.strip() for p in re.split(r'[\n|]', raw) if p.strip()]
    return [re.compile(p, re.I) for p in pats]


def added_lines(diff):
    """Only the lines a diff adds: removing denied text must never be blocked."""
    return '\n'.join(l[1:] for l in diff.splitlines() if l.startswith('+') and not l.startswith('+++'))


def tracked_files():
    out = subprocess.run(['git', 'ls-files', '-z'], check=True, capture_output=True).stdout
    return [f for f in out.decode().split('\0') if f]


def main():
    pats = patterns()
    if not pats:
        if os.environ.get('RCF_DIFF_FILTERED') == '1':
            print('deny list: JAYT_DENY_LIST is empty; the factory leak filter already checked this diff '
                  '(RCF_DIFF_FILTERED=1)', file=sys.stderr)
            return 0
        print('deny list: JAYT_DENY_LIST is empty, nothing checked', file=sys.stderr)
        return 2
    if '--diff' in sys.argv:
        text = subprocess.run(['git', 'diff', '--cached', '-U0'], check=True, capture_output=True).stdout.decode(errors='replace')
        sources = [('<staged diff>', added_lines(text))]
    else:
        sources = []
        for f in tracked_files():
            try:
                sources.append((f, open(f, encoding='utf-8', errors='replace').read()))
            except OSError:
                pass
    hits = 0
    for name, text in sources:
        for n, line in enumerate(text.splitlines(), 1):
            if any(p.search(line) for p in pats):
                print('%s:%d: deny-list hit' % (name, n))
                hits += 1
    print('deny list: %d hit(s)' % hits)
    return 1 if hits else 0


if __name__ == '__main__':
    sys.exit(main())
