#!/usr/bin/env python3
"""Fetch the pinned build-time dependencies of tools/build_deps.json into .cache/build-deps/ (ADR 0012).

    uv run tools/fetch_build_deps.py            fetch what is missing (entries not marked ci_only), verify every sha256
    uv run tools/fetch_build_deps.py --path mermaid   print the local path of one dependency (fetching it if needed)

A cached file is reused when its sha256 matches; a download whose sha256 differs is deleted and is an error.
An entry with `platforms` (a release binary per OS and CPU, e.g. gh_actions_lock) is fetched for this machine only
and made executable.
"""
import argparse
import hashlib
import json
import pathlib
import platform
import stat
import sys
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parents[1]
DEPS = json.loads((ROOT / 'tools' / 'build_deps.json').read_text(encoding='utf-8'))
CACHE = ROOT / '.cache' / 'build-deps'


def sha256(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()


def platform_key(system=None, machine=None):
    """`darwin-arm64`, `linux-amd64`, `windows-amd64`: the key of a per-platform entry for this machine."""
    system = (system or platform.system()).lower()
    machine = (machine or platform.machine()).lower()
    arch = {'x86_64': 'amd64', 'amd64': 'amd64', 'arm64': 'arm64', 'aarch64': 'arm64'}.get(machine, machine)
    return '%s-%s' % (system, arch)


def entry(name, key=None, deps=None):
    """The `file`/`url`/`sha256` entry of a dependency: the entry itself, or for one with `platforms` the one of this machine."""
    d = (deps or DEPS)[name]
    if 'platforms' not in d:
        return d
    key = key or platform_key()
    if key not in d['platforms']:
        raise SystemExit('%s has no pinned download for %s (pinned: %s)' % (name, key, ', '.join(sorted(d['platforms']))))
    return d['platforms'][key]


def fetch(name, key=None, deps=None):
    d = entry(name, key, deps)
    p = CACHE / d['file']
    if p.is_file() and sha256(p) == d['sha256']:
        if 'platforms' in (deps or DEPS)[name]:
            p.chmod(p.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        return p
    CACHE.mkdir(parents=True, exist_ok=True)
    tmp = p.with_suffix(p.suffix + '.part')
    with urllib.request.urlopen(d['url'], timeout=60) as r:
        tmp.write_bytes(r.read())
    got = sha256(tmp)
    if got != d['sha256']:
        tmp.unlink()
        raise SystemExit('%s: sha256 %s does not match the pin %s' % (d['url'], got, d['sha256']))
    tmp.replace(p)
    if d.get('executable', 'platforms' in (deps or DEPS)[name]):
        p.chmod(p.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    return p


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('--path', metavar='NAME', help='print the local path of one dependency')
    a = ap.parse_args(argv)
    if a.path:
        print(fetch(a.path))
        return 0
    for name in sorted(k for k in DEPS if not k.startswith('_') and ('file' in DEPS[k] or 'platforms' in DEPS[k])
                       and not DEPS[k].get('ci_only')):
        print('%s %s: %s' % (name, DEPS[name]['version'], fetch(name).relative_to(ROOT)))
    return 0


if __name__ == '__main__':
    sys.exit(main())
