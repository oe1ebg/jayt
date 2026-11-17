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


def test_the_build_is_run_from_the_repository_root_unless_told_not_to(tmp_path):
    page(tmp_path, '<p>ok</p>')
    calls = []
    assert cwb.main(['--dist', str(tmp_path)], run=lambda cmd, **kw: calls.append((cmd, kw))) == 0
    assert calls == [(['pnpm', '-F', 'web', 'build'], {'cwd': cwb.ROOT, 'check': True})]


@pytest.mark.integration
@pytest.mark.skipif(shutil.which('pnpm') is None, reason='pnpm is not installed')
def test_the_real_production_bundle_holds_no_protocol_dictionary():
    assert cwb.main([]) == 0
