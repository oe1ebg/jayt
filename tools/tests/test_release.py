import importlib.util
import io
import json
import pathlib
import shutil
import subprocess
import tarfile
import zipfile

import pytest

ROOT = pathlib.Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location('release', ROOT / 'tools' / 'release.py')
rel = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(rel)

COPIED = ['Cargo.toml', 'Cargo.lock', 'package.json', 'crates/jayt-py/pyproject.toml', 'crates/jayt-py/uv.lock',
          'packages/jayt-js/package.json', 'packages/ui/package.json', 'apps/web/package.json', 'apps/desktop/package.json']
IDENT = ['-c', 'user.name=t', '-c', 'user.email=t@example.org', '-c', 'commit.gpgsign=false']


def sh(cwd, *args):
    subprocess.run(list(args), cwd=cwd, check=True, stdout=subprocess.PIPE, stderr=subprocess.PIPE)


def commit(repo, subject, body=''):
    (repo / ('f_%s.txt' % abs(hash(subject)))).write_text(subject + '\n', encoding='utf-8')
    sh(repo, 'git', 'add', '-A')
    sh(repo, 'git', *IDENT, 'commit', '-q', '-m', subject + ('\n\n' + body if body else ''))


@pytest.fixture
def tree(tmp_path):
    """A temp repository holding copies of the real version files (and the crate manifests Cargo.lock refers to)."""
    for rel_path in COPIED:
        dst = tmp_path / rel_path
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(ROOT / rel_path, dst)
    for p in (ROOT / m / 'Cargo.toml' for m in rel.workspace_members(ROOT)):
        dst = tmp_path / p.relative_to(ROOT)
        dst.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(p, dst)
    sh(tmp_path, 'git', 'init', '-q')
    commit(tmp_path, 'chore: initial')
    return tmp_path


def run(tree, *args):
    return rel.main(['--root', str(tree)] + list(args))


def test_the_real_tree_agrees_on_one_version():
    versions = rel.read_versions(ROOT)
    assert rel.disagreement(versions) == []
    assert 'package.json' in versions and 'packages/jayt-js/package.json' in versions
    assert any(k.startswith('Cargo.lock:jayt-core') for k in versions)
    # every workspace member, also the ones outside crates/ (the desktop app)
    assert 'Cargo.lock:jayt-desktop' in versions and 'apps/desktop/package.json' in versions
    assert 'crates/jayt-py/uv.lock:jayt' in versions


def test_repository_paths_use_forward_slashes(tree, monkeypatch):
    class BackslashPath(type(pathlib.Path())):
        """Renders with backslashes, as a Windows path does."""

        def __str__(self):
            return super().__str__().replace('/', '\\')

        def __fspath__(self):  # file access keeps working
            return super().__str__()

    real = rel.package_jsons
    monkeypatch.setattr(rel, 'package_jsons', lambda root: [BackslashPath(p) for p in real(root)])
    assert str(BackslashPath(tree / 'a' / 'b')).count('\\') >= 2
    assert all('\\' not in k for k in rel.read_versions(tree))
    assert 'apps/web/package.json' in rel.read_versions(tree)
    assert rel.write_versions(tree, '97.98.99') and all('\\' not in f for f in rel.write_versions(tree, '97.98.100'))
    (tree / 'apps' / 'web' / 'package.json').write_text('{}\n', encoding='utf-8')
    with pytest.raises(rel.ReleaseError) as e:
        rel.write_versions(tree, '97.98.101')
    assert '\\' not in str(e.value) and 'apps/web/package.json' in str(e.value)
    (tree / 'crates' / 'jayt-core' / 'Cargo.toml').unlink()
    with pytest.raises(rel.ReleaseError) as e:
        rel.workspace_crates(tree)
    assert '\\' not in str(e.value)


def test_bump_sets_every_version_and_nothing_else(tree):
    before = {p: (tree / p).read_text(encoding='utf-8') for p in COPIED}
    # a version no dependency in the lock files has, so that undoing the replacement touches only our versions
    new = '97.98.99'
    assert all(new not in text for text in before.values())
    assert run(tree, 'bump', new, '--date', '2030-01-02') == 0
    assert set(rel.read_versions(tree).values()) == {new}
    for p in COPIED:
        after = (tree / p).read_text(encoding='utf-8')
        # only the version strings differ: same line count, and undoing the replacement gives the original
        assert after.count('\n') == before[p].count('\n')
        assert after.replace(new, '0.1.0') == before[p], p
        if p.endswith('.json'):
            json.loads(after)


def test_bump_adds_a_version_to_a_package_json_without_one(tree):
    p = tree / 'package.json'
    p.write_text(p.read_text(encoding='utf-8').replace('  "version": "0.1.0",\n', ''), encoding='utf-8')
    assert rel.read_versions(tree)['package.json'] == '(none)'
    with pytest.raises(rel.ReleaseError, match='disagree'):
        rel.cmd_bump(tree, '0.2.0', out=lambda *_: None)
    rel.write_versions(tree, '0.3.0')  # the writer puts the version after "name"
    assert json.loads(p.read_text(encoding='utf-8'))['version'] == '0.3.0'
    p.write_text('{\n  "private": true\n}\n', encoding='utf-8')
    with pytest.raises(rel.ReleaseError, match='no "name"'):
        rel.write_versions(tree, '0.3.0')


def test_bump_refuses_equal_lower_malformed_and_disagreeing(tree, capsys):
    for bad in ('0.1.0', '0.0.9', 'v0.2.0', '1.0', '1.0.0-rc1', '01.0.0'):
        assert run(tree, 'bump', bad) == 1, bad
    assert 'higher than' in capsys.readouterr().err
    assert set(rel.read_versions(tree).values()) == {'0.1.0'}
    assert not (tree / 'CHANGELOG.md').exists()
    pj = tree / 'packages/ui/package.json'
    pj.write_text(pj.read_text(encoding='utf-8').replace('"0.1.0"', '"0.0.7"', 1), encoding='utf-8')
    assert run(tree, 'bump', '0.2.0') == 1
    assert 'disagree' in capsys.readouterr().err


def test_bump_orders_versions_numerically(tree):
    rel.write_versions(tree, '0.9.0')
    assert run(tree, 'bump', '0.10.0') == 0
    assert run(tree, 'bump', '0.9.5') == 1


def test_dry_run_changes_nothing(tree, capsys):
    commit(tree, 'feat(core): a thing')
    assert run(tree, 'bump', '0.2.0', '--dry-run') == 0
    assert 'a thing' in capsys.readouterr().out
    assert set(rel.read_versions(tree).values()) == {'0.1.0'}
    assert not (tree / 'CHANGELOG.md').exists()


def test_changelog_groups_conventional_commits_since_the_last_tag(tree):
    commit(tree, 'feat(core): old feature')
    sh(tree, 'git', 'tag', 'v0.1.0')
    commit(tree, 'feat(cli): new feature')
    commit(tree, 'fix(core): a bug', 'BREAKING CHANGE: format changed')
    commit(tree, 'spec(ftx1): a fact')
    commit(tree, 'docs: a page')
    commit(tree, 'feat(api)!: renamed call')
    commit(tree, 'tidy things up')
    commit(tree, 'chore(release): v0.1.1')
    commit(tree, 'ci: pin')
    assert run(tree, 'bump', '0.2.0', '--date', '2030-01-02') == 0
    text = (tree / 'CHANGELOG.md').read_text(encoding='utf-8')
    assert text.startswith('# Changelog')
    assert '## v0.2.0 - 2030-01-02' in text
    assert 'old feature' not in text and 'v0.1.1' not in text
    order = [text.index(h) for h in ('### Features', '### Fixes', '### Spec', '### Documentation', '### CI', '### Other')]
    assert order == sorted(order)
    assert '- **cli:** new feature' in text
    assert '- **core:** BREAKING: a bug' in text
    assert '- **api:** BREAKING: renamed call' in text
    assert 'tidy things up' in text.split('### Other')[1]
    assert 'initial' not in text
    # a second bump puts its section on top and keeps the first
    sh(tree, 'git', 'tag', 'v0.2.0')
    commit(tree, 'fix: much later')
    assert run(tree, 'bump', '0.2.1', '--date', '2030-02-01') == 0
    text = (tree / 'CHANGELOG.md').read_text(encoding='utf-8')
    assert text.index('## v0.2.1') < text.index('## v0.2.0')
    assert 'much later' in rel.section_of(text, '0.2.1') and 'new feature' not in rel.section_of(text, '0.2.1')


def test_changelog_without_a_tag_lists_everything_and_empty_says_so(tree):
    assert rel.last_tag(tree) is None
    commit(tree, 'test(core): covered')
    assert run(tree, 'bump', '0.2.0') == 0
    assert 'covered' in (tree / 'CHANGELOG.md').read_text(encoding='utf-8')
    sec = rel.changelog_section('9.9.9', [('abc', 'chore(release): v9.9.8', '')], '2030-01-01')
    assert 'No changes recorded.' in sec


def test_bump_refuses_a_version_the_changelog_already_has(tree, capsys):
    (tree / 'CHANGELOG.md').write_text('# Changelog\n\n## v0.2.0 - 2030-01-01\n\n- x\n', encoding='utf-8')
    assert run(tree, 'bump', '0.2.0') == 1
    assert 'already has' in capsys.readouterr().err


def test_a_changelog_without_sections_gets_the_new_one_appended(tree):
    (tree / 'CHANGELOG.md').write_text('# Changelog\n\nintro only\n', encoding='utf-8')
    assert run(tree, 'bump', '0.2.0') == 0
    text = (tree / 'CHANGELOG.md').read_text(encoding='utf-8')
    assert text.startswith('# Changelog\n\nintro only') and '## v0.2.0' in text


def test_merge_commits_are_left_out(tree):
    sh(tree, 'git', 'checkout', '-q', '-b', 'side')
    commit(tree, 'feat: on the side')
    sh(tree, 'git', 'checkout', '-q', '-')
    commit(tree, 'fix: on main')
    sh(tree, 'git', *IDENT, 'merge', '-q', '--no-ff', '-m', 'Merge pull request #1', 'side')
    subjects = [s for _, s, _ in rel.commits_since(tree, None)]
    assert 'Merge pull request #1' not in subjects and 'feat: on the side' in subjects


def test_check_agreement_and_disagreement(tree, capsys):
    assert run(tree, 'bump', '0.2.0') == 0
    assert run(tree, 'check', 'v0.2.0') == 0
    assert run(tree, 'check', 'v0.2.1') == 1
    err = capsys.readouterr().err
    assert 'Cargo.toml: 0.2.0 (expected 0.2.1)' in err and 'CHANGELOG.md' in err
    pj = tree / 'apps/web/package.json'
    pj.write_text(pj.read_text(encoding='utf-8').replace('0.2.0', '0.1.0', 1), encoding='utf-8')
    assert run(tree, 'check', 'v0.2.0') == 1
    assert 'apps/web/package.json' in capsys.readouterr().err


def test_check_refuses_branch_names_and_a_missing_changelog(tree, capsys):
    for bad in ('main', '0.1.0', 'v0.1', 'v0.1.0-rc1'):
        assert run(tree, 'check', bad) == 1, bad
    assert run(tree, 'check', 'v0.1.0') == 1  # versions agree, but there is no CHANGELOG.md
    assert 'no section' in capsys.readouterr().err


def test_notes_prints_one_section(tree, capsys):
    commit(tree, 'feat: first')
    run(tree, 'bump', '0.2.0')
    sh(tree, 'git', 'tag', 'v0.2.0')
    commit(tree, 'fix: second')
    run(tree, 'bump', '0.2.1')
    capsys.readouterr()
    assert run(tree, 'notes', 'v0.2.0') == 0
    out = capsys.readouterr().out
    assert out.startswith('## v0.2.0') and 'first' in out and 'second' not in out
    assert run(tree, 'notes', 'v0.3.0') == 1
    assert run(tree, 'notes', 'junk') == 1
    (tree / 'CHANGELOG.md').unlink()
    assert run(tree, 'notes', 'v0.2.0') == 1


def test_archive_tar_and_zip_with_checksum(tmp_path):
    f = tmp_path / 'jayt'
    f.write_bytes(b'binary')
    out = tmp_path / 'out'
    assert rel.main(['archive', 'jayt-v1-linux', str(f), '--out', str(out)]) == 0
    with tarfile.open(out / 'jayt-v1-linux.tar.gz') as t:
        assert t.getnames() == ['jayt-v1-linux/jayt']
    line = (out / 'jayt-v1-linux.tar.gz.sha256').read_text(encoding='utf-8')
    assert line == '%s  jayt-v1-linux.tar.gz\n' % rel.sha256_file(out / 'jayt-v1-linux.tar.gz')
    assert rel.main(['archive', 'jayt-v1-win', str(f), '--out', str(out), '--zip']) == 0
    with zipfile.ZipFile(out / 'jayt-v1-win.zip') as z:
        assert z.namelist() == ['jayt-v1-win/jayt']
    with pytest.raises(rel.ReleaseError):
        rel.cmd_archive('x', [], out)


def test_archive_extra_files_travel_in_the_archive(tmp_path):
    f = tmp_path / 'jayt'
    f.write_bytes(b'binary')
    n = tmp_path / 'THIRD-PARTY-NOTICES.txt'
    n.write_bytes(b'notices\n')
    k = tmp_path / 'EXTRA2.txt'
    k.write_text('x', encoding='utf-8')
    out = tmp_path / 'out'
    assert rel.main(['archive', 'jayt-v1-linux', str(f), '--extra', str(n), '--extra', str(k), '--out', str(out)]) == 0
    with tarfile.open(out / 'jayt-v1-linux.tar.gz') as t:
        assert t.getnames() == ['jayt-v1-linux/jayt', 'jayt-v1-linux/THIRD-PARTY-NOTICES.txt', 'jayt-v1-linux/EXTRA2.txt']
        assert t.extractfile('jayt-v1-linux/THIRD-PARTY-NOTICES.txt').read() == b'notices\n'
    assert rel.main(['archive', 'jayt-v1-win', str(f), '--extra', str(n), '--out', str(out), '--zip']) == 0
    with zipfile.ZipFile(out / 'jayt-v1-win.zip') as z:
        assert 'jayt-v1-win/THIRD-PARTY-NOTICES.txt' in z.namelist()
    # a missing extra file, or two files of one name, is an error and no archive is written
    assert rel.main(['archive', 'bad', str(f), '--extra', str(tmp_path / 'nope.txt'), '--out', str(out)]) == 1
    assert rel.main(['archive', 'bad', str(f), '--extra', str(f), '--out', str(out)]) == 1
    assert not (out / 'bad.tar.gz').exists()


def test_checksums_cover_every_file_and_are_idempotent(tmp_path):
    (tmp_path / 'a.bin').write_bytes(b'a')
    (tmp_path / 'b.bin').write_bytes(b'b')
    assert rel.main(['checksums', str(tmp_path)]) == 0
    first = (tmp_path / 'SHA256SUMS').read_text(encoding='utf-8')
    assert first.splitlines()[0].endswith('  a.bin') and len(first.splitlines()) == 2
    assert rel.main(['checksums', str(tmp_path)]) == 0
    assert (tmp_path / 'SHA256SUMS').read_text(encoding='utf-8') == first
    empty = tmp_path / 'empty'
    empty.mkdir()
    assert rel.main(['checksums', str(empty)]) == 1


def make_tgz(path, meta):
    with tarfile.open(path, 'w:gz') as t:
        for name, data in (('package/package.json', json.dumps(meta).encode()), ('package/dist/index.js', b'x')):
            info = tarfile.TarInfo(name)
            info.size = len(data)
            t.addfile(info, io.BytesIO(data))
        d = tarfile.TarInfo('package/dist')
        d.type = tarfile.DIRTYPE
        t.addfile(d)


def test_npm_retarget_scopes_the_package_for_github_packages(tmp_path):
    src = tmp_path / 'jayt-0.1.0.tgz'
    make_tgz(src, {'name': 'jayt', 'version': '0.1.0', 'private': True})
    out = tmp_path / 'o'
    assert rel.main(['npm-retarget', str(src), '--repo', 'Some-Owner/jayt', '--out', str(out)]) == 0
    with tarfile.open(out / 'some-owner-jayt-0.1.0.tgz') as t:
        meta = json.load(t.extractfile('package/package.json'))
        assert t.extractfile('package/dist/index.js').read() == b'x'
    assert meta['name'] == '@some-owner/jayt' and 'private' not in meta
    assert meta['publishConfig'] == {'registry': 'https://npm.pkg.github.com'}
    assert meta['repository']['url'].endswith('Some-Owner/jayt.git')


def test_desktop_assets_are_renamed_and_hashed(tmp_path):
    b = tmp_path / 'bundle'
    for folder, fname in (('appimage', 'jayt_0.1.0_amd64.AppImage'), ('deb', 'jayt_0.1.0_amd64.deb'),
                          ('nsis', 'jayt_0.1.0_x64-setup.exe'), ('macos', 'jayt.app')):
        (b / folder).mkdir(parents=True)
        (b / folder / fname).write_bytes(fname.encode())
    out = tmp_path / 'out'
    assert rel.main(['desktop-assets', str(b), 'jayt-desktop-v1-x', '--out', str(out)]) == 0
    assert sorted(p.name for p in out.iterdir()) == sorted([
        'jayt-desktop-v1-x.AppImage', 'jayt-desktop-v1-x.AppImage.sha256', 'jayt-desktop-v1-x.deb',
        'jayt-desktop-v1-x.deb.sha256', 'jayt-desktop-v1-x-setup.exe', 'jayt-desktop-v1-x-setup.exe.sha256'])
    deb = out / 'jayt-desktop-v1-x.deb'
    assert deb.read_bytes() == b'jayt_0.1.0_amd64.deb'
    assert (out / 'jayt-desktop-v1-x.deb.sha256').read_text(encoding='utf-8') == '%s  %s\n' % (rel.sha256_file(deb), deb.name)


def test_desktop_assets_refuse_no_bundle_and_two_of_a_kind(tmp_path, capsys):
    (tmp_path / 'b' / 'dmg').mkdir(parents=True)
    assert rel.main(['desktop-assets', str(tmp_path / 'b'), 'n', '--out', str(tmp_path / 'o')]) == 1
    assert 'no bundle found' in capsys.readouterr().err
    (tmp_path / 'b' / 'dmg' / 'a.dmg').write_bytes(b'1')
    (tmp_path / 'b' / 'dmg' / 'b.dmg').write_bytes(b'2')
    with pytest.raises(rel.ReleaseError, match='more than one'):
        rel.cmd_desktop_assets(tmp_path / 'b', 'n', tmp_path / 'o')
    with pytest.raises(rel.ReleaseError, match='no bundle'):
        rel.cmd_desktop_assets(tmp_path / 'missing', 'n', tmp_path / 'o')


def test_npm_retarget_refuses_bad_input(tmp_path, capsys):
    with pytest.raises(rel.ReleaseError):
        rel.cmd_npm_retarget(tmp_path / 'x.tgz', 'no-slash', tmp_path)
    empty = tmp_path / 'e.tgz'
    with tarfile.open(empty, 'w:gz') as t:
        t.addfile(tarfile.TarInfo('package/other'), io.BytesIO(b''))
    with pytest.raises(rel.ReleaseError, match='no package/package.json'):
        rel.cmd_npm_retarget(empty, 'o/r', tmp_path / 'o')
    assert rel.main(['npm-retarget', str(empty), '--repo', 'o/r', '--out', str(tmp_path / 'o')]) == 1


def test_git_failure_is_a_release_error(tmp_path):
    with pytest.raises(rel.ReleaseError):
        rel.git(tmp_path / 'missing', 'log')


def test_the_workflow_calls_only_things_that_exist_and_publishes_nothing_by_itself():
    wf = (ROOT / '.github/workflows/release.yml').read_text(encoding='utf-8')
    for sub in ('check', 'notes', 'archive', 'checksums', 'npm-retarget', 'desktop-assets'):
        assert 'release.py %s' % sub in wf
    assert '--draft' in wf
    assert 'TODO(desktop)' not in wf and 'tauri-action' not in wf
    for signing in ('APPLE_', 'TAURI_SIGNING', 'WINDOWS_CERTIFICATE'):
        assert signing not in wf
    assert wf.count('contents: write') == 1 and wf.count('packages: write') == 1
    assert 'default: false' in wf and 'inputs.publish_npm' in wf
    for forbidden in ('cargo publish', 'twine', 'maturin publish', 'registry.npmjs.org', 'pypi'):
        assert forbidden not in wf
