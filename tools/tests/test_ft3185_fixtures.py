"""Unit tier for tools/ft3185_fixtures.py and tools/ft3185_rt_fixtures.py: data-free, built from the synthetic cases."""
import json
import pathlib
import sys

import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import ft3185_fixtures as F  # noqa: E402
import ft3185_rt_fixtures as R  # noqa: E402
import make_fixtures as mf  # noqa: E402


@pytest.fixture(scope='module')
def built():
    out = {}
    for c in F.all_cases():
        out[(c.kind, c.name)] = (c,) + F.build_case(c)
    return out


@pytest.fixture(scope='module')
def validator():
    return mf.schema_validator(mf.Dictionary())


def test_case_count_and_names(built):
    assert len(built) == 12
    assert {k for k in built} >= {('image', 'basic'), ('rt', 'values'), ('wire', 'basic')}


def test_deterministic():
    a = [F.build_case(c)[0] for c in F.all_cases()]
    b = [F.build_case(c)[0] for c in F.all_cases()]
    assert a == b


def test_documents_validate(built, validator):
    for key, (c, data, plain, lossless, info) in built.items():
        for doc in (plain, lossless):
            errs = list(validator.iter_errors(doc))
            assert not errs, (key, errs[0].message[:200], list(errs[0].absolute_path))


def test_lossless_differs_only_for_rt(built):
    for (kind, name), (c, data, plain, lossless, info) in built.items():
        if kind == 'rt':
            assert 'rebuild' in lossless['vendor']['rtsystems'] and 'rebuild' not in plain['vendor']['rtsystems']
            del lossless['vendor']['rtsystems']['rebuild']
        assert plain == lossless


def test_sizes(built):
    for (kind, name), (c, data, plain, lossless, info) in built.items():
        assert len(data) == {'image': 6356, 'rt': 74113, 'wire': 7326}[kind]
        assert plain['source']['file']['size'] == len(data)


def test_image_entries_rebuild_records(built):
    """Every used slot of an image document encodes back to the record bytes (the document holds everything the record has)."""
    for key in (('image', 'basic'), ('image', 'values'), ('image', 'unknown_bits')):
        c, data, doc = built[key][:3]
        for e in doc['channels'] + doc['pms']:
            vals = {k: v for k, v in e.items() if k not in ('slot', 'number', 'used', 'scan_skip', 'show_name', 'priority', 'name', 'tx_hz',
                                                           'tx_derived_by', 'info_unknown')}
            off = F.rec_off(e['slot'])
            assert F.encode_record(vals, bytes(16)) == data[off:off + 16], (key, e['slot'])


def test_unused_runs_cover_unused_slots(built):
    c, data, doc = built[('image', 'basic')][:3]
    covered = {s for r in doc['vendor']['image']['unused_slot_records'] for s in range(r['first_slot'], r['first_slot'] + r['count'])}
    used = {e['slot'] for e in doc['channels'] + doc['pms']}
    assert covered | used == set(range(220)) and not covered & used


def test_unknown_listing_covers_every_undecoded_byte(built):
    c, data, doc = built[('image', 'unknown_bits')][:3]
    for u in doc['unknown_hex']:
        chunk = data[u['offset']:u['offset'] + u['length']]
        if u.get('zero'):
            assert not any(chunk)
        else:
            assert chunk.hex() == u['unknown_hex']


def test_wire_stream_rebuilds(built):
    c, data, doc = built[('wire', 'basic')][:3]
    img, frames = F.stream_image(data)
    assert frames == doc['vendor']['wire']['frames']
    assert F.make_stream(img) == data
    assert img[16:48] == bytes(32)
    assert data[:4] == bytes.fromhex('53030056') and data[-3:] == bytes.fromhex('450146')


def test_wire_bad_checksum_is_refused():
    c = F.case_wire_basic()
    data = bytearray(F.make_stream(c.img))
    data[10] ^= 1
    with pytest.raises(mf.GeneratorError):
        F.stream_image(bytes(data))


def test_derived_tx():
    v = {'freq_hz': 145600000, 'offset_hz': 600000, 'rpt': '-', 'split': False}
    assert F.derive_tx(v) == (145000000, 'offset')
    assert F.derive_tx({**v, 'rpt': '+'}) == (146200000, 'offset')
    assert F.derive_tx({**v, 'rpt': 'SIMP'}) == (145600000, 'simplex')
    assert F.derive_tx({**v, 'split': True, 'tx_freq_hz': 147000000}) == (147000000, 'split')


def test_name_codec_roundtrip():
    for raw in (b'\xff' * 8, b'AB    \xff\xff', b'AB\xff\xff\xff\xff\xff\xff', b'      \xff\xff', b' A B  \xff\xff'):
        assert F.name_bytes(F.name_doc(raw)) == raw


def test_dtmf_and_function_codec():
    for raw in (bytes(16), b'12' + b'-' * 14, b'-' * 16, b'12\x00' + b'-' * 13, b'0123456789ABCD*#'):
        assert F.dtmf_bytes(F.dtmf_doc(raw)) == raw
    b = bytes([2] + [0] * 42 + [9])
    assert F.function_bytes(F.function_doc(b)) == b
    unclean = bytes([1, 1] + [0] * 42)
    assert 'raw_enable_menus' in F.function_doc(unclean)


def test_bcd_edges():
    assert F.bcd_get(F.bcd_put(999999990, 10, 4), 10) == 999999990
    assert F.bcd_put(145500000, 10, 4).hex() == '00005514'
    with pytest.raises(mf.GeneratorError):
        F.bcd_put(1000000000, 10, 4)


def test_rt_lossy_maps(built):
    c, data, doc = built[('rt', 'values')][:3]
    by = {e['name']: e for e in doc['channels'] if isinstance(e['name'], str)}
    assert by['PWR0']['tx_power'] == 'LOW' and by['PWR7']['tx_power'] == 'HIGH' and by['PWR3']['tx_power'] == 'HIGH'
    assert by['STP1']['step'] == '5k'                     # document 6.25k is written as 5k
    assert by['TON4']['tone'] == 'OFF'                    # document Bell is written as None
    assert 'LONG N' in by and by['LONG N']['name'] == 'LONG N'            # a long document name is cut to six characters
    assert any(isinstance(e['name'], dict) for e in doc['channels'])      # a non-ASCII character leaves the name raw


def test_rt_zero_offset_substitution(built):
    c, data, doc = built[('rt', 'basic')][:3]
    ch0 = doc['channels'][0]
    assert ch0['offset_hz'] == 600000 and ch0['rpt'] == 'SIMP'
    ov = {v['slot']: v for v in doc['vendor']['rtsystems']['channels']}
    assert ov[0]['overrides'] == {'rt': {'offset': None}}
    assert all(len(r['record_hex']) == 50 for r in doc['vendor']['rtsystems']['image']['unused_slot_records'])


def test_rt_header_checksum_and_detection(built):
    for k in (('rt', 'basic'), ('rt', 'new')):
        data = built[k][1]
        assert data[0] == 94 and data[1:14] == b'Yaesu FT-3185' and data[93] == sum(data[:93]) & 255
        assert data[67748:67757] in (b'READIMAGE', b'NEWIMAGE-')
