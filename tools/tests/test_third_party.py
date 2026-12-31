import importlib.util
import json
import os
import pathlib
import shutil

import pytest

ROOT = pathlib.Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location('third_party', ROOT / 'tools' / 'third_party.py')
tp = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(tp)

ALLOWED = {'MIT', 'Apache-2.0', 'Apache-2.0 WITH LLVM-exception', 'BSD-3-Clause', 'Unicode-3.0'}

DENY = """
[licenses]
version = 2
# comment with "quotes" MIT-fake
allow = [
    "MIT",   # inline
    "Apache-2.0",
    "Apache-2.0 WITH LLVM-exception",
]
exceptions = [
    { crate = "serialport", allow = ["MPL-2.0"] },
]
[bans]
allow = ["not-a-licence"]
"""


# --- policy ----------------------------------------------------------------------------------------------------------

def test_policy_is_read_from_deny_toml(tmp_path):
    (tmp_path / 'deny.toml').write_text(DENY, encoding='utf-8')
    allowed, exceptions = tp.read_policy(tmp_path)
    assert allowed == {'MIT', 'Apache-2.0', 'Apache-2.0 WITH LLVM-exception'}
    assert exceptions == {'serialport': {'MPL-2.0'}}


def test_policy_of_the_real_repository_has_the_permissive_licences():
    allowed, _ = tp.read_policy(ROOT)
    assert {'MIT', 'Apache-2.0'} <= allowed


def test_policy_errors(tmp_path):
    (tmp_path / 'deny.toml').write_text('[bans]\n', encoding='utf-8')
    with pytest.raises(tp.NoticeError):
        tp.read_policy(tmp_path)
    (tmp_path / 'deny.toml').write_text('[licenses]\nversion = 2\n', encoding='utf-8')
    with pytest.raises(tp.NoticeError):
        tp.read_policy(tmp_path)


# --- SPDX expressions ------------------------------------------------------------------------------------------------

@pytest.mark.parametrize('expr,ok', [
    ('MIT', True),
    ('GPL-3.0-only', False),
    ('MIT OR GPL-3.0-only', True),
    ('GPL-3.0-only OR MIT', True),
    ('MIT AND GPL-3.0-only', False),
    ('MIT AND Apache-2.0', True),
    ('(MIT OR GPL-3.0-only) AND Apache-2.0', True),
    ('(GPL-3.0-only OR LGPL-2.1-only) AND MIT', False),
    ('Apache-2.0 WITH LLVM-exception', True),
    ('Apache-2.0 WITH Classpath-exception-2.0', True),  # an extra permission on an allowed licence
    ('GPL-2.0-only WITH Classpath-exception-2.0', False),
    ('MIT/Apache-2.0', True),
    ('MIT / GPL-3.0-only', True),
    ('mit or apache-2.0', True),
    ('0BSD OR MIT OR Apache-2.0', True),
    ('Unlicense', False),
])
def test_expressions(expr, ok):
    assert tp.satisfied(expr, ALLOWED) is ok


@pytest.mark.parametrize('expr', ['', 'MIT OR', '(MIT', 'MIT AND AND Apache-2.0', 'MIT WITH', 'MIT Apache-2.0', ')'])
def test_malformed_expressions_raise(expr):
    with pytest.raises(tp.NoticeError):
        tp.satisfied(expr, ALLOWED)


def entry(name, lic, eco='cargo', version='1.0.0', d=None):
    return {'eco': eco, 'name': name, 'version': version, 'license': lic, 'url': 'u/%s' % name, 'dir': d or pathlib.Path('/nope')}


def test_refusals():
    ok = [entry('a', 'MIT'), entry('b', 'GPL-3.0-only OR Apache-2.0')]
    assert tp.refusals(ok, ALLOWED, {}) == []
    bad = tp.refusals([entry('c', 'GPL-3.0-only'), entry('d', ''), entry('e', 'MIT OR'), entry('f', 'MIT', eco='npm')], ALLOWED, {})
    assert len(bad) == 3 and 'cargo c 1.0.0' in bad[0] and 'allow list' in bad[0]
    assert 'no licence expression' in bad[1] and 'cargo e' in bad[2]


def test_per_crate_exceptions_apply_to_that_crate_only():
    ex = {'serialport': {'MPL-2.0'}}
    assert tp.refusals([entry('serialport', 'MPL-2.0')], ALLOWED, ex) == []
    assert tp.refusals([entry('other', 'MPL-2.0')], ALLOWED, ex) != []
    assert tp.refusals([entry('serialport', 'MPL-2.0', eco='npm')], ALLOWED, ex) != []


# --- Rust closure ----------------------------------------------------------------------------------------------------

def pkg(name, lic='MIT', source='registry+https://github.com/rust-lang/crates.io-index', root=pathlib.Path('/reg')):
    return {'id': 'id-%s' % name, 'name': name, 'version': '1.0.0', 'license': lic, 'source': source,
            'manifest_path': str(root / name / 'Cargo.toml')}


def meta(packages, members, edges):
    """edges: {name: [(dep, kind)]} with kind None, 'dev' or 'build'."""
    return {
        'packages': packages, 'workspace_members': ['id-%s' % m for m in members],
        'resolve': {'nodes': [{'id': 'id-%s' % n, 'deps': [
            {'name': d, 'pkg': 'id-%s' % d, 'dep_kinds': [{'kind': k, 'target': None}]} for d, k in deps]}
            for n, deps in edges.items()]},
    }


def test_closure_has_normal_dependencies_only():
    m = meta(
        [pkg('app', source=None), pkg('lib', source=None), pkg('norm'), pkg('trans'), pkg('devonly'), pkg('buildonly'),
         pkg('devtrans'), pkg('buildtrans'), pkg('both')],
        ['app', 'lib'],
        {'app': [('lib', None), ('norm', None), ('devonly', 'dev'), ('buildonly', 'build'), ('both', 'dev'), ('both', None)],
         'lib': [('trans', None)], 'norm': [('trans', None)], 'devonly': [('devtrans', None)],
         'buildonly': [('buildtrans', None)], 'trans': [], 'both': [], 'devtrans': [], 'buildtrans': []})
    names = sorted(e['name'] for e in tp.cargo_entries(m))
    assert names == ['both', 'norm', 'trans']  # no workspace crate, no dev-only, no build-only, nothing below them


def test_closure_of_all_members_and_exclusion():
    m = meta([pkg('a', source=None), pkg('b', source=None), pkg('x'), pkg('y')], ['a', 'b'],
             {'a': [('x', None)], 'b': [('y', None)], 'x': [], 'y': []})
    assert sorted(e['name'] for e in tp.cargo_entries(m)) == ['x', 'y']
    assert [e['name'] for e in tp.cargo_entries(m, exclude=['b'])] == ['x']


def test_cargo_entry_fields_and_unknown_sources():
    m = meta([pkg('a', source=None), pkg('x', 'Zlib')], ['a'], {'a': [('x', None)], 'x': []})
    (e,) = tp.cargo_entries(m)
    assert (e['eco'], e['name'], e['version'], e['license']) == ('cargo', 'x', '1.0.0', 'Zlib')
    assert e['url'] == 'https://crates.io/crates/x/1.0.0' and e['dir'] == pathlib.Path('/reg/x')
    m = meta([pkg('a', source=None), pkg('g', source='git+https://example.org/g')], ['a'], {'a': [('g', None)], 'g': []})
    with pytest.raises(tp.NoticeError):
        tp.cargo_entries(m)


KIT_REV = 'a' * 40
KIT = {'repository': 'https://example.org/org/kit', 'rev': KIT_REV}


def kit_meta(source, root=pathlib.Path('/cache/checkouts/kit-0123456789abcdef') / KIT_REV[:7]):
    return meta([pkg('a', source=None), pkg('kit-a', source=source, root=root / 'crates')], ['a'],
                {'a': [('kit-a', None)], 'kit-a': []})


def test_a_kit_crate_at_the_pinned_commit_is_accepted():
    source = 'git+%s?rev=%s#%s' % (KIT['repository'], KIT_REV, KIT_REV)
    (e,) = tp.cargo_entries(kit_meta(source), kit=KIT)
    assert (e['name'], e['version'], e['license']) == ('kit-a', '1.0.0', 'MIT')
    assert e['url'] == 'https://example.org/org/kit/tree/' + KIT_REV
    assert e['root_dir'].name == KIT_REV[:7]
    assert not str(e['url']).startswith('/')


@pytest.mark.parametrize('source', [
    'git+https://example.org/org/other?rev=%s#%s' % (KIT_REV, KIT_REV),  # another repository
    'git+https://example.org/org/kit?rev=%s#%s' % ('b' * 40, 'b' * 40),  # the kit at another commit
    'git+https://example.org/org/kit',  # no commit
])
def test_other_git_sources_are_refused_and_the_message_names_crate_and_source(source):
    with pytest.raises(tp.NoticeError) as e:
        tp.cargo_entries(kit_meta(source), kit=KIT)
    assert 'kit-a' in str(e.value) and source in str(e.value)


def test_a_git_source_is_refused_when_the_pin_is_missing():
    source = 'git+%s?rev=%s#%s' % (KIT['repository'], KIT_REV, KIT_REV)
    with pytest.raises(tp.NoticeError) as e:
        tp.cargo_entries(kit_meta(source))
    assert 'kit-a' in str(e.value) and source in str(e.value)


def test_the_kit_pin_is_read_and_a_bad_pin_is_none(tmp_path):
    (tmp_path / 'tools').mkdir()
    assert tp.load_kit_pin(tmp_path) is None
    pin = tmp_path / 'tools' / 'kit_pin.json'
    pin.write_text('{', encoding='utf-8')
    assert tp.load_kit_pin(tmp_path) is None
    pin.write_text(json.dumps({'repository': 'r', 'rev': 'abc', 'tag': None}), encoding='utf-8')
    assert tp.load_kit_pin(tmp_path) is None
    pin.write_text(json.dumps({'repository': 'r', 'rev': KIT_REV, 'tag': None}), encoding='utf-8')
    assert tp.load_kit_pin(tmp_path) == {'repository': 'r', 'rev': KIT_REV}
    pin.write_text('[]', encoding='utf-8')
    assert tp.load_kit_pin(tmp_path) is None


def test_the_checkout_root_is_the_directory_of_the_short_commit(tmp_path):
    assert tp.checkout_root(pathlib.Path('/x/' + KIT_REV[:7] + '/crates/c'), KIT) == pathlib.Path('/x/' + KIT_REV[:7])
    assert tp.checkout_root(pathlib.Path('/x/y/crates/c'), KIT) is None


def test_a_kit_crate_without_a_licence_file_gets_the_root_licence(tmp_path):
    root = tmp_path / KIT_REV[:7]
    crate = root / 'crates' / 'kit-a'
    crate.mkdir(parents=True)
    (root / 'LICENSE').write_text('KIT ROOT LICENCE\n', encoding='utf-8')
    (root / 'LICENSE-OTHER').write_text('NOT THIS\n', encoding='utf-8')
    e = entry('kit-a', 'MIT', d=crate)
    e['root_dir'] = root
    e['url'] = 'u/kit-a'
    out = tp.render([e])
    assert '----- LICENSE -----\n\nKIT ROOT LICENCE\n' in out and 'NOT THIS' not in out
    assert 'ships no licence or notice file' not in out and str(tmp_path) not in out
    assert out == tp.render([e])
    # a crate with a licence file of its own keeps it; with no root file the existing text stands
    (crate / 'LICENSE-MIT').write_text('OWN\n', encoding='utf-8')
    assert 'OWN' in tp.render([e]) and 'KIT ROOT' not in tp.render([e])
    (crate / 'LICENSE-MIT').unlink()
    (root / 'LICENSE').unlink()
    assert 'ships no licence or notice file' in tp.render([e])


def test_path_dependencies_outside_the_workspace_are_left_out():
    m = meta([pkg('a', source=None), pkg('p', source=None)], ['a'], {'a': [('p', None)], 'p': []})
    assert tp.cargo_entries(m) == []


# --- licence files ---------------------------------------------------------------------------------------------------

def test_licence_files_are_found_case_insensitively(tmp_path):
    for name in ('LICENSE-MIT', 'license-apache', 'Copying.txt', 'NOTICE', 'copyright', 'Licence.md', 'README.md', 'lib.rs',
                 'unrelated-license-in-name.txt'):
        (tmp_path / name).write_bytes(('text of %s\r\n' % name).encode('utf-8'))
    (tmp_path / 'LICENSES').mkdir()  # a directory is not a licence file
    names = [n for n, _ in tp.licence_files(tmp_path)]
    assert names == ['Copying.txt', 'copyright', 'Licence.md', 'license-apache', 'LICENSE-MIT', 'NOTICE']
    text = dict(tp.licence_files(tmp_path))['NOTICE']
    assert text == 'text of NOTICE\n'  # CRLF -> LF, one final newline


def test_licence_files_of_a_missing_directory_is_empty(tmp_path):
    assert tp.licence_files(tmp_path / 'absent') == []


def test_invalid_utf8_does_not_break_the_output(tmp_path):
    (tmp_path / 'LICENSE').write_bytes(b'Copyright \xa9 someone\n')
    ((_, text),) = tp.licence_files(tmp_path)
    assert 'Copyright' in text and 'someone' in text


# --- rendering -------------------------------------------------------------------------------------------------------

def test_render_lists_files_mpl_line_and_missing_files(tmp_path):
    a = tmp_path / 'a'
    a.mkdir()
    (a / 'LICENSE-MIT').write_text('MIT TEXT a\n', encoding='utf-8')
    (a / 'NOTICE').write_text('NOTICE a\n', encoding='utf-8')
    b = tmp_path / 'b'
    b.mkdir()
    c = tmp_path / 'c'
    c.mkdir()
    (c / 'LICENSE').write_text('MPL TEXT\n', encoding='utf-8')
    out = tp.render([entry('zz', 'MIT', 'npm', d=a), entry('b', 'MIT', d=b), entry('a', 'MIT OR Apache-2.0', d=a),
                     entry('serialport', 'MPL-2.0', d=c)])
    assert out.index('cargo: a 1.0.0') < out.index('cargo: b 1.0.0') < out.index('cargo: serialport') < out.index('npm: zz')
    assert 'distributed under the MIT licence (see LICENSE in the source)' in out and (ROOT / 'LICENSE').is_file()
    assert 'License: MIT OR Apache-2.0' in out and 'Source: u/a' in out
    assert '----- LICENSE-MIT -----\n\nMIT TEXT a\n' in out and '----- NOTICE -----' in out
    assert out.count('Source Code Form: u/serialport (used unchanged)') == 1
    assert 'Source Code Form: u/a' not in out
    assert 'ships no licence or notice file' in out
    assert out.rstrip().endswith('- cargo b 1.0.0')
    assert 'Packages without a licence or notice file: 1' in out
    assert str(tmp_path) not in out  # no absolute paths


def test_render_is_deterministic_and_independent_of_input_order(tmp_path):
    a = tmp_path / 'a'
    a.mkdir()
    (a / 'LICENSE').write_text('T\n', encoding='utf-8')
    es = [entry('x', 'MIT', d=a), entry('y', 'MIT', d=a), entry('x', 'MIT', 'npm', '2.0.0', d=a), entry('x', 'MIT', version='0.9.0', d=a)]
    first = tp.render(es)
    assert tp.render(es) == first and tp.render(list(reversed(es))) == first
    assert first.index('cargo: x 0.9.0') < first.index('cargo: x 1.0.0') < first.index('cargo: y') < first.index('npm: x 2.0.0')
    assert '\r' not in first


def test_embed_html_escapes_comment_end():
    out = tp.embed_html('<html></html>\n', 'a --> b\n')
    assert out.endswith('-->\n') and out.count('-->') == 1 and '<html></html>' in out


# --- npm closure (a fake pnpm layout) --------------------------------------------------------------------------------

def write_pkg(d, name, version='1.0.0', lic='MIT', deps=None, optional=None, extra=None):
    d.mkdir(parents=True, exist_ok=True)
    meta_ = {'name': name, 'version': version, 'license': lic}
    if deps:
        meta_['dependencies'] = deps
    if optional:
        meta_['optionalDependencies'] = optional
    meta_.update(extra or {})
    (d / 'package.json').write_text(json.dumps(meta_), encoding='utf-8')
    (d / 'LICENSE').write_text('licence of %s\n' % name, encoding='utf-8')


def link(src, dst):
    dst.parent.mkdir(parents=True, exist_ok=True)
    try:
        os.symlink(src, dst, target_is_directory=True)
    except OSError:  # pragma: no cover - Windows without the symlink privilege
        pytest.skip('symlinks not available')


def pnpm_store(root, name, version):
    """The directory of a third-party package in a pnpm layout: node_modules/.pnpm/<name@ver>/node_modules/<name>."""
    return root / 'node_modules' / '.pnpm' / ('%s@%s' % (name.replace('/', '+'), version)) / 'node_modules' / name


@pytest.fixture
def npm_tree(tmp_path):
    root = tmp_path / 'repo'
    (root / 'pnpm-workspace.yaml').parent.mkdir(parents=True)
    (root / 'pnpm-workspace.yaml').write_text('packages:\n  - packages/*\n  - apps/*\nautoInstallPeers: false\n', encoding='utf-8')
    lib = root / 'packages' / 'lib'
    app = root / 'apps' / 'web'
    write_pkg(lib, 'lib', deps={'runtime': '1.0.0', '@s/scoped': '1.0.0'}, extra={'devDependencies': {'devtool': '1'}})
    write_pkg(app, 'web', deps={'lib': 'workspace:*'}, extra={'devDependencies': {'svelte': '1', 'devtool': '1'}})
    runtime = pnpm_store(root, 'runtime', '1.0.0')
    write_pkg(runtime, 'runtime', deps={'sub': '2.0.0'}, optional={'native-other-os': '1'})
    sub = pnpm_store(root, 'sub', '2.0.0')
    write_pkg(sub, 'sub', version='2.0.0', lic='ISC')
    scoped = pnpm_store(root, '@s/scoped', '1.0.0')
    write_pkg(scoped, '@s/scoped', lic='Apache-2.0')
    scoped_parent = root / 'node_modules' / '.pnpm' / '@s+scoped@1.0.0' / 'node_modules'
    link(sub, scoped_parent / 'sub')  # scoped depends on sub via the sibling link of its store folder
    write_pkg(pnpm_store(root, 'devtool', '1.0.0'), 'devtool', lic='GPL-3.0-only')
    write_pkg(pnpm_store(root, 'svelte', '1.0.0'), 'svelte')
    link(runtime, lib / 'node_modules' / 'runtime')
    link(scoped, lib / 'node_modules' / '@s' / 'scoped')
    link(pnpm_store(root, 'devtool', '1.0.0'), lib / 'node_modules' / 'devtool')
    link(lib, app / 'node_modules' / 'lib')
    link(pnpm_store(root, 'svelte', '1.0.0'), app / 'node_modules' / 'svelte')
    link(sub, runtime.parent / 'sub')
    # scoped's own manifest lists sub
    write_pkg(scoped, '@s/scoped', lic='Apache-2.0', deps={'sub': '2.0.0'})
    return root


def test_workspace_package_dirs(npm_tree):
    assert [d.relative_to(npm_tree).as_posix() for d in tp.workspace_package_dirs(npm_tree)] == ['packages/lib', 'apps/web']


def test_npm_closure_is_runtime_only_without_workspace_packages(npm_tree):
    es = tp.npm_entries(npm_tree)
    assert sorted(e['name'] for e in es) == ['@s/scoped', 'runtime', 'sub']  # no devtool, no svelte, no lib/web
    sub = next(e for e in es if e['name'] == 'sub')
    assert sub['version'] == '2.0.0' and sub['license'] == 'ISC'
    assert sub['url'] == 'https://www.npmjs.com/package/sub/v/2.0.0'
    assert [n for n, _ in tp.licence_files(sub['dir'])] == ['LICENSE']


def test_npm_bundled_dev_dependencies_and_exclusion(npm_tree):
    es = tp.npm_entries(npm_tree, bundled={'apps/web': ['svelte']})
    assert 'svelte' in [e['name'] for e in es] and 'devtool' not in [e['name'] for e in es]
    es = tp.npm_entries(npm_tree, exclude=['packages/lib'])
    assert es == []


def test_npm_missing_runtime_dependency_and_missing_install(npm_tree):
    shutil.rmtree(npm_tree / 'node_modules' / '.pnpm' / 'sub@2.0.0')
    for p in (npm_tree / 'node_modules' / '.pnpm').rglob('sub'):
        if p.is_symlink():
            p.unlink()
    with pytest.raises(tp.NoticeError, match='not installed'):
        tp.npm_entries(npm_tree)
    shutil.rmtree(npm_tree / 'packages' / 'lib' / 'node_modules')
    with pytest.raises(tp.NoticeError, match='node_modules is missing'):
        tp.npm_entries(npm_tree)


def test_npm_licence_field_variants():
    assert tp._licence_of({'license': 'MIT'}) == 'MIT'
    assert tp._licence_of({'license': {'type': 'ISC'}}) == 'ISC'
    assert tp._licence_of({'licenses': [{'type': 'MIT'}, {'type': 'Apache-2.0'}]}) == 'MIT OR Apache-2.0'
    assert tp._licence_of({}) == ''


# --- command line ----------------------------------------------------------------------------------------------------

def make_repo(tmp_path, monkeypatch, licence='MIT'):
    root = tmp_path / 'repo'
    root.mkdir()
    (root / 'deny.toml').write_text(DENY, encoding='utf-8')
    crate = tmp_path / 'reg' / 'dep'
    crate.mkdir(parents=True)
    (crate / 'LICENSE-MIT').write_text('MIT text\n', encoding='utf-8')
    m = meta([pkg('app', source=None, root=tmp_path / 'reg'), pkg('dep', licence, root=tmp_path / 'reg')], ['app'],
             {'app': [('dep', None)], 'dep': []})
    monkeypatch.setattr(tp, 'cargo_metadata', lambda r: m)
    return root


def test_main_check_and_out(tmp_path, monkeypatch, capsys):
    root = make_repo(tmp_path, monkeypatch)
    assert tp.main(['--root', str(root), '--check']) == 0
    assert not (root / 'release').exists()
    out = tmp_path / 'release' / 'THIRD-PARTY-NOTICES.txt'
    assert tp.main(['--root', str(root), '--out', str(out)]) == 0
    first = out.read_bytes()
    assert b'cargo: dep 1.0.0' in first and b'MIT text' in first and b'\r' not in first
    assert tp.main(['--root', str(root), '--out', str(out)]) == 0
    assert out.read_bytes() == first  # run twice, same bytes


def test_main_refuses_a_disallowed_licence_and_writes_nothing(tmp_path, monkeypatch, capsys):
    root = make_repo(tmp_path, monkeypatch, licence='GPL-3.0-only')
    out = tmp_path / 'n.txt'
    assert tp.main(['--root', str(root), '--check']) == 1
    assert tp.main(['--root', str(root), '--out', str(out)]) == 1
    assert not out.exists()
    err = capsys.readouterr().err
    assert 'cargo dep 1.0.0' in err and 'GPL-3.0-only' in err


def test_main_needs_the_sources_on_disk_but_check_does_not(tmp_path, monkeypatch):
    root = make_repo(tmp_path, monkeypatch)
    shutil.rmtree(tmp_path / 'reg' / 'dep')
    assert tp.main(['--root', str(root), '--check']) == 0
    assert tp.main(['--root', str(root), '--out', str(tmp_path / 'n.txt')]) == 1


def test_main_check_skips_npm_when_not_installed_but_out_fails(tmp_path, monkeypatch, capsys):
    root = make_repo(tmp_path, monkeypatch)
    (root / 'pnpm-workspace.yaml').write_text('packages:\n  - packages/*\n', encoding='utf-8')
    write_pkg(root / 'packages' / 'p', 'p', deps={'x': '1'})
    assert tp.main(['--root', str(root), '--check']) == 0
    assert 'npm part skipped' in capsys.readouterr().out
    assert tp.main(['--root', str(root), '--out', str(tmp_path / 'n.txt')]) == 1


def test_main_embed_html(tmp_path):
    page = tmp_path / 'index.html'
    page.write_text('<html>x</html>\n', encoding='utf-8')
    n = tmp_path / 'n.txt'
    n.write_text('NOTICES\n', encoding='utf-8')
    assert tp.main(['--embed-html', str(page), '--notices', str(n)]) == 0
    assert page.read_text(encoding='utf-8') == '<html>x</html>\n<!--\nNOTICES\n-->\n'
    assert tp.main(['--embed-html', str(page)]) == 1


def test_main_needs_an_action():
    with pytest.raises(SystemExit):
        tp.main([])


def test_cargo_metadata_errors(tmp_path, monkeypatch):
    monkeypatch.setenv('PATH', str(tmp_path))
    with pytest.raises(tp.NoticeError, match='cargo is not installed'):
        tp.cargo_metadata(tmp_path)


def test_the_workflow_generates_and_ships_the_notices():
    wf = (ROOT / '.github/workflows/release.yml').read_text(encoding='utf-8')
    assert 'tools/third_party.py --out' in wf
    assert 'release.py archive' in wf and '--extra notices/THIRD-PARTY-NOTICES.txt' in wf
    assert '--embed-html' in wf and 'crates/jayt-py/python/jayt/' in wf and 'packages/jayt-js/' in wf
    assert 'name: release-notices' in wf


# --- the real repository ---------------------------------------------------------------------------------------------

@pytest.mark.integration
def test_real_repository_notices():
    if shutil.which('cargo') is None:
        pytest.skip('cargo is not installed')
    allowed, exceptions = tp.read_policy(ROOT)
    entries = tp.cargo_entries(tp.cargo_metadata(ROOT), kit=tp.load_kit_pin(ROOT))
    names = {e['name'] for e in entries}
    assert 'serialport' in names and {'serde', 'regex'} & names
    assert not names & {'jayt-core', 'jayt-cli', 'jayt-py', 'jayt-wasm', 'jayt-serial'}
    assert tp.refusals(entries, allowed, exceptions) == []
    # a kit crate can have a licence that starts with MIT, too: select a registry crate
    mit = next(e for e in entries if e['license'].startswith('MIT') and e['url'].startswith('https://crates.io/crates/'))
    kit = [e for e in entries if e['name'].startswith('rigpack-')]
    assert kit and all(e['url'].startswith('https://github.com/oe1ebg/rigpack/tree/') for e in kit)
    serial = next(e for e in entries if e['name'] == 'serialport')
    if serial['dir'].is_dir():  # the sources are on disk after a build or `cargo fetch`
        text = tp.render([serial, mit] if mit['dir'].is_dir() else [serial])
        assert 'Source Code Form: https://crates.io/crates/serialport/' in text
        assert 'Mozilla Public License' in text
