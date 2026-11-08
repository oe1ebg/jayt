"""Unit tier for tools/check_no_radio_data.py. Positives are the synthetic fixtures of conformance/ (made up) and
documents generated here; nothing real is read."""
import json
import pathlib
import subprocess
import sys

import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import check_no_radio_data as nr  # noqa: E402

ROOT = pathlib.Path(__file__).resolve().parents[2]
FILES = ROOT / 'conformance' / 'files'
SPEC = nr.Spec()
BINARY = sorted(p for p in FILES.iterdir() if p.suffix in ('.bin', '.dat', '.FT3185', '.FTX1', '.FTX-1'))


def format_of(path):
    info = path.with_suffix('.info.json')
    return json.loads(info.read_text(encoding='utf-8'))['format'] if info.exists() else None


@pytest.mark.parametrize('path', BINARY, ids=lambda p: p.name)
def test_every_synthetic_radio_file_is_recognised_by_content(path):
    assert nr.detect_binary(path.read_bytes(), SPEC) is not None


def test_every_format_of_the_spec_is_covered_by_a_fixture():
    got = {nr.detect_binary(p.read_bytes(), SPEC) for p in BINARY}
    assert {'ftx1_image', 'ftx1_adms', 'ftx1_rt', 'ftx1_sd', 'ft3185_image', 'ft3185_rt'} <= got


def test_the_clone_stream_is_recognised():
    start = bytes.fromhex('53030056')
    data = start + b'\x54\x00\x00\x00' + b'AH087N' + bytes(100) + bytes.fromhex('450146')
    assert nr.detect_binary(data, SPEC) == 'ft3185_wire'
    assert nr.detect_binary(data[:-1] + b'\x00', SPEC) is None
    assert nr.detect_binary(start, SPEC) is None


def test_the_name_does_not_matter_only_the_content():
    p = BINARY[0]
    assert nr.check_files([('notes.txt', p.read_bytes())], SPEC)
    assert not nr.check_files([('image.bin', b'just text')], SPEC)


def test_the_size_and_model_code_are_needed():
    ft = next(p for p in BINARY if format_of(p) == 'ft3185_image').read_bytes()
    assert nr.detect_binary(ft, SPEC) == 'ft3185_image'
    assert nr.detect_binary(ft + b'\0', SPEC) is None
    assert nr.detect_binary(b'XXXXXX' + ft[6:], SPEC) is None
    assert nr.detect_binary(bytes(129011), SPEC) == 'ftx1_image'


def test_json_and_yaml_radio_documents():
    doc = {'radio': 'FTX-1', 'source': {'format': 'ftx1_image'}, 'channels': []}
    assert nr.classify(json.dumps(doc).encode(), SPEC) == 'radio json document'
    assert nr.classify(b'radio: FT-3185\nsource:\n  format: ft3185_image\n', SPEC) == 'radio yaml document'
    seen = 0
    for p in sorted(FILES.glob('*.json')):
        text = p.read_bytes()
        d = json.loads(text)
        if isinstance(d, dict) and d.get('radio') and 'source' in d:
            assert nr.classify(text, SPEC), p.name
            seen += 1
    assert seen > 10


def test_the_yaml_that_jayt_emits_is_recognised():
    """`jayt export --format yaml` writes block style with indented sequences and quoted look-alikes; PyYAML (a
    YAML 1.1 reader, the stricter one) must read the same document back, and the guard must catch it."""
    text = (
        'channels:\n'
        '  - dcs: "023"\n'
        '    name: MAXBCD\n'
        '    slot: 0\n'
        '    tone: "OFF"\n'
        '    rpt: +\n'
        '    ctcss_hz: "254.1"\n'
        '    step: 9k\n'
        '    note: "line one\\nline two"\n'
        '    empty: ""\n'
        '    hex: "00ff"\n'
        '    tags: []\n'
        '  - slot: 1\n'
        'radio: FT-3185\n'
        'source:\n'
        '  file:\n'
        '    sha256: e266a2833d\n'
        '    size: 6356\n'
        '  format: ft3185_image\n'
    ).encode()
    assert nr.classify(text, SPEC) == 'radio yaml document'
    import yaml
    doc = yaml.safe_load(text)
    ch = doc['channels'][0]
    assert (ch['dcs'], ch['tone'], ch['rpt'], ch['ctcss_hz'], ch['step']) == ('023', 'OFF', '+', '254.1', '9k')
    assert (ch['note'], ch['empty'], ch['hex'], ch['tags'], ch['slot']) == ('line one\nline two', '', '00ff', [], 0)
    assert doc['source']['file']['sha256'] == 'e266a2833d'


@pytest.mark.parametrize('text', [
    b'{"radio": "FTX-1"}',
    b'{"radio": "Kenwood", "source": {}}',
    b'radio: FTX-1\n',
    b'[1, 2, 3]',
    b'# the radio is nice\nname: x\n',
    b'\xff\xfe radio',
    b'',
])
def test_ordinary_files_pass(text):
    assert nr.classify(text, SPEC) is None


def test_conformance_is_skipped_and_the_report_names_the_file():
    data = BINARY[0].read_bytes()
    assert nr.check_files([('conformance/files/x.bin', data)], SPEC) == []
    hits = nr.check_files([('captures/a.bin', data)], SPEC)
    assert len(hits) == 1 and hits[0].startswith('captures/a.bin: ')


def test_main_reads_named_files_and_reports(tmp_path, capsys):
    good, bad = tmp_path / 'a.txt', tmp_path / 'b.dat'
    good.write_text('hello', encoding='utf-8')
    bad.write_bytes(BINARY[0].read_bytes())
    assert nr.main([str(good)]) == 0
    assert nr.main([str(good), str(bad)]) == 1
    assert 'b.dat' in capsys.readouterr().out
    assert nr.main([]) == 2


def test_index_and_tracked_modes(tmp_path, monkeypatch):
    repo = tmp_path / 'r'
    repo.mkdir()
    for args in (['init', '-q'], ['config', 'user.email', 'a@b'], ['config', 'user.name', 'n']):
        subprocess.run(['git', *args], cwd=repo, check=True)
    (repo / 'ok.txt').write_text('fine', encoding='utf-8')
    (repo / 'radio.bin').write_bytes(BINARY[0].read_bytes())
    subprocess.run(['git', 'add', '.'], cwd=repo, check=True)
    monkeypatch.setattr(nr, 'ROOT', repo)
    assert [n for n, _ in nr.staged_items()] == ['ok.txt', 'radio.bin']
    assert nr.main(['--staged']) == 1
    assert nr.main(['--tracked']) == 1
