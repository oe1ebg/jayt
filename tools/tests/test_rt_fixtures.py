"""Unit tier for tools/rt_convert.py and tools/rt_fixtures.py: data-free, built from the synthetic cases."""
import json
import pathlib
import struct
import sys

import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import make_fixtures as mf  # noqa: E402
import rt_convert as cv  # noqa: E402
import rt_fixtures as rf  # noqa: E402

REAL = pathlib.Path(__file__).resolve().parents[2]
NAMES = [make().name for make in rf.CASES]


@pytest.fixture(scope='module')
def built():
    out = {}
    for make in rf.CASES:
        c = make()
        out[c.name] = (c,) + rf.build_case(c)
    return out


# ------------------------------------------------------------------ conversion rules

def test_band_offset_and_clamp():
    shifts = (100000, 500000, 600000, 5000000)
    assert cv.band_offset(145500000, shifts) == 600000
    assert cv.band_offset(438500000, shifts) == 5000000
    assert cv.band_offset(29600000, shifts) == 100000
    assert cv.band_offset(12000000, shifts) == 0
    assert cv.clamp_shifts((0, 500000, 100000001, 5000000)) == (100000, 500000, 600000, 5000000)


def test_derive_tx_directions():
    sh = cv.FACTORY_SHIFTS
    assert cv.derive_tx(145600000, '-', False, 0, sh, 4) == (145000000, 600000, cv.MINUS)
    assert cv.derive_tx(145600000, '+', False, 0, sh, 4) == (146200000, 600000, cv.PLUS)
    assert cv.derive_tx(145600000, 'SIMP', False, 0, sh, 4) == (145600000, 0, cv.SIMPLEX)
    assert cv.derive_tx(145600000, 'SIMP', True, 147000000, sh, 4) == (147000000, 0, cv.SPLIT)
    # ARS: EU table minus 600 kHz at 145.6 MHz; outside every table the frequency stays
    assert cv.derive_tx(145700000, 'ARS', False, 0, sh, 4) == (145100000, 600000, cv.ARS)
    assert cv.derive_tx(100000000, 'ARS', False, 0, sh, 4) == (100000000, 0, cv.ARS)
    assert cv.derive_tx(145700000, 'ARS', False, 0, sh, 1)[0] == 145700000       # table 1 has no entry there
    # a stored shift of 1 Hz is "none"
    assert cv.derive_tx(145600000, '-', False, 0, (1, 1, 1, 1), 4) == (145600000, 0, cv.MINUS)


def test_radio_direction_rules():
    sh = cv.FACTORY_SHIFTS
    assert cv.radio_direction(145300000, 144700000, 600000, cv.MINUS, sh, 4) == ('-', False, 0)
    assert cv.radio_direction(145300000, 145900000, 600000, cv.PLUS, sh, 4) == ('+', False, 0)
    # offset that is neither the band shift nor the ARS offset: split
    assert cv.radio_direction(145300000, 144800000, 500000, cv.MINUS, sh, 4) == ('ARS', True, 144800000)
    # ARS channel that does not use the ARS offset degrades by comparing tx and rx
    assert cv.radio_direction(145500000, 145500000, 1000, cv.ARS, sh, 4) == ('SIMP', False, 0)
    assert cv.radio_direction(145300000, 144700000, 600000, cv.ARS, sh, 4) == ('-', False, 0)
    assert cv.radio_direction(145300000, 145900000, 600000, cv.ARS, sh, 4) == ('+', False, 0)
    # minus at the ARS offset in the ARS direction becomes ARS (EU: 145.6 to 145.8 MHz, minus 600 kHz)
    assert cv.radio_direction(145700000, 145100000, 600000, cv.MINUS, sh, 4) == ('ARS', False, 0)
    assert cv.radio_direction(145300000, 144700000, 600000, cv.DUP_MINUS, sh, 4) == ('-', False, 0)
    assert cv.radio_direction(145300000, 145300000, 0, cv.DUP_PLUS, sh, 4) == ('+', False, 0)
    assert cv.radio_direction(145300000, 145300000, 0, 7, sh, 4) == ('SIMP', False, 0)           # no transmit
    assert cv.radio_direction(145300000, 145300000, 0, 99, sh, 4) == ('SIMP', False, 0)          # unknown number


# ------------------------------------------------------------------ field codec and text rules

def test_ascii_doc_rules():
    assert rf.ascii_doc(b'ABC\0\0') == 'ABC'
    assert rf.ascii_doc(b'N\xdf\0') == 'N°'
    assert rf.ascii_doc(b'A\0B') == {'hex': '410042'}
    assert rf.ascii_doc(b'\xff\0') == {'hex': 'ff00'}
    assert rf.ascii_doc(b'  ') == '  '
    assert rf.text_bytes('N°', 4) == b'N\xdf\0\0'
    with pytest.raises(mf.GeneratorError):
        rf.text_bytes('TOO LONG', 3)


def test_segment_rule():
    buf = bytes([1, 2]) + bytes(40) + bytes([3]) + bytes(5) + bytes([4])
    assert rf.Reader.segment(buf, 0, len(buf)) == [(0, 2, False), (2, 40, True), (42, 7, False)]
    assert rf.Reader.segment(bytes(7), 0, 7) == [(0, 7, True)]          # all zero: one zero piece however short
    assert rf.Reader.segment(buf, 5, 5) == []


def test_layout_by_content_not_size():
    old = bytearray(rf.TOTAL['old'])
    old[418664:418673] = b'READIMAGE'
    assert rf.detect_layout(bytes(old)) == 'old'
    assert rf.detect_layout(bytes(old) + bytes(23027)) == 'old'            # padded to the new size, marker still old
    new = bytearray(rf.TOTAL['new'])
    new[430427:430436] = b'NEWIMAGE-'
    assert rf.detect_layout(bytes(new)) == 'new'
    both = bytearray(new)
    both[418664:418673] = b'READIMAGE'
    assert rf.detect_layout(bytes(both)) == 'new'                          # both marked: the size decides
    with pytest.raises(mf.GeneratorError):
        rf.detect_layout(bytes(rf.TOTAL['old']))


def test_menu_codec_roundtrip():
    menu = rf.env('new')[1]
    for key, value in (('01-01-01', -20), ('01-01-01', 10), ('01-03-18', 12), ('01-03-17', 500)):
        m = menu.by_key[key]
        raw = menu.encode(m, value)
        assert menu.decode(m, raw)[:2] == (True, value)
    m = menu.by_key['01-01-01']
    shown, _, legacy = menu.decode(m, b'\x7f')                              # +127 is outside the menu range
    assert not shown and legacy == 127
    text = next(x for x in menu.items if x['enc'] == 'text')
    assert menu.decode(text, rf.text_bytes('AB', sum(c['size'] for c in text['rs'])))[:2] == (True, 'AB')
    assert menu.decode(text, b'\x01' * sum(c['size'] for c in text['rs']))[0] is False


# ------------------------------------------------------------------ the built fixtures

@pytest.mark.parametrize('name', NAMES)
def test_built_geometry(built, name):
    c, data, plain, lossless, info = built[name]
    lay = c.layout
    assert len(data) == rf.TOTAL[lay] + c.tail
    assert data[0] == 94 and data[1:12] == b'Yaesu FTX-1' and sum(data[:93]) & 255 == data[93]
    assert struct.unpack_from('<II', data, 48) == (94, 999) and struct.unpack_from('<I', data, 89)[0] == 352934
    assert rf.detect_layout(data) == lay == plain['layout']
    marker = rf.MARKER_AT[lay]
    assert data[marker:marker + 9].decode() == c.state == plain['source']['image_state']
    assert info['file_size'] == len(data) and info['layout'] == lay
    assert plain['source']['file']['size'] == len(data)
    assert plain['vendor']['rtsystems']['container']['tail']['length'] == c.tail


@pytest.mark.parametrize('name', NAMES)
def test_plain_equals_lossless_minus_rebuild(built, name):
    _, data, plain, lossless, _ = built[name]
    rebuild = json.loads(json.dumps(lossless))['vendor']['rtsystems'].pop('rebuild')
    lossless = json.loads(json.dumps(lossless))
    lossless['vendor']['rtsystems'].pop('rebuild')
    assert plain == lossless
    import base64
    assert base64.b64decode(rebuild['header_b64']) == data[:94]


def test_deterministic():
    a = rf.build_case(rf.case_basic_new())
    b = rf.build_case(rf.case_basic_new())
    assert a[0] == b[0] and a[1] == b[1] and a[2] == b[2] and a[3] == b[3]


def test_padded_old_is_old_layout_with_zero_tail(built):
    c, data, plain, _, info = built['padded_old']
    old = built['basic_old'][1]
    assert data[:rf.TOTAL['old']] == old and not any(data[rf.TOTAL['old']:])
    assert info['tail_length'] == 23027 and plain['layout'] == 'old'
    tail = [u for u in plain['vendor']['rtsystems']['unknown_hex'] if u['name'] == 'tail']
    assert len(tail) == 1 and tail[0]['zero'] and tail[0]['length'] == 23027


def test_settings_copy_is_the_menu_base(built):
    """The rt_copy offsets of the menu dictionary are relative to the start of the radio_specific region."""
    c, data, plain, _, _ = built['basic_new']
    g = rf.Geo(rf.env('new')[0], 'new')
    menu = rf.env('new')[1]
    m = menu.by_key['01-03-18']                                              # RPT SHIFT(144MHz), set to 12
    cell = m['rs'][0]
    assert data[g.o_rs + cell['offset']:g.o_rs + cell['offset'] + cell['size']] == (12).to_bytes(2, 'big')
    assert plain['settings']['radio_setting']['mode_fm']['rpt_shift_144mhz'] == 12
    assert plain['vendor']['rtsystems']['conversion']['rpt_shifts_hz'] == [100000, 500000, 600000, 5000000]


def test_rs_copy_mirrors_image_at_fixed_shift(built):
    c, data, plain, _, _ = built['basic_old']
    g = rf.Geo(rf.env('old')[0], 'old')
    blk = g.img_regions['menu_radio']
    a = data[g.o_img + blk['offset']:g.o_img + blk['offset'] + blk['size']]
    b = data[g.rs('menu_radio'):g.rs('menu_radio') + blk['size']]
    assert g.rs('menu_radio') - g.o_rs == blk['offset'] + rf.IMG_SHIFT
    assert a == b and 'settings_image' not in plain['vendor']['rtsystems']


def test_values_case_exercises_the_vendor_entries(built):
    _, _, plain, _, _ = built['values']
    v = plain['vendor']['rtsystems']
    ov = [e for e in v['channels'] if 'overrides' in e]
    assert ov and all('radio_digest' in e for e in ov)
    assert any('rt' in e for e in v['channels']) and any('comment' in e for e in v['channels'])
    names = {e['name'] for e in plain['channels']}
    assert 'ABCDEFGHIJKL' in names and '' in names                           # 15 characters shrink to 12
    modes = {e['overrides']['mode'] for e in ov if 'mode' in e['overrides']}
    assert 'RT CW' in modes and any(isinstance(m, int) for m in modes)
    # a 5 MHz USB channel: the document holds 1.5 kHz more than the radio shows
    five = {e['name']: e for e in plain['special']['five_mhz']}
    assert five['FIVE USB']['freq_hz'] == 5332000 - 1500 and five['FIVE FM']['freq_hz'] == 5330500


def test_settings_case_has_raw_and_differing_values(built):
    _, _, plain, _, _ = built['settings']
    v = plain['vendor']['rtsystems']
    assert set(v['settings_raw']) == {'01-01-01', '01-01-04', '02-02-03'}
    assert v['settings_image'] == {'01-01-02': 10, '03-01-03': 1}
    assert v['fields_image']['CWSpeed'] == 10 and v['function_raw'] == {'tx.vox_gain': 250, 'tx.processor_level': 200}
    assert 'settings' in plain and plain['settings']['radio_setting']['mode_fm']['rpt_shift_28mhz'] == 300
    assert v['conversion']['rpt_shifts_hz'] == [300000, 900000, 1200000, 10000000]


def test_unknown_bits_case_lists_non_zero_ranges(built):
    c, data, plain, _, _ = built['unknown_bits']
    v = plain['vendor']['rtsystems']
    hexed = [u for u in v['unknown_hex'] if 'unknown_hex' in u]
    assert {u['name'] for u in hexed} >= {'dtmf', 'tail', 'rs:Unknown0000', 'image:ADJUST', 'image:Extra'}
    assert v['container']['image_extra_fill'] is None and v['container']['tail']['all_zero'] is False
    assert [e['slot'] for e in v['channels'] if 'residual' in e] == [0, 1, 3, 4, 5, 6]
    assert any('record_hex' in e.get('residual', {}) for e in v['channels'])
    assert 'unknown_hex' in plain['channels'][0] or 'unknown_hex' in v['channels'][0]['residual']


def test_image_blocks_case(built):
    _, _, plain, _, _ = built['image_blocks']
    v = plain['vendor']['rtsystems']
    assert v['image']['mem_ch_info']['extra_bits'] == {'used': [1126], 'scan_skip': [30], 'mgrp': [31, 1126]}
    assert plain['band_stack']['vfo_a'][14]['freq_hz'] == 433000000 and plain['qmb'][9]['name'] == 'QMB 9'
    assert [e['name'] for e in v['blocks_rs']['qmb'][:2]] == ['RS QMB', 'RS QMB 2']
    assert v['blocks_rs']['pmg'][2]['used'] is False and plain['memory_info'] == {'vfo_l_ch_no': 999, 'vfo_r_ch_no': 65535}


def test_expected_documents_validate(built):
    validator = mf.schema_validator(mf.Dictionary())
    for name in NAMES:
        _, _, plain, lossless, _ = built[name]
        for doc in (plain, lossless):
            errs = list(validator.iter_errors(doc))
            assert not errs, (name, errs[0].message[:200], list(errs[0].absolute_path))


def test_generator_rejects_bad_input():
    spec, menu = rf.env('new')
    with pytest.raises(mf.GeneratorError):
        rf.encode_rt(spec, {'nope': 1})
    with pytest.raises(mf.GeneratorError):
        rf.encode_rt(spec, {'name': 'X' * 16})
    with pytest.raises(mf.GeneratorError):
        rf.encode_rt(spec, {'mode': 'NOT A MODE'})
    with pytest.raises(mf.GeneratorError):
        rf.encode_rt(spec, {'direction': 200})
    with pytest.raises(mf.GeneratorError):
        menu.encode(menu.by_key['01-01-01'], 300)
    c = rf.RtCase('x')
    c.ch(0, 'A', 7000000)
    with pytest.raises(mf.GeneratorError):
        c.ch(0, 'B', 7000000)
    bad = rf.base_case('bad', 'new')
    bad.ch(0, 'N0CALL', 7000000)
    with pytest.raises(mf.GeneratorError):
        rf.build_case(bad)


def test_conversion_data_comes_from_the_spec():
    nd = json.loads((REAL / 'spec' / 'dictionary' / 'normalisation.json').read_text(encoding='utf-8'))
    eu = next(c for c in nd['countries'] if c['name'] == 'EU')
    assert cv.ARS_TABLES[eu['number']][0] == (145600000, 145799999, 600000, 'minus')
    assert cv.COUNTRY_FALLBACK == 1 and cv.TX_COUNTRY_WITHOUT_RECORD == 4 and rf.FIXTURE_COUNTRY == 4
    assert cv.COUNTRY_LABEL[4] == 'EU' and cv.COUNTRY_LABEL[6] == 'X6'
    assert cv.FACTORY_SHIFTS == (100000, 500000, 600000, 5000000)
    assert (cv.SIMPLEX, cv.MINUS, cv.PLUS, cv.SPLIT, cv.ARS) == (0, 1, 2, 5, 6)
    # country outside the tables uses the fallback table
    assert cv.ars(145300000, 77) == cv.ars(145300000, cv.COUNTRY_FALLBACK)


def test_layout_constants_come_from_the_spec():
    fj = json.loads((REAL / 'spec' / 'dictionary' / 'fields.json').read_text(encoding='utf-8'))
    regions = {r['key']: r for r in fj['regions']}
    assert rf.TOTAL == {'old': 536433, 'new': 559460} and rf.IMAGE_SIZE == {'old': 117248, 'new': 129011}
    assert rf.MARKER_AT == {l: regions['ftx1_rt.image_state_' + l]['offset'] for l in ('old', 'new')}
    assert rf.IMG_SHIFT == 0xBDDE and rf.RS_HEAD == 65729 and rf.INSERTED == 11763
    assert (rf.NSLOT, rf.NIMG, rf.DF_COUNT, rf.DF_HOME) == (1115, 1125, 1210, 1114)
    assert rf.CATS == ['normal', 'pms', 'five_mhz', 'emg', 'wx'] and rf.CAT_COUNTS == [999, 100, 15, 1, 10]
    assert rf.HOME_NAMES == ['HF', '50MHz', 'AIR', '144MHz', '430MHz'] and len(rf.BAND_NAMES) == 15
    assert rf.RT_BOOL[0] == 'show_alpha' and rf.RT_KEY == {'dcs_rx_high': 'dcs_rx_hi'}
