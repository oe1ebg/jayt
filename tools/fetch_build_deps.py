#!/usr/bin/env python3
"""Fetch the pinned build-time dependencies of tools/build_deps.json into .cache/build-deps/ (ADR 0012).

    uv run tools/fetch_build_deps.py            fetch what is missing (entries not marked ci_only), verify every sha256
    uv run tools/fetch_build_deps.py --path mermaid   print the local path of one dependency (fetching it if needed)

A cached file is reused when its sha256 matches; a download whose sha256 differs is deleted and is an error.
An entry with `platforms` (a release binary per OS and CPU, e.g. gh_actions_lock) is fetched for this machine only
and made executable.
An entry with `archive` (binaryen: a tar.gz per platform) is unpacked to .cache/build-deps/<name>-<version>/ after its
sha256 matched and every member was vetted (no paths outside the directory, no links or special files); `--path` prints
the executable inside.
"""
import argparse
import hashlib
import json
import pathlib
import platform
import shutil
import stat
import sys
import tarfile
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


def download(url, dest):
    """Write the body of `url` to `dest` (module-level so tests can replace it)."""
    with urllib.request.urlopen(url, timeout=60) as r:
        dest.write_bytes(r.read())


def vet_members(tf, label):
    """Refuse the whole archive when any member could write outside the target directory or is not a plain file or directory.

    Runs over every member before anything is extracted. `label` names the archive in the error.
    """
    for m in tf.getmembers():
        name = m.name
        bad = None
        if not (m.isreg() or m.isdir()):
            bad = 'is a link or special file'
        elif not name or name.startswith('/') or '\\' in name or ':' in name:
            bad = 'is an absolute path, or has a backslash or drive letter'
        elif '..' in name.split('/'):
            bad = 'has a `..` component'
        if bad:
            raise SystemExit('%s: refused, member %r %s; nothing was unpacked' % (label, name, bad))


def unpack(archive, target, label):
    """Extract the vetted members of the tar.gz `archive` into the existing empty directory `target`."""
    base = target.resolve()
    with tarfile.open(archive, 'r:gz') as tf:
        vet_members(tf, label)
        for m in tf.getmembers():
            out = (base / m.name).resolve()
            if out != base and base not in out.parents:
                raise SystemExit('%s: refused, member %r resolves outside the target; nothing was unpacked' % (label, m.name))
        for m in tf.getmembers():
            out = base / m.name
            if m.isdir():
                out.mkdir(parents=True, exist_ok=True)
                continue
            out.parent.mkdir(parents=True, exist_ok=True)
            src = tf.extractfile(m)
            with open(out, 'wb') as f:
                shutil.copyfileobj(src, f)
            out.chmod(0o755 if m.mode & 0o111 else 0o644)


MARKER = '.archive-sha256'


def ensure_archive(name, key=None, deps=None):
    """Download, verify and unpack an `archive` dependency; return the path of its executable.

    The directory CACHE/<name>-<version>/ is built next to its final place and renamed into it, so a failed run
    leaves nothing usable. It is reused while its marker file holds the pinned sha256.
    """
    d = entry(name, key, deps)
    version = (deps or DEPS)[name]['version']
    dest = CACHE / ('%s-%s' % (name, version))
    exe = dest / d['executable']
    marker = dest / MARKER
    if exe.is_file() and marker.is_file() and marker.read_text(encoding='utf-8').strip() == d['sha256']:
        return exe
    CACHE.mkdir(parents=True, exist_ok=True)
    archive = CACHE / d['file']
    if not (archive.is_file() and sha256(archive) == d['sha256']):
        part = archive.with_suffix(archive.suffix + '.part')
        download(d['url'], part)
        got = sha256(part)
        if got != d['sha256']:
            part.unlink()
            raise SystemExit('%s: sha256 %s does not match the pin %s' % (d['url'], got, d['sha256']))
        part.replace(archive)
    tmp = CACHE / ('.%s.tmp' % dest.name)
    if tmp.exists():
        shutil.rmtree(tmp)
    tmp.mkdir()
    try:
        unpack(archive, tmp, d['url'])
        (tmp / MARKER).write_text(d['sha256'] + '\n', encoding='utf-8')
        tmp_exe = tmp / d['executable']
        if not tmp_exe.is_file():
            raise SystemExit('%s: the executable %s is missing from the archive' % (d['url'], d['executable']))
        tmp_exe.chmod(tmp_exe.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        if dest.exists():
            shutil.rmtree(dest)
        tmp.rename(dest)
    except BaseException:
        shutil.rmtree(tmp, ignore_errors=True)
        raise
    return exe


def fetch(name, key=None, deps=None):
    if 'archive' in (deps or DEPS)[name]:
        return ensure_archive(name, key, deps)
    d = entry(name, key, deps)
    p = CACHE / d['file']
    if p.is_file() and sha256(p) == d['sha256']:
        if 'platforms' in (deps or DEPS)[name]:
            p.chmod(p.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        return p
    CACHE.mkdir(parents=True, exist_ok=True)
    tmp = p.with_suffix(p.suffix + '.part')
    download(d['url'], tmp)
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
