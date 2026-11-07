#!/usr/bin/env python3
"""Check docs/adr/: every NNNN-*.md is listed in README.md, has a Status line, and every
'superseded by NNNN' points at an existing ADR (SPEC R21)."""
import pathlib
import re
import sys

ADR = pathlib.Path(__file__).resolve().parents[1] / 'docs' / 'adr'
STATUS = re.compile(r'^\*\*Status:\*\*\s*(proposed|accepted|deprecated|superseded by (\d{4}))', re.M)


def main():
    files = sorted(p for p in ADR.glob('[0-9][0-9][0-9][0-9]-*.md') if p.name != '0000-template.md')
    index = (ADR / 'README.md').read_text(encoding='utf-8')
    numbers = {p.name[:4] for p in files}
    bad = 0
    for p in files:
        text = p.read_text(encoding='utf-8')
        if p.name not in index:
            print('%s: not listed in docs/adr/README.md' % p.name); bad += 1
        m = STATUS.search(text)
        if not m:
            print('%s: missing "**Status:** proposed|accepted|deprecated|superseded by NNNN"' % p.name); bad += 1
        elif m.group(2) and m.group(2) not in numbers:
            print('%s: superseded by %s, which does not exist' % (p.name, m.group(2))); bad += 1
        if not re.search(r'^\*\*Date:\*\*\s*\d{4}-\d{2}-\d{2}', text, re.M):
            print('%s: missing "**Date:** YYYY-MM-DD"' % p.name); bad += 1
    print('ADR index: %d file(s), %d problem(s)' % (len(files), bad))
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
