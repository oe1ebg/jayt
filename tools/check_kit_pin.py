#!/usr/bin/env python3
"""Kit pin (SPEC R23, ADR 0020): every reference to the kit (rigpack) names the one commit of tools/kit_pin.json.

    uv run tools/check_kit_pin.py [--root DIR]

Checked: every Cargo.toml (a dependency on the kit repository must carry `rev` equal to the pinned commit and no
`branch` or `tag`), Cargo.lock (every kit source ends in the pinned commit), every package.json and pnpm-lock.yaml (a
reference to the kit repository must end in `#<pinned commit>`), and every `path` dependency of a Cargo.toml (it must
stay inside the repository: no sibling checkout of the kit, no copy outside). Exits 0 when everything matches, 1 with
one line per offending file and reference otherwise.
"""
import argparse
import json
import os
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
HEX40 = re.compile(r'^[0-9a-f]{40}$')
SKIP_DIRS = {'.git', 'target', 'node_modules', '.cache', '.venv', 'site', 'coverage', '.factory-qa', 'dist', 'pkg'}
PIN_KEYS = {'repository', 'rev', 'tag'}
DEP_KEYS = {'dependencies', 'devDependencies', 'peerDependencies', 'optionalDependencies', 'overrides', 'resolutions',
            'pnpm'}
BARE_PATH = re.compile(r'^(\.{1,2}[/\\]|/|~|[A-Za-z]:[/\\])')


def slug(url):
    """`owner/repo` of a repository URL or shorthand, lower case, without `.git`; None when it has no such part."""
    u = url.strip().lower()
    u = re.sub(r'^(git\+)?(https?|ssh|git)://([^@/]+@)?', '', u)
    u = re.sub(r'^(github:|git@github\.com:)', 'github.com/', u)
    u = re.sub(r'[?#].*$', '', u)
    u = re.sub(r'\.git$', '', u).strip('/')
    parts = u.split('/')
    if parts and '.' in parts[0]:
        parts = parts[1:]
    return '/'.join(parts[:2]) if len(parts) >= 2 else None


def load_pin(root):
    path = root / 'tools' / 'kit_pin.json'
    try:
        pin = json.loads(path.read_text(encoding='utf-8'))
    except (OSError, ValueError) as e:
        return None, ['tools/kit_pin.json: cannot read: %s' % e]
    problems = []
    if not isinstance(pin, dict) or set(pin) != PIN_KEYS:
        problems.append('tools/kit_pin.json: keys must be exactly repository, rev and tag')
        return None, problems
    if not (isinstance(pin['rev'], str) and HEX40.match(pin['rev'])):
        problems.append('tools/kit_pin.json: rev %r is not a full 40-hex commit' % (pin['rev'],))
    if not (isinstance(pin['repository'], str) and slug(pin['repository'])):
        problems.append('tools/kit_pin.json: repository %r is not a repository URL' % (pin['repository'],))
    if pin['tag'] is not None and not (isinstance(pin['tag'], str) and pin['tag']):
        problems.append('tools/kit_pin.json: tag must be null or a non-empty string')
    return (None if problems else pin), problems


def files_named(root, names):
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames[:] = [d for d in dirnames if d not in SKIP_DIRS]
        for f in filenames:
            if f in names:
                yield pathlib.Path(dirpath) / f


def units(text):
    """The inline tables `{ ... }` of a dependency list and the bodies of `[section]` tables, as text units."""
    out = [m.group(0) for m in re.finditer(r'\{[^{}\n]*\}', text)]
    sections = re.split(r'^\[', text, flags=re.M)
    out.extend(s for s in sections[1:])
    return out


def key(unit, name):
    m = re.search(r'(?:^|[\s{,])%s\s*=\s*"([^"]*)"' % re.escape(name), unit)
    return m.group(1) if m else None


def check_cargo_toml(path, rel, pin, root):
    text = path.read_text(encoding='utf-8')
    problems = []
    kit = slug(pin['repository'])
    kname = kit.split('/')[1]
    for u in units(text):
        git = key(u, 'git')
        if git is not None and slug(git) != kit and 'rigpack' in git.lower():
            problems.append('%s: kit reference %r is not the pinned repository %s' % (rel, git, pin['repository']))
        if git is not None and slug(git) == kit:
            if git != pin['repository']:
                problems.append('%s: kit reference %r is not the pinned repository URL' % (rel, git))
            rev = key(u, 'rev')
            if rev != pin['rev']:
                problems.append('%s: kit reference has rev %r, the pin is %s' % (rel, rev, pin['rev']))
            for k in ('branch', 'tag'):
                if key(u, k) is not None:
                    problems.append('%s: kit reference uses %s = %r; only rev is allowed' % (rel, k, key(u, k)))
        p = key(u, 'path')
        if p is not None:
            if git is not None and slug(git) == kit:
                problems.append('%s: kit reference has path = %r; only git and rev are allowed' % (rel, p))
            target = (path.parent / p).resolve()
            try:
                target.relative_to(root.resolve())
            except ValueError:
                problems.append('%s: path dependency %r lies outside the repository' % (rel, p))
            if kname in p.lower():
                problems.append('%s: path dependency %r names the kit' % (rel, p))
        pkg = key(u, 'package')
        if p is not None and pkg is not None and kname in pkg.lower():
            problems.append('%s: kit crate %r (package) is a path dependency %r' % (rel, pkg, p))
        head = re.match(r'([^\]\n]*)\]', u)
        if p is not None and head and kname in head.group(1).lower():
            problems.append('%s: kit crate [%s] is a path dependency' % (rel, head.group(1)))
    for m in re.finditer(r'^\s*([A-Za-z0-9_.-]+)\s*=\s*\{[^}\n]*\bpath\s*=\s*"[^"]*"', text, flags=re.M):
        if kname in m.group(1).lower():
            problems.append('%s: kit crate %s is a path dependency' % (rel, m.group(1)))
    return list(dict.fromkeys(problems))  # an inline table is seen inside its section, too


def check_cargo_lock(path, rel, pin):
    problems = []
    kit = slug(pin['repository'])
    for m in re.finditer(r'^source = "git\+([^"]+)"', path.read_text(encoding='utf-8'), flags=re.M):
        src = m.group(1)
        if slug(src) != kit:
            continue
        frag = src.split('#', 1)[1] if '#' in src else ''
        if frag != pin['rev']:
            problems.append('%s: kit source %r does not end in the pinned commit %s' % (rel, src, pin['rev']))
        q = re.search(r'\?(rev|branch|tag)=([^#]*)', src)
        if q and (q.group(1) != 'rev' or q.group(2) != pin['rev']):
            problems.append('%s: kit source %r is not a rev reference to the pinned commit' % (rel, src))
    return problems


def check_package_json(path, rel, pin):
    problems = []
    kit = slug(pin['repository'])
    try:
        data = json.loads(path.read_text(encoding='utf-8'))
    except ValueError as e:
        return ['%s: not JSON: %s' % (rel, e)]

    def walk(node):
        if isinstance(node, dict):
            for v in node.values():
                yield from walk(v)
        elif isinstance(node, str):
            yield node

    def dep_values(node, inside=False):
        if isinstance(node, dict):
            for k, v in node.items():
                yield from dep_values(v, inside or k in DEP_KEYS)
        elif isinstance(node, str) and inside:
            yield node

    for v in dep_values(data):
        s = v.strip()
        if BARE_PATH.match(s) and kit.split('/')[1] in s.lower():
            problems.append('%s: kit reference %r is a path; only the pinned git commit is allowed' % (rel, v))

    for v in walk(data):
        m = re.match(r'(link|file|portal):(.*)$', v.strip(), flags=re.I)
        if m and kit.split('/')[1] in m.group(2).lower():
            problems.append('%s: kit reference %r is a path; only the pinned git commit is allowed' % (rel, v))
            continue
        if slug(v) == kit and re.search(r'(^|[/:@+])' + re.escape(kit.split('/')[1]), v.lower()):
            frag = v.split('#', 1)[1] if '#' in v else ''
            if frag != pin['rev']:
                problems.append('%s: kit reference %r does not end in #%s' % (rel, v, pin['rev']))
    return problems


def check_pnpm_lock(path, rel, pin):
    problems = []
    kit = slug(pin['repository'])
    for n, line in enumerate(path.read_text(encoding='utf-8').splitlines(), 1):
        if kit.split('/')[1] not in line.lower() or kit.split('/')[0] not in line.lower():
            continue
        hexes = re.findall(r'[0-9a-f]{40}', line)
        if pin['rev'] not in hexes or any(h != pin['rev'] for h in hexes):
            problems.append('%s:%d: kit reference does not name only the pinned commit: %s' % (rel, n, line.strip()))
    return problems


def check(root):
    """The list of problems of the tree at `root` (empty: the check passes)."""
    root = pathlib.Path(root)
    pin, problems = load_pin(root)
    if pin is None:
        return problems
    for p in files_named(root, {'Cargo.toml', 'Cargo.lock', 'package.json', 'pnpm-lock.yaml'}):
        rel = p.relative_to(root).as_posix()
        if p.name == 'Cargo.toml':
            problems += check_cargo_toml(p, rel, pin, root)
        elif p.name == 'Cargo.lock':
            problems += check_cargo_lock(p, rel, pin)
        elif p.name == 'package.json':
            problems += check_package_json(p, rel, pin)
        else:
            problems += check_pnpm_lock(p, rel, pin)
    return problems


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('--root', default=str(ROOT))
    args = ap.parse_args(argv)
    problems = check(args.root)
    for p in problems:
        print(p)
    print('kit pin: %d problem(s)' % len(problems))
    return 1 if problems else 0


if __name__ == '__main__':
    sys.exit(main())
