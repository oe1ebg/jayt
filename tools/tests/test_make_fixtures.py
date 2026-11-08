"""Unit tier for tools/make_fixtures.py: generation into tmp_path, data-free and fast."""
import base64
import json
import pathlib
import struct
import sys

import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import make_fixtures as mf  # noqa: E402
import ft3185_fixtures
import rt_fixtures  # noqa: E402
import sd_fixtures  # noqa: E402

REAL = pathlib.Path(__file__).resolve().parents[2]
CASE_NAMES = ['empty', 'basic', 'categories', 'values', 'unknown_bits', 'comments', 'extra_bits', 'band_shifts', 'country_uk']


@pytest.fixture(scope='module')
def corpus(tmp_path_factory):
    d = tmp_path_factory.mktemp('corpus')
    manifest = mf.generate(d)
    return d, manifest


def files_of(d):
    return {p.relative_to(d).as_posix(): p.read_bytes() for p in sorted(d.rglob('*')) if p.is_file()}


def test_manifest_shape(corpus):
    d, manifest = corpus
    on_disk = json.loads((d / 'MANIFEST.json').read_text(encoding='utf-8'))
    assert on_disk == manifest
    assert list(manifest) == ['generator', 'files']
    assert manifest['generator'] == 'tools/make_fixtures.py'
    assert list(manifest['files']) == sorted(manifest['files'])
    fixture_files = [f for f in manifest['files'] if f.startswith('files/')]
    assert len(fixture_files) == 4 * (len(CASE_NAMES) + len(rt_fixtures.CASES) + len(sd_fixtures.CASES) + len(ft3185_fixtures.all_cases()) + len(mf.BARE_IMAGE_CASES))
    assert any(f.startswith('check/') for f in manifest['files']) and any(f.startswith('normalisation/') for f in manifest['files'])
    for rel, digest in manifest['files'].items():
        assert mf.sha256((d / rel).read_bytes()) == digest


def test_deterministic(corpus, tmp_path):
    d, _ = corpus
    mf.generate(tmp_path)
    assert files_of(d) == files_of(tmp_path)


def test_check_passes_fresh(corpus):
    d, _ = corpus
    assert mf.check(d) == []
    assert mf.main(['--check', '--out', str(d)]) == 0


def test_check_fails_after_flip_and_stray(tmp_path):
    mf.generate(tmp_path)
    target = tmp_path / 'files' / 'synthetic_ftx1_adms_basic.FTX-1'
    raw = bytearray(target.read_bytes())
    raw[1000] ^= 0x01
    target.write_bytes(bytes(raw))
    problems = mf.check(tmp_path)
    assert problems == ['differs: files/synthetic_ftx1_adms_basic.FTX-1']
    assert mf.main(['--check', '--out', str(tmp_path)]) == 1
    raw[1000] ^= 0x01
    target.write_bytes(bytes(raw))
    assert mf.check(tmp_path) == []
    (tmp_path / 'files' / 'real_looking.FTX-1').write_bytes(b'x')
    assert mf.check(tmp_path) == ['not produced by the generator: files/real_looking.FTX-1']
    (tmp_path / 'files' / 'real_looking.FTX-1').unlink()
    (tmp_path / 'protocol').mkdir(exist_ok=True)       # the generator writes the protocol corpus there
    (tmp_path / 'protocol' / 'stray.json').write_text('{}', encoding='utf-8')
    assert mf.check(tmp_path) == ['not produced by the generator: protocol/stray.json']
    (tmp_path / 'protocol' / 'stray.json').unlink()
    (tmp_path / 'MANIFEST.json').unlink()
    assert mf.check(tmp_path) == ['missing: MANIFEST.json']


def test_expected_documents_validate(corpus):
    d, _ = corpus
    validator = mf.schema_validator(mf.Dictionary())
    for name in CASE_NAMES:
        for suffix in ('.json', '.lossless.json'):
            doc = json.loads((d / 'files' / ('synthetic_ftx1_adms_%s%s' % (name, suffix))).read_text(encoding='utf-8'))
            errs = list(validator.iter_errors(doc))
            assert not errs, (name, suffix, errs[0].message[:200])


def test_plain_equals_lossless_minus_rebuild(corpus):
    d, _ = corpus
    for name in CASE_NAMES:
        base = d / 'files' / ('synthetic_ftx1_adms_' + name)
        plain = json.loads(base.with_suffix('.json').read_text(encoding='utf-8'))
        lossless = json.loads(pathlib.Path(str(base) + '.lossless.json').read_text(encoding='utf-8'))
        rebuild = lossless['vendor']['adms19'].pop('rebuild')
        assert plain == lossless
        info = json.loads(pathlib.Path(str(base) + '.info.json').read_text(encoding='utf-8'))
        data = pathlib.Path(str(base) + '.FTX-1').read_bytes()
        prefix = base64.b64decode(rebuild['nrbf_prefix_b64'])
        trailer = base64.b64decode(rebuild['nrbf_trailer_b64'])
        assert len(prefix) == info['image_offset'] == 541
        assert data == prefix + data[541:541 + info['image_length']] + trailer
        assert trailer[-1] == 0x0B
        assert plain['source']['file'] == {'size': len(data), 'sha256': mf.sha256(data)}
        assert info['file_size'] == len(data)


def test_container_fixed_values(corpus):
    d, _ = corpus
    data = (d / 'files' / 'synthetic_ftx1_adms_empty.FTX-1').read_bytes()
    assert len(data) == 136969
    assert data[:17] == bytes([0]) + struct.pack('<iiii', 1, -1, 1, 0)
    assert struct.unpack('<I', data[522:526])[0] == 129011          # memoryUsage
    assert data[531] == 15 and struct.unpack('<i', data[536:540])[0] == 129011 and data[540] == 2
    assert b'AH084M' in data[505:531]
    # comments grow the trailer
    c = (d / 'files' / 'synthetic_ftx1_adms_comments.FTX-1').read_bytes()
    assert len(c) > len(data)


# ------------------------------------------------------------------ independent dictionary-driven decoder

def load_dict():
    d = REAL / 'spec' / 'dictionary'
    fields = json.loads((d / 'fields.json').read_text(encoding='utf-8'))
    enums = json.loads((d / 'enums.json').read_text(encoding='utf-8'))
    return fields, {e['key']: {v['value']: v['name'] for v in e['values']} for e in enums['enums']}


def set_path(doc, dotted, value):
    parts = dotted.split('.')
    for p in parts[:-1]:
        doc = doc.setdefault(p, {})
    doc[parts[-1]] = value


def decode_record(fields, enums, rk, raw):
    doc = {}
    mask = [0xFF] * len(raw)

    def walk(rk, base):
        for f in fields['fields']:
            if f['record'] != rk:
                continue
            off = base + f['offset']
            if f['type'] == 'record':
                walk(f['element'], off)
                continue
            if f['kind'] != 'decoded' or f.get('derived'):
                continue
            t = f['type']
            if t == 'utf16be':
                v = raw[off:off + f['size']].decode('utf-16-be').rstrip(' ')
            elif t in ('flag', 'bits'):
                m = int(f['mask'], 16)
                v = (raw[off] & m) >> ((m & -m).bit_length() - 1)
                mask[off] &= ~m & 0xFF
                if t == 'flag':
                    v = bool(v)
            else:
                v = {'u8': lambda: raw[off], 'u16be': lambda: struct.unpack('>H', raw[off:off + 2])[0],
                     's16be': lambda: struct.unpack('>h', raw[off:off + 2])[0],
                     'u32be': lambda: struct.unpack('>I', raw[off:off + 4])[0]}[t]()
                for i in range(f['size']):
                    mask[off + i] = 0
                v *= f.get('scale', 1)
            if 'enum' in f:
                v = enums[f['enum']][v]
            if t == 'utf16be':
                for i in range(f['size']):
                    mask[off + i] = 0
            set_path(doc, f['doc_key'], v)
    walk(rk, 0)
    residual = bytes(b & m for b, m in zip(raw, mask))
    return doc, residual


def bitmap_slots(raw):
    return [g for g in range(len(raw) * 8) if raw[g // 8] >> (g % 8) & 1]


@pytest.mark.parametrize('make', mf.CASES, ids=CASE_NAMES)
def test_encoder_roundtrip(corpus, make):
    d, _ = corpus
    case = make()
    fields, enums = load_dict()
    data = (d / 'files' / ('synthetic_ftx1_adms_%s.FTX-1' % case.name)).read_bytes()
    img = data[541:541 + 129011]
    regions = {r['key']: r for r in fields['regions']}
    cats = []
    first = 0
    for r in sorted((r for r in fields['regions'] if r.get('parent') == 'ftx1_image.mem_ch_new'), key=lambda r: r['offset']):
        cats.append((r['offset'], r.get('count', 1), first))
        first += r.get('count', 1)
    assert first == 1125

    def rec_at(slot):
        for off, count, f0 in cats:
            if f0 <= slot < f0 + count:
                o = off + (slot - f0) * 89
                return img[o:o + 89]

    info = regions['ftx1_image.mem_ch_info']
    mi = img[info['offset']:info['offset'] + info['size']]
    used = bitmap_slots(mi[4:145])
    assert used == sorted(list(case.slots) + case.extra_bits.get('used', []))
    assert bitmap_slots(mi[145:286]) == sorted([s for s, v in case.slots.items() if v['scan_skip']] + case.extra_bits.get('scan_skip', []))
    assert bitmap_slots(mi[286:427]) == sorted([s for s, v in case.slots.items() if v['mgrp']] + case.extra_bits.get('mgrp', []))
    assert struct.unpack('>HH', mi[:4]) == (case.memory_info['vfo_l_ch_no'], case.memory_info['vfo_r_ch_no'])
    for slot, s in case.slots.items():
        doc, residual = decode_record(fields, enums, 'ftx1.channel_record', rec_at(slot))
        assert doc == s['rec'], slot
        assert residual == bytes.fromhex(s['unknown_hex'] or '00' * 89), slot
    home = regions['ftx1_image.home']
    for i, h in enumerate(case.home):
        o = home['offset'] + 89 * i
        doc, residual = decode_record(fields, enums, 'ftx1.channel_record', img[o:o + 89])
        assert doc == h['rec'] and not any(residual)
    for slot in range(1125):
        if slot not in case.slots and slot not in case.stale:
            assert rec_at(slot) == b'\xff' * 89
    for slot, rec in case.stale.items():
        doc, _ = decode_record(fields, enums, 'ftx1.channel_record', rec_at(slot))
        assert doc == rec


def test_unknown_bits_case_has_residuals(corpus):
    d, _ = corpus
    doc = json.loads((d / 'files' / 'synthetic_ftx1_adms_unknown_bits.json').read_text(encoding='utf-8'))
    with_res = [c['slot'] for c in doc['channels'] if 'unknown_hex' in c]
    assert with_res == [0, 1]
    runs = doc['vendor']['adms19']['unused_slot_records']
    assert [r['first_slot'] for r in runs[:3]] == [3, 7, 8]
    assert runs[1]['count'] == 1 and runs[1]['record_hex'] != 'ff' * 89


def test_comments_case(corpus):
    d, _ = corpus
    doc = json.loads((d / 'files' / 'synthetic_ftx1_adms_comments.json').read_text(encoding='utf-8'))
    c = doc['vendor']['adms19']['comments']
    assert c['MEM-CH']['null_runs'] == [[1099, 26]] and c['MEM-CH']['length'] == 1125
    assert c['MEM-CH']['text']['2'] == 'äöü€' and len(c['MEM-CH']['text']['1']) == 100
    assert len(c['MEM-CH']['text']['3'].encode('utf-8')) > 128
    assert c['HOME']['text'] == {'2': 'HOME NOTE'} and doc['vendor']['adms19']['container']['comments_dictionary']['version'] == 5
    info = json.loads((d / 'files' / 'synthetic_ftx1_adms_comments.info.json').read_text(encoding='utf-8'))
    assert info['comments_non_empty'] == 7 and info['slots_used'] == {'normal': 6, 'pms': 1, 'five_mhz': 0, 'emg': 0, 'wx': 0}


def test_info_files(corpus):
    d, _ = corpus
    info = json.loads((d / 'files' / 'synthetic_ftx1_adms_basic.info.json').read_text(encoding='utf-8'))
    assert list(info) == ['format', 'radio', 'layout', 'model_code', 'file_size', 'image_offset', 'image_length',
                          'slots_used', 'home_count', 'comments_non_empty']
    assert info['slots_used'] == {'normal': 3, 'pms': 2, 'five_mhz': 0, 'emg': 1, 'wx': 10}
    assert info['home_count'] == 5


def test_unknown_hex_regions(corpus):
    d, _ = corpus
    doc = json.loads((d / 'files' / 'synthetic_ftx1_adms_empty.json').read_text(encoding='utf-8'))
    unk = doc['unknown_hex']
    assert [u['offset'] for u in unk] == sorted(u['offset'] for u in unk)
    assert unk[0]['name'] == 'mgmt' and unk[-1]['name'] == 'status' and all(u['zero'] for u in unk)


# ------------------------------------------------------------------ generator guards

def test_encoder_rejects_bad_input():
    dd = mf.Dictionary()
    rec = mf.default_record()
    mf.encode_record(dd, 'ftx1.channel_record', rec)
    bad = mf.default_record()
    bad['extra'] = 1
    with pytest.raises(mf.GeneratorError):
        mf.encode_record(dd, 'ftx1.channel_record', bad)
    bad = mf.default_record()
    bad['dnr'] = 16
    with pytest.raises(mf.GeneratorError):
        mf.encode_record(dd, 'ftx1.channel_record', bad)
    bad = mf.default_record()
    bad['name'] = 'THIRTEEN CHARS'
    with pytest.raises(mf.GeneratorError):
        mf.encode_record(dd, 'ftx1.channel_record', bad)
    bad = mf.default_record()
    bad['modes']['SSB']['cont_hz'] = 15
    with pytest.raises(mf.GeneratorError):
        mf.encode_record(dd, 'ftx1.channel_record', bad)
    with pytest.raises(mf.GeneratorError):
        mf.encode_record(dd, 'ftx1.channel_record', rec, residual_hex='ff' * 89)     # sets decoded bits


def test_callsign_shape_rejected():
    for text in ('N0CALL', 'n0call', 'Q1ZZZ'):
        with pytest.raises(mf.GeneratorError):
            mf.check_text('t', text)
    for text in ('BRAVO 2', 'TEST', 'ÄÖÜß°', 'Ω', 'AMP1', 'CAT 998', 'WX 10'):
        mf.check_text('t', text)


def test_varint7():
    assert mf.varint7(0) == b'\x00' and mf.varint7(127) == b'\x7f'
    assert mf.varint7(128) == b'\x80\x01' and mf.varint7(347) == b'\xdb\x02'
