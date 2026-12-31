import importlib.util
import pathlib
import shutil

import pytest

SPEC = importlib.util.spec_from_file_location(
    'check_web_bundle', pathlib.Path(__file__).resolve().parents[1] / 'check_web_bundle.py')
cwb = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(cwb)


def page(tmp_path, body):
    (tmp_path / 'index.html').write_text(body, encoding='utf-8')
    return tmp_path


def test_a_clean_page_passes_and_reports_sizes(tmp_path, capsys):
    page(tmp_path, '<script type="module">const a = 1;</script>')
    assert cwb.main(['--dist', str(tmp_path), '--no-build']) == 0
    out = capsys.readouterr().out
    assert 'bytes raw' in out and 'bytes gzip' in out


@pytest.mark.parametrize('marker', cwb.MARKERS)
def test_every_marker_fails_the_check(tmp_path, marker, capsys):
    page(tmp_path, '<script type="module">const x = {"%s": []};</script>' % marker)
    assert cwb.main(['--dist', str(tmp_path), '--no-build']) == 1
    assert marker in capsys.readouterr().err


def test_markers_are_found_in_every_text_file_below_the_output(tmp_path):
    (tmp_path / 'assets').mkdir()
    (tmp_path / 'assets' / 'a.js').write_text('x("read_allowlist")', encoding='utf-8')
    (tmp_path / 'assets' / 'b.png').write_bytes(b'read_allowlist')  # not a text file: not scanned
    assert cwb.find_markers(tmp_path) == [('assets/a.js', 'read_allowlist')]


def test_the_markers_are_keys_of_the_real_dictionaries():
    dictionaries = cwb.ROOT / 'spec' / 'dictionary'
    for name in ('protocol_ftx1.json', 'protocol_ft3185.json'):
        text = (dictionaries / name).read_text(encoding='utf-8')
        assert '"read_allowlist"' in text and '"write_set"' in text


def test_a_missing_or_empty_output_fails(tmp_path, capsys):
    assert cwb.main(['--dist', str(tmp_path / 'none'), '--no-build']) == 1
    assert cwb.main(['--dist', str(tmp_path), '--no-build']) == 1
    assert 'no build output' in capsys.readouterr().err


def fake_root(tmp_path, monkeypatch, built):
    root = tmp_path / 'repo'
    root.mkdir()
    if built:
        for rel in cwb.JAYT_BUILD_OUTPUT:
            (root / rel).parent.mkdir(parents=True, exist_ok=True)
            (root / rel).write_text('', encoding='utf-8')
    monkeypatch.setattr(cwb, 'ROOT', root)
    return root


@pytest.mark.parametrize('found, program', [(None, 'pnpm'), (r'C:\x\pnpm.cmd', r'C:\x\pnpm.cmd')])
def test_the_build_is_run_from_the_repository_root_unless_told_not_to(tmp_path, monkeypatch, found, program):
    monkeypatch.setattr(cwb.shutil, 'which', lambda name: found)
    root = fake_root(tmp_path, monkeypatch, built=True)
    (tmp_path / 'dist').mkdir()
    out = page(tmp_path / 'dist', '<p>ok</p>')
    calls = []
    assert cwb.main(['--dist', str(out)], run=lambda cmd, **kw: calls.append((cmd, kw))) == 0
    assert calls == [([program, '-F', 'web', 'build'], {'cwd': root, 'check': True})]


def test_an_unbuilt_jayt_package_fails_before_any_command(tmp_path, monkeypatch, capsys):
    fake_root(tmp_path, monkeypatch, built=False)
    calls = []
    assert cwb.main(['--dist', str(tmp_path)], run=lambda cmd, **kw: calls.append(cmd)) == 1
    assert calls == []
    assert 'pnpm -F jayt build' in capsys.readouterr().err


@pytest.mark.parametrize('built', [True, False])
def test_no_build_neither_checks_nor_builds(tmp_path, monkeypatch, built):
    fake_root(tmp_path, monkeypatch, built=built)
    (tmp_path / 'dist').mkdir()
    dist = page(tmp_path / 'dist', '<p>ok</p>')
    assert cwb.main(['--dist', str(dist), '--no-build'], run=lambda *a, **k: pytest.fail('ran')) == 0


@pytest.mark.integration
@pytest.mark.skipif(shutil.which('pnpm') is None, reason='pnpm is not installed')
@pytest.mark.skipif(bool(cwb.missing_jayt_build()),
                    reason='the jayt package is not built (run `pnpm -F jayt build` or `pnpm -r build`)')
def test_the_real_production_bundle_holds_no_protocol_dictionary():
    assert cwb.main([]) == 0
