#!/usr/bin/env python3
"""Third-party licence notices of a release (SPEC R19, docs/RELEASING.md).

  third_party.py --out release/THIRD-PARTY-NOTICES.txt     write the notices file (needs `cargo fetch` and `pnpm install`)
  third_party.py --check                                   licences only, no files read (fast; CI): exit 1 on a refusal
  third_party.py --embed-html FILE --notices NOTICES       append the notices to a single-file HTML page as a comment

What goes in: every third-party package that can end up in a shipped artifact.
  Rust:  the normal (not dev, not build) dependency closure of every workspace crate (all targets and features), from
         `cargo metadata --locked`; the workspace's own crates are left out.
  npm:   the runtime closure (`dependencies`, installed `optionalDependencies`) of every workspace package (pnpm-workspace.yaml),
         read from the installed node_modules, plus the packages named in tools/third_party.json (`npm_bundled`, e.g. a
         framework that a bundler copies into the web page although it is a devDependency). Workspace packages are left out.
For each: name, version, SPDX expression, source URL and the full text of every LICENSE/LICENCE/COPYING/NOTICE/COPYRIGHT file
of the package. A package without such a file is said so in its entry and in the summary; no text is invented.

The allowed licences are read from deny.toml (`[licenses] allow` and the per-crate `exceptions`), never copied. An expression
needs one option that is allowed (`OR` any, `AND` all, `X WITH Y` when it or X is allowed); otherwise the tool refuses.
The output is deterministic: sorted, UTF-8, LF, no time stamps and no absolute paths.
"""
import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CONFIG = 'tools/third_party.json'
NOTICE_FILE = re.compile(r'^(licen[cs]e|copying|notice|copyright)', re.I)
MPL = 'MPL-2.0'


class NoticeError(Exception):
    pass


# --- policy: deny.toml ---------------------------------------------------------------------------------------------

def read_policy(root):
    """(allowed, exceptions): the global allow list and {crate: [licences]} from deny.toml (comments ignored)."""
    text = (root / 'deny.toml').read_text(encoding='utf-8')
    text = '\n'.join(re.sub(r'#.*$', '', line) for line in text.split('\n'))
    m = re.search(r'^\[licenses\]\n(.*?)(?=^\[|\Z)', text, re.M | re.S)
    if not m:
        raise NoticeError('deny.toml: no [licenses] section')
    body = m.group(1)
    a = re.search(r'^allow\s*=\s*\[(.*?)\]', body, re.M | re.S)
    if not a:
        raise NoticeError('deny.toml: no allow list in [licenses]')
    allowed = set(re.findall(r'"([^"]+)"', a.group(1)))
    exceptions = {}
    for c in re.finditer(r'\{\s*crate\s*=\s*"([^"]+)"\s*,\s*allow\s*=\s*\[([^\]]*)\]', body):
        exceptions.setdefault(c.group(1), set()).update(re.findall(r'"([^"]+)"', c.group(2)))
    return allowed, exceptions


# --- SPDX expressions --------------------------------------------------------------------------------------------------

def normalise_expression(expr):
    return re.sub(r'\s*/\s*', ' OR ', expr.strip())  # old crates write "MIT/Apache-2.0" (no SPDX id contains a slash)


def _tokens(expr):
    return re.findall(r'\(|\)|[^\s()]+', expr)


def satisfied(expr, allowed):
    """True when the SPDX expression has an option made only of allowed licences (case-insensitive ids)."""
    ok = {a.upper() for a in allowed}
    toks = _tokens(normalise_expression(expr))
    if not toks:
        raise NoticeError('empty licence expression')
    pos = 0

    def peek():
        return toks[pos].upper() if pos < len(toks) else None

    def take():
        nonlocal pos
        pos += 1
        return toks[pos - 1]

    def parse_or():
        v = parse_and()
        while peek() == 'OR':
            take()
            r = parse_and()  # both sides are always parsed
            v = v or r
        return v

    def parse_and():
        v = parse_atom()
        while peek() == 'AND':
            take()
            r = parse_atom()
            v = v and r
        return v

    def parse_atom():
        if peek() is None:
            raise NoticeError('licence expression %r ends early' % expr)
        if peek() == '(':
            take()
            v = parse_or()
            if peek() != ')':
                raise NoticeError('licence expression %r: missing ")"' % expr)
            take()
            return v
        ident = take()
        if peek() == 'WITH':
            take()
            if peek() is None:
                raise NoticeError('licence expression %r: WITH without an exception' % expr)
            exc = take()
            return ('%s WITH %s' % (ident, exc)).upper() in ok or ident.upper() in ok
        if ident.upper() in ('AND', 'OR', 'WITH', ')'):
            raise NoticeError('licence expression %r: unexpected %r' % (expr, ident))
        return ident.upper() in ok

    v = parse_or()
    if pos != len(toks):
        raise NoticeError('licence expression %r: unexpected %r' % (expr, toks[pos]))
    return v


def refusals(entries, allowed, exceptions):
    """Human-readable problems: a missing or disallowed licence expression. Empty list = every package is allowed."""
    bad = []
    for e in entries:
        label = '%s %s %s' % (e['eco'], e['name'], e['version'])
        lic = e['license']
        if not lic:
            bad.append('%s: no licence expression declared' % label)
            continue
        extra = exceptions.get(e['name'], set()) if e['eco'] == 'cargo' else set()
        try:
            ok = satisfied(lic, set(allowed) | extra)
        except NoticeError as err:
            bad.append('%s: %s' % (label, err))
            continue
        if not ok:
            bad.append('%s: licence "%s" has no option on the allow list of deny.toml' % (label, lic))
    return bad


# --- Rust --------------------------------------------------------------------------------------------------------------

def cargo_metadata(root):
    try:
        r = subprocess.run(['cargo', 'metadata', '--format-version', '1', '--locked'], cwd=str(root),
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding='utf-8')
    except FileNotFoundError:
        raise NoticeError('cargo is not installed')
    if r.returncode != 0:
        raise NoticeError('cargo metadata failed: %s' % r.stderr.strip())
    return json.loads(r.stdout)


KIT_PIN = 'tools/kit_pin.json'


def load_kit_pin(root):
    """The kit pin `{repository, rev}` of tools/kit_pin.json, or None when the file is missing or malformed."""
    try:
        pin = json.loads((root / KIT_PIN).read_text(encoding='utf-8'))
        if isinstance(pin.get('repository'), str) and re.fullmatch(r'[0-9a-f]{40}', pin.get('rev') or ''):
            return {'repository': pin['repository'], 'rev': pin['rev']}
    except (OSError, ValueError, AttributeError):
        pass
    return None


def kit_source(source, kit):
    """True when the git source `git+URL?rev=..#sha` is the kit repository at the pinned commit."""
    m = re.fullmatch(r'git\+([^?#]+)(?:\?[^#]*)?#([0-9a-f]{40})', source or '')
    return bool(kit and m and m.group(1) == kit['repository'] and m.group(2) == kit['rev'])


def checkout_root(manifest_dir, kit):
    """The root of the kit checkout that holds a kit crate: the ancestor named by the short commit of the pin."""
    for a in [manifest_dir] + list(manifest_dir.parents):
        if len(a.name) >= 7 and kit['rev'].startswith(a.name):
            return a
    return None


def cargo_entries(meta, exclude=(), kit=None):
    """Third-party crates of the normal dependency closure of every workspace crate (except the ones in exclude).
    A crate from a git source is accepted only when the source is the kit repository at the commit of the pin `kit`
    (R23); its link names the repository and the commit."""
    packages = {p['id']: p for p in meta['packages']}
    members = set(meta['workspace_members'])
    nodes = {n['id']: n for n in meta['resolve']['nodes']}
    roots = [m for m in sorted(members) if packages[m]['name'] not in set(exclude)]
    seen, stack = set(), list(roots)
    while stack:
        pid = stack.pop()
        if pid in seen:
            continue
        seen.add(pid)
        for dep in nodes.get(pid, {}).get('deps', []):
            kinds = dep.get('dep_kinds') or [{'kind': None}]
            if any(k.get('kind') is None for k in kinds):  # null = normal; "dev" and "build" are not shipped
                stack.append(dep['pkg'])
    entries = []
    for pid in seen:
        p = packages[pid]
        if pid in members or p.get('source') is None:
            continue  # the workspace's own crates and path dependencies
        entry = {
            'eco': 'cargo', 'name': p['name'], 'version': p['version'], 'license': (p.get('license') or '').strip(),
            'url': 'https://crates.io/crates/%s/%s' % (p['name'], p['version']),
            'dir': Path(p['manifest_path']).parent,
        }
        if kit_source(p['source'], kit):
            entry['url'] = '%s/tree/%s' % (kit['repository'], kit['rev'])
            entry['root_dir'] = checkout_root(entry['dir'], kit)
        elif not (p['source'] or '').startswith('registry+'):
            raise NoticeError('cargo %s %s: source %s is neither a registry nor the kit repository at the commit of '
                              '%s' % (p['name'], p['version'], p['source'], KIT_PIN))
        entries.append(entry)
    return entries


# --- npm ---------------------------------------------------------------------------------------------------------------

def workspace_package_dirs(root):
    """Directories of the pnpm workspace packages (patterns of pnpm-workspace.yaml: `dir/*` or a plain directory)."""
    ws = root / 'pnpm-workspace.yaml'
    if not ws.exists():
        return []
    patterns = []
    in_packages = False
    for line in ws.read_text(encoding='utf-8').split('\n'):  # only the `packages:` list: no YAML parser needed
        if re.match(r'^packages\s*:', line):
            in_packages = True
        elif in_packages and (m := re.match(r'^\s+-\s*["\']?([^"\'#\s]+)', line)):
            patterns.append(m.group(1))
        elif in_packages and line.strip() and not line.startswith((' ', '#')):
            in_packages = False
    dirs = []
    for pat in patterns:
        if pat.startswith('!'):
            continue
        dirs += [p.parent for p in sorted(root.glob(pat.rstrip('/') + '/package.json'))]
    return dirs


def _licence_of(meta):
    lic = meta.get('license')
    if isinstance(lic, dict):
        lic = lic.get('type')
    if not lic and isinstance(meta.get('licenses'), list):
        lic = ' OR '.join(x.get('type', '') if isinstance(x, dict) else str(x) for x in meta['licenses'])
    return (lic or '').strip() if isinstance(lic, str) else ''


def _find_dep(start, name):
    """Node resolution on real paths: the directory of dependency `name` as seen from package directory `start`."""
    d = start
    while True:
        if d.name != 'node_modules':
            cand = d / 'node_modules' / name
            if cand.is_dir():
                return cand.resolve()
        if d.parent == d:
            return None
        d = d.parent


def npm_entries(root, bundled=None, exclude=()):
    """Third-party npm packages of the runtime closure of the workspace packages, read from node_modules."""
    bundled = bundled or {}
    dirs = [d for d in workspace_package_dirs(root) if d.relative_to(root).as_posix() not in set(exclude)]
    if not dirs:
        return []
    entries, seen = {}, set()
    for d in dirs:
        meta = json.loads((d / 'package.json').read_text(encoding='utf-8'))
        rel = d.relative_to(root).as_posix()
        names = list(meta.get('dependencies', {})) + list(bundled.get(rel, []))
        optional = list(meta.get('optionalDependencies', {}))
        if (names or optional) and not (d / 'node_modules').is_dir():
            raise NoticeError('%s/node_modules is missing: run `pnpm install --frozen-lockfile`' % rel)
        stack = [(d.resolve(), n, False) for n in names] + [(d.resolve(), n, True) for n in optional]
        while stack:
            frm, name, is_optional = stack.pop()
            found = _find_dep(frm, name)
            if found is None:
                if not is_optional:
                    raise NoticeError('npm: %s (needed by %s) is not installed: run `pnpm install --frozen-lockfile`'
                                      % (name, frm.name))
                continue  # an optional package that is not installed here (another platform)
            if found in seen or 'node_modules' not in found.parts:
                continue  # seen already, or a workspace package (handled as a root)
            seen.add(found)
            pm = json.loads((found / 'package.json').read_text(encoding='utf-8'))
            entries[found] = {
                'eco': 'npm', 'name': pm.get('name', name), 'version': pm.get('version', ''), 'license': _licence_of(pm),
                'url': 'https://www.npmjs.com/package/%s/v/%s' % (pm.get('name', name), pm.get('version', '')),
                'dir': found,
            }
            stack += [(found, n, False) for n in pm.get('dependencies', {})]
            stack += [(found, n, True) for n in pm.get('optionalDependencies', {})]
    return list(entries.values())


# --- rendering ---------------------------------------------------------------------------------------------------------

def licence_files(directory):
    """(name, text) of the top-level licence / notice files of a package directory, sorted by name."""
    out = []
    if not directory.is_dir():
        return out
    for p in sorted(directory.iterdir(), key=lambda q: (q.name.lower(), q.name)):
        if p.is_file() and NOTICE_FILE.match(p.name):
            text = p.read_bytes().decode('utf-8', errors='replace').replace('\r\n', '\n').replace('\r', '\n')
            out.append((p.name, text.strip('\n') + '\n'))
    return out


HEADER = """THIRD-PARTY NOTICES

jayt (just a Yaesu tool) is distributed under MIT OR Apache-2.0 (see LICENSE-MIT and LICENSE-APACHE in the source).
This file lists the third-party software that is part of, or built into, the release artifacts, with the licence
and notice texts that its authors require to accompany it. Packages under MPL-2.0 are used unchanged; the line
"Source Code Form" says where their source is.

The list is generated by tools/third_party.py from Cargo.lock and the installed npm packages. It covers all
platforms, so it may name a package that a given artifact does not contain.
"""


def render(entries):
    entries = sorted(entries, key=lambda e: (e['eco'], e['name'], e['version']))
    lines = [HEADER.rstrip('\n'), '', 'Packages: %d (%s)' % (len(entries), ', '.join(
        '%s %d' % (eco, sum(1 for e in entries if e['eco'] == eco)) for eco in sorted({e['eco'] for e in entries}))), '']
    without = []
    for e in entries:
        files = licence_files(e['dir'])
        if not files and e.get('root_dir'):  # a kit crate has no licence file of its own: the one at the kit root
            files = [f for f in licence_files(e['root_dir']) if f[0] == 'LICENSE']
        lines += ['=' * 78, '%s: %s %s' % (e['eco'], e['name'], e['version']), 'License: %s' % e['license'],
                  'Source: %s' % e['url']]
        if MPL in e['license'].upper():
            lines.append('Source Code Form: %s (used unchanged)' % e['url'])
        if not files:
            without.append('%s %s %s' % (e['eco'], e['name'], e['version']))
            lines += ['', '(this package ships no licence or notice file; the licence above is the one it declares)', '']
        for name, text in files:
            lines += ['', '----- %s -----' % name, '', text.rstrip('\n'), '']
    lines += ['=' * 78, 'Packages without a licence or notice file: %d' % len(without)]
    lines += ['- ' + w for w in without]
    return '\n'.join(lines).rstrip('\n') + '\n'


def embed_html(html, notices):
    """The notices as one HTML comment at the end of a page (a single-file page has no place for a second file)."""
    safe = notices.replace('-->', '-- >').replace('--!>', '-- !>')
    return html.rstrip('\n') + '\n<!--\n' + safe + '-->\n'


# --- main --------------------------------------------------------------------------------------------------------------

def load_config(root):
    p = root / CONFIG
    if not p.exists():
        return {}
    return json.loads(p.read_text(encoding='utf-8'))


def collect(root, need_files, note=print):
    """All entries; the npm part is skipped with a note when node_modules is absent and files are not needed."""
    cfg = load_config(root)
    entries = cargo_entries(cargo_metadata(root), cfg.get('cargo_exclude', []), load_kit_pin(root))
    try:
        entries += npm_entries(root, cfg.get('npm_bundled', {}), cfg.get('npm_exclude', []))
    except NoticeError as e:
        if need_files:
            raise
        note('npm part skipped: %s' % e)
    if need_files:
        gone = [e for e in entries if not e['dir'].is_dir()]
        if gone:
            raise NoticeError('sources not on disk (run `cargo fetch --locked`): %s' % ', '.join(
                '%s %s' % (e['name'], e['version']) for e in gone[:5]))
    return entries


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('--root', type=Path, default=ROOT, help=argparse.SUPPRESS)
    ap.add_argument('--out', type=Path, help='write the notices file here')
    ap.add_argument('--check', action='store_true', help='validate licences only (no files read, nothing written)')
    ap.add_argument('--embed-html', type=Path, metavar='HTML', help='append --notices to this page as a comment')
    ap.add_argument('--notices', type=Path, help='the notices file for --embed-html')
    args = ap.parse_args(argv)
    try:
        if args.embed_html:
            if not args.notices:
                raise NoticeError('--embed-html needs --notices')
            page = args.embed_html.read_text(encoding='utf-8')
            args.embed_html.write_text(embed_html(page, args.notices.read_text(encoding='utf-8')), encoding='utf-8', newline='')
            print('notices embedded in %s' % args.embed_html)
            return 0
        if not args.out and not args.check:
            ap.error('give --out FILE or --check')
        allowed, exceptions = read_policy(args.root)
        entries = collect(args.root, need_files=bool(args.out and not args.check))
        bad = refusals(entries, allowed, exceptions)
        if bad:
            raise NoticeError('licence check failed:\n  ' + '\n  '.join(bad))
        if args.check:
            print('third-party licences: %d package(s), all allowed by deny.toml' % len(entries))
            return 0
        text = render(entries)
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(text, encoding='utf-8', newline='')
        print('%s: %d package(s), %d bytes' % (args.out, len(entries), len(text.encode('utf-8'))))
        return 0
    except NoticeError as e:
        print('third_party: %s' % e, file=sys.stderr)
        return 1


if __name__ == '__main__':
    sys.exit(main())
