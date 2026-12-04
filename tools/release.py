#!/usr/bin/env python3
"""Release helper (SPEC R19, docs/RELEASING.md). Private targets only: nothing here publishes anything.

  release.py bump X.Y.Z [--dry-run] [--date YYYY-MM-DD]   set the one workspace version everywhere it lives and
                                                          write the CHANGELOG.md section from the Conventional
                                                          Commits since the last tag
  release.py check vX.Y.Z                                 every version agrees with the tag and CHANGELOG.md has its
                                                          section (the release workflow runs this first)
  release.py notes vX.Y.Z                                 print the CHANGELOG.md section of that version
  release.py archive NAME FILE... --out DIR [--zip] [--extra FILE]...
                                                          NAME.tar.gz (or .zip) holding the files (and the --extra
                                                          files, e.g. THIRD-PARTY-NOTICES.txt), plus NAME.<ext>.sha256
  release.py desktop-assets BUNDLE_DIR NAME --out DIR     the Tauri bundles of BUNDLE_DIR (target/release/bundle) copied
                                                          to DIR as NAME.<ext> (AppImage, deb, dmg, msi, -setup.exe),
                                                          each with NAME.<ext>.sha256; fails if none was built
  release.py checksums DIR                                SHA256SUMS for every file of DIR
  release.py npm-retarget TGZ --repo OWNER/REPO --out DIR the `pnpm pack` tarball renamed to @OWNER/<name>, not private,
                                                          with the GitHub Packages registry (manual npm publish job only)

The tool never commits, tags or pushes: the owner reviews the diff, commits `chore(release): vX.Y.Z`, signs, tags and pushes.
"""
import argparse
import datetime
import hashlib
import io
import json
import re
import shutil
import subprocess
import sys
import tarfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SEMVER = re.compile(r'^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$')
TAG = re.compile(r'^v(\d+\.\d+\.\d+)$')

# Conventional Commit type -> changelog heading, in the order printed.
GROUPS = [
    ('feat', 'Features'), ('fix', 'Fixes'), ('spec', 'Spec'), ('perf', 'Performance'), ('refactor', 'Refactoring'),
    ('docs', 'Documentation'), ('test', 'Tests'), ('build', 'Build'), ('ci', 'CI'), ('other', 'Other'),
]
KNOWN = {k for k, _ in GROUPS}
COMMIT = re.compile(r'^(?P<type>[a-z]+)(?:\((?P<scope>[^)]*)\))?(?P<bang>!)?:\s*(?P<subject>.+)$')
INTRO = '# Changelog\n\nGenerated from Conventional Commits by `tools/release.py bump`; edit freely before committing.\n'


class ReleaseError(Exception):
    pass


def parse_version(text):
    m = SEMVER.match(text)
    if not m:
        raise ReleaseError('%r is not a version X.Y.Z' % text)
    return tuple(int(x) for x in m.groups())


# --- where the version lives -------------------------------------------------------------------------------------

def _cargo_workspace_span(text):
    m = re.search(r'^\[workspace\.package\]\n(?:(?!\[).*\n)*?(version\s*=\s*")([^"]+)(")', text, re.M)
    if not m:
        raise ReleaseError('Cargo.toml: no version in [workspace.package]')
    return m


def _pyproject_span(text):
    m = re.search(r'^\[project\]\n(?:(?!\[).*\n)*?^(version\s*=\s*")([^"]+)(")', text, re.M)
    if not m:
        raise ReleaseError('pyproject.toml: no version in [project]')
    return m


def _json_span(text):
    return re.search(r'^(  "version":\s*")([^"]+)(")', text, re.M)


def _lock_blocks(text, names):
    """(name, start, end, version) of the version of the [[package]] blocks with the given names (Cargo.lock, uv.lock)."""
    out = []
    for m in re.finditer(r'^name = "([^"]+)"\nversion = "([^"]+)"', text, re.M):
        if m.group(1) in names:
            out.append((m.group(1), m.start(2), m.end(2), m.group(2)))
    return out


def workspace_members(root):
    """The member directories of the workspace, from `members` in the root Cargo.toml."""
    m = re.search(r'^members\s*=\s*\[([^\]]*)\]', (root / 'Cargo.toml').read_text(encoding='utf-8'), re.M)
    if not m:
        raise ReleaseError('Cargo.toml: no members in [workspace]')
    return re.findall(r'"([^"]+)"', m.group(1))


def _rel(path, root):
    """The repository-relative path with forward slashes on every OS (version keys, messages)."""
    return '/'.join(path.relative_to(root).parts)


def workspace_crates(root):
    names = set()
    for p in (root / member / 'Cargo.toml' for member in workspace_members(root)):
        if not p.exists():
            raise ReleaseError('%s: workspace member without a manifest' % _rel(p, root))
        m = re.search(r'^name\s*=\s*"([^"]+)"', p.read_text(encoding='utf-8'), re.M)
        if m:
            names.add(m.group(1))
    return names


def package_jsons(root):
    files = [root / 'package.json']
    for sub in ('packages', 'apps'):
        files += sorted((root / sub).glob('*/package.json'))
    return [p for p in files if p.exists()]


def read_versions(root):
    """{label: version} for every place the version lives ('(none)' for a package.json without one)."""
    found = {}
    found['Cargo.toml'] = _cargo_workspace_span((root / 'Cargo.toml').read_text(encoding='utf-8')).group(2)
    py = root / 'crates/jayt-py/pyproject.toml'
    found['crates/jayt-py/pyproject.toml'] = _pyproject_span(py.read_text(encoding='utf-8')).group(2)
    for p in package_jsons(root):
        m = _json_span(p.read_text(encoding='utf-8'))
        found[_rel(p, root)] = m.group(2) if m else '(none)'
    lock = root / 'Cargo.lock'
    if lock.exists():
        for name, _, _, v in _lock_blocks(lock.read_text(encoding='utf-8'), workspace_crates(root)):
            found['Cargo.lock:' + name] = v
    uvlock = root / 'crates/jayt-py/uv.lock'
    if uvlock.exists():
        for name, _, _, v in _lock_blocks(uvlock.read_text(encoding='utf-8'), {'jayt'}):
            found['crates/jayt-py/uv.lock:' + name] = v
    return found


def disagreement(versions, expected=None):
    want = expected or next(iter(versions.values()))
    return ['%s: %s (expected %s)' % (k, v, want) for k, v in versions.items() if v != want]


def _replace_span(text, start, end, new):
    return text[:start] + new + text[end:]


def write_versions(root, new):
    """Rewrite every version in place (text edits, formatting untouched). Returns the files changed."""
    changed = []

    def put(path, text):
        if text != path.read_text(encoding='utf-8'):
            path.write_text(text, encoding='utf-8', newline='')
            changed.append(_rel(path, root))

    p = root / 'Cargo.toml'
    t = p.read_text(encoding='utf-8')
    m = _cargo_workspace_span(t)
    put(p, _replace_span(t, m.start(2), m.end(2), new))
    p = root / 'crates/jayt-py/pyproject.toml'
    t = p.read_text(encoding='utf-8')
    m = _pyproject_span(t)
    put(p, _replace_span(t, m.start(2), m.end(2), new))
    for p in package_jsons(root):
        t = p.read_text(encoding='utf-8')
        m = _json_span(t)
        if m:
            t = _replace_span(t, m.start(2), m.end(2), new)
        else:  # a package.json without a version (the root): put it after "name"
            t, n = re.subn(r'^(  "name":\s*"[^"]*",\n)', r'\1  "version": "%s",\n' % new, t, count=1, flags=re.M)
            if n != 1:
                raise ReleaseError('%s: no "name" to put the version after' % _rel(p, root))
        json.loads(t)
        put(p, t)
    for rel, names in (('Cargo.lock', workspace_crates(root)), ('crates/jayt-py/uv.lock', {'jayt'})):
        p = root / rel
        if p.exists():
            t = p.read_text(encoding='utf-8')
            for _, s, e, _ in reversed(_lock_blocks(t, names)):
                t = _replace_span(t, s, e, new)
            put(p, t)
    return changed


# --- changelog ---------------------------------------------------------------------------------------------------

def git(root, *args):
    r = subprocess.run(['git', '-C', str(root)] + list(args), stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                       text=True, encoding='utf-8')
    if r.returncode != 0:
        raise ReleaseError('git %s: %s' % (' '.join(args), r.stderr.strip()))
    return r.stdout


def last_tag(root):
    try:
        return git(root, 'describe', '--tags', '--abbrev=0', '--match', 'v[0-9]*').strip() or None
    except ReleaseError:
        return None


def commits_since(root, tag):
    rng = ['%s..HEAD' % tag] if tag else ['HEAD']
    out = git(root, 'log', '--no-merges', '--format=%h%x1f%s%x1f%b%x1e', *rng)
    result = []
    for rec in out.split('\x1e'):
        if not rec.strip():
            continue
        h, subject, body = (rec.strip('\n').split('\x1f') + ['', ''])[:3]
        result.append((h.strip(), subject.strip(), body))
    return result


def classify(subject, body=''):
    """(group, scope, text, breaking) of a commit; None for a release commit."""
    m = COMMIT.match(subject)
    if not m:
        return ('other', '', subject, 'BREAKING CHANGE' in body)
    typ, scope = m.group('type'), m.group('scope') or ''
    if typ == 'chore' and scope == 'release':
        return None
    group = typ if typ in KNOWN and typ != 'other' else 'other'
    return (group, scope, m.group('subject'), bool(m.group('bang')) or 'BREAKING CHANGE' in body)


def changelog_section(version, commits, date):
    groups = {k: [] for k, _ in GROUPS}
    for h, subject, body in commits:
        c = classify(subject, body)
        if c is None:
            continue
        group, scope, text, breaking = c
        groups[group].append('- %s%s%s (%s)' % ('**%s:** ' % scope if scope else '', 'BREAKING: ' if breaking else '', text, h))
    lines = ['## v%s - %s' % (version, date), '']
    found = False
    for key, title in GROUPS:
        if groups[key]:
            found = True
            lines += ['### ' + title, ''] + groups[key] + ['']
    if not found:
        lines += ['No changes recorded.', '']
    return '\n'.join(lines)


def section_of(text, version):
    m = re.search(r'^## v%s\b.*\n' % re.escape(version), text, re.M)
    if not m:
        return None
    nxt = re.search(r'^## ', text[m.end():], re.M)
    end = m.end() + nxt.start() if nxt else len(text)
    return text[m.start():end].rstrip('\n') + '\n'


def add_section(text, section):
    if not text.strip():
        text = INTRO
    m = re.search(r'^## ', text, re.M)
    if m:
        return text[:m.start()] + section + '\n' + text[m.start():]
    return text.rstrip('\n') + '\n\n' + section


# --- commands ----------------------------------------------------------------------------------------------------

def cmd_bump(root, new, dry_run=False, date=None, out=print):
    newv = parse_version(new)
    versions = read_versions(root)
    bad = disagreement(versions)
    if bad:
        raise ReleaseError('versions disagree before the bump; fix first:\n  ' + '\n  '.join(bad))
    cur = next(iter(versions.values()))
    if parse_version(cur) >= newv:
        raise ReleaseError('new version %s must be higher than the current %s' % (new, cur))
    cl = root / 'CHANGELOG.md'
    old_text = cl.read_text(encoding='utf-8') if cl.exists() else ''
    if section_of(old_text, new):
        raise ReleaseError('CHANGELOG.md already has a section for v%s' % new)
    tag = last_tag(root)
    section = changelog_section(new, commits_since(root, tag), date or datetime.date.today().isoformat())
    if dry_run:
        out('would bump %s -> %s (changes since %s):\n\n%s' % (cur, new, tag or 'the beginning', section))
        return []
    changed = write_versions(root, new)
    cl.write_text(add_section(old_text, section), encoding='utf-8', newline='')
    changed.append('CHANGELOG.md')
    out('bumped %s -> %s; changed: %s' % (cur, new, ', '.join(changed)))
    out('review the diff, then commit as "chore(release): v%s" (signed), tag v%s (signed) and push; nothing was committed' % (new, new))
    return changed


def _tag_version(tag):
    m = TAG.match(tag)
    if not m:
        raise ReleaseError('%r is not a release tag vX.Y.Z' % tag)
    return m.group(1)


def cmd_check(root, tag, out=print):
    version = _tag_version(tag)
    problems = disagreement(read_versions(root), version)
    cl = root / 'CHANGELOG.md'
    if not cl.exists() or not section_of(cl.read_text(encoding='utf-8'), version):
        problems.append('CHANGELOG.md: no section "## v%s"' % version)
    if problems:
        raise ReleaseError('tag %s does not match the tree:\n  ' % tag + '\n  '.join(problems))
    out('release check: %s agrees with every version file and CHANGELOG.md' % tag)


def cmd_notes(root, tag, out=print):
    version = _tag_version(tag)
    cl = root / 'CHANGELOG.md'
    sec = section_of(cl.read_text(encoding='utf-8'), version) if cl.exists() else None
    if not sec:
        raise ReleaseError('CHANGELOG.md: no section "## v%s"' % version)
    out(sec.rstrip('\n'))


def sha256_file(path):
    h = hashlib.sha256()
    with open(path, 'rb') as f:
        for chunk in iter(lambda: f.read(1 << 20), b''):
            h.update(chunk)
    return h.hexdigest()


def cmd_archive(name, files, outdir, as_zip=False, out=print, extra=()):
    """NAME.tar.gz (or .zip) with the files and the --extra files (licence notices) side by side in one folder."""
    if not files:
        raise ReleaseError('archive: no files given')
    files = list(files) + list(extra)
    missing = [str(f) for f in files if not Path(f).is_file()]
    if missing:
        raise ReleaseError('archive: not a file: ' + ', '.join(missing))
    names = [Path(f).name for f in files]
    if len(set(names)) != len(names):
        raise ReleaseError('archive: two files named alike: ' + ', '.join(sorted(n for n in names if names.count(n) > 1)))
    outdir.mkdir(parents=True, exist_ok=True)
    target = outdir / (name + ('.zip' if as_zip else '.tar.gz'))
    if as_zip:
        with zipfile.ZipFile(target, 'w', zipfile.ZIP_DEFLATED) as z:
            for f in files:
                z.write(f, '%s/%s' % (name, Path(f).name))
    else:
        with tarfile.open(target, 'w:gz') as t:
            for f in files:
                t.add(f, arcname='%s/%s' % (name, Path(f).name))
    digest = sha256_file(target)
    (outdir / (target.name + '.sha256')).write_text('%s  %s\n' % (digest, target.name), encoding='utf-8', newline='')
    out('%s  %s' % (digest, target.name))
    return target


# Subfolder of the Tauri bundle directory -> (file suffix of the bundle, suffix of the release asset).
DESKTOP_BUNDLES = (
    ('appimage', '.AppImage', '.AppImage'),
    ('deb', '.deb', '.deb'),
    ('dmg', '.dmg', '.dmg'),
    ('msi', '.msi', '.msi'),
    ('nsis', '.exe', '-setup.exe'),
)


def cmd_desktop_assets(bundle_dir, name, outdir, out=print):
    """Copy the installers `tauri build` made to NAME<suffix> in outdir, each with a .sha256 file."""
    outdir.mkdir(parents=True, exist_ok=True)
    made = []
    for folder, suffix, asset_suffix in DESKTOP_BUNDLES:
        sub = bundle_dir / folder
        found = sorted(p for p in sub.glob('*' + suffix) if p.is_file()) if sub.is_dir() else []
        if len(found) > 1:
            raise ReleaseError('desktop-assets: more than one %s bundle: %s' % (folder, ', '.join(p.name for p in found)))
        if not found:
            continue
        target = outdir / (name + asset_suffix)
        shutil.copyfile(found[0], target)
        digest = sha256_file(target)
        (outdir / (target.name + '.sha256')).write_text('%s  %s\n' % (digest, target.name), encoding='utf-8', newline='')
        out('%s  %s' % (digest, target.name))
        made.append(target)
    if not made:
        raise ReleaseError('desktop-assets: no bundle found under %s' % bundle_dir)
    return made


def cmd_checksums(directory, out=print):
    files = sorted(p for p in directory.iterdir() if p.is_file() and p.name != 'SHA256SUMS')
    if not files:
        raise ReleaseError('checksums: %s holds no files' % directory)
    lines = ['%s  %s' % (sha256_file(p), p.name) for p in files]
    (directory / 'SHA256SUMS').write_text('\n'.join(lines) + '\n', encoding='utf-8', newline='')
    out('SHA256SUMS: %d file(s)' % len(files))


def cmd_npm_retarget(tgz, repo, outdir, out=print):
    """Rewrite package/package.json of an npm tarball for GitHub Packages (scope = repository owner, no `private`)."""
    if not re.match(r'^[\w.-]+/[\w.-]+$', repo):
        raise ReleaseError('--repo must be OWNER/REPO, got %r' % repo)
    owner = repo.split('/')[0].lower()
    outdir.mkdir(parents=True, exist_ok=True)
    with tarfile.open(tgz, 'r:gz') as src:
        try:
            meta = json.load(src.extractfile('package/package.json'))
        except (KeyError, TypeError):
            raise ReleaseError('%s has no package/package.json' % tgz)
        base = meta['name'].split('/')[-1]
        meta['name'] = '@%s/%s' % (owner, base)
        meta.pop('private', None)
        meta['publishConfig'] = {'registry': 'https://npm.pkg.github.com'}
        meta.setdefault('repository', {'type': 'git', 'url': 'https://github.com/%s.git' % repo})
        target = outdir / ('%s-%s-%s.tgz' % (owner, base, meta['version']))
        with tarfile.open(target, 'w:gz') as dst:
            for member in src.getmembers():
                if member.name == 'package/package.json':
                    data = (json.dumps(meta, indent=2) + '\n').encode('utf-8')
                    member.size = len(data)
                    dst.addfile(member, io.BytesIO(data))
                else:
                    dst.addfile(member, src.extractfile(member) if member.isfile() else None)
    out('%s: %s' % (target.name, meta['name']))
    return target


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('--root', type=Path, default=ROOT, help=argparse.SUPPRESS)
    sub = ap.add_subparsers(dest='cmd', required=True)
    b = sub.add_parser('bump')
    b.add_argument('version')
    b.add_argument('--dry-run', action='store_true')
    b.add_argument('--date')
    sub.add_parser('check').add_argument('tag')
    sub.add_parser('notes').add_argument('tag')
    a = sub.add_parser('archive')
    a.add_argument('name')
    a.add_argument('files', nargs='+', type=Path)
    a.add_argument('--out', type=Path, required=True)
    a.add_argument('--zip', action='store_true')
    a.add_argument('--extra', type=Path, action='append', default=[], metavar='FILE',
                   help='one more file for the archive, e.g. THIRD-PARTY-NOTICES.txt (repeatable)')
    d = sub.add_parser('desktop-assets')
    d.add_argument('bundle_dir', type=Path)
    d.add_argument('name')
    d.add_argument('--out', type=Path, required=True)
    sub.add_parser('checksums').add_argument('dir', type=Path)
    n = sub.add_parser('npm-retarget')
    n.add_argument('tgz', type=Path)
    n.add_argument('--repo', required=True)
    n.add_argument('--out', type=Path, required=True)
    args = ap.parse_args(argv)
    try:
        if args.cmd == 'bump':
            cmd_bump(args.root, args.version, args.dry_run, args.date)
        elif args.cmd == 'check':
            cmd_check(args.root, args.tag)
        elif args.cmd == 'notes':
            cmd_notes(args.root, args.tag)
        elif args.cmd == 'archive':
            cmd_archive(args.name, args.files, args.out, args.zip, extra=args.extra)
        elif args.cmd == 'desktop-assets':
            cmd_desktop_assets(args.bundle_dir, args.name, args.out)
        elif args.cmd == 'npm-retarget':
            cmd_npm_retarget(args.tgz, args.repo, args.out)
        else:
            cmd_checksums(args.dir)
    except ReleaseError as e:
        print('release: %s' % e, file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    sys.exit(main())
