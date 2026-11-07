"""Unit tier for the derived tx_hz / tx_derived_by (rule tx_derivation), the country rule and the ADMS-19 extra_bits."""
import json
import pathlib
import sys

import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import make_fixtures as mf  # noqa: E402
import rt_convert as cv  # noqa: E402

REAL = pathlib.Path(__file__).resolve().parents[2]
SHIFTS = cv.FACTORY_SHIFTS


def load(name):
    return json.loads((REAL / 'conformance' / 'files' / name).read_text(encoding='utf-8'))


def entry(**kw):
    return dict({'freq_hz': 145500000, 'rpt': 'SIMP', 'split': False, 'tx_freq_hz': 0}, **kw)


def test_steps_in_order():
    assert cv.tx_of_entry(entry(split=True, tx_freq_hz=147500000, rpt='-'), SHIFTS, 4) == (147500000, 'split')
    assert cv.tx_of_entry(entry(split=True), SHIFTS, 4) == (0, 'split')
    assert cv.tx_of_entry(entry(), SHIFTS, 4) == (145500000, 'simplex')
    assert cv.tx_of_entry(entry(rpt='-'), SHIFTS, 4) == (144900000, 'band-shift')
    assert cv.tx_of_entry(entry(rpt='+'), SHIFTS, 4) == (146100000, 'band-shift')
    assert cv.tx_of_entry(entry(rpt='-'), None, 4) == (144900000, 'band-shift:factory')


def test_band_shift_edges_and_marker():
    assert cv.tx_of_entry(entry(freq_hz=12000000, rpt='-'), SHIFTS, 4) == (12000000, 'band-shift')       # no band: shift 0
    assert cv.tx_of_entry(entry(rpt='+'), (0, 0, cv.NONE_MARKER, 0), 4) == (145500000, 'band-shift')      # 1 Hz marker is 0
    assert cv.tx_of_entry(entry(freq_hz=137000000, rpt='-'), SHIFTS, 4)[0] == 136400000                   # lower edge inclusive
    assert cv.tx_of_entry(entry(freq_hz=174000000, rpt='+'), SHIFTS, 4)[0] == 174600000                   # upper edge inclusive


def test_ars_uses_the_country_table_and_labels_it():
    e = entry(freq_hz=145300000, rpt='ARS')
    assert cv.tx_of_entry(e, SHIFTS, 1) == (144700000, 'ars:US')                  # US: 145.2-145.5 MHz, minus 600 kHz
    assert cv.tx_of_entry(e, SHIFTS, 4) == (145300000, 'ambiguous')               # EU has no range there
    assert cv.tx_of_entry(entry(freq_hz=145700000, rpt='ARS'), SHIFTS, 4) == (145100000, 'ars:EU')
    assert cv.tx_of_entry(entry(freq_hz=433100000, rpt='ARS'), SHIFTS, 3) == (434700000, 'ars:UK')
    # a number without a table uses the fallback table and is labelled with the number
    assert cv.tx_of_entry(e, SHIFTS, 77) == (144700000, 'ars:77')
    # an unknown direction value is treated as ARS
    assert cv.tx_of_entry(entry(freq_hz=145300000, rpt=7), SHIFTS, 1) == (144700000, 'ars:US')


def test_no_receive_frequency_no_keys():
    assert cv.tx_of_entry(entry(freq_hz=0), SHIFTS, 4) is None
    e = {'name': 'X'}
    assert cv.add_tx(e, SHIFTS, 4) is e


def test_add_tx_placement_and_idempotence():
    e = {'freq_hz': 145500000, 'tx_freq_hz': 0, 'rpt': 'SIMP', 'split': False}
    out = cv.add_tx(e, SHIFTS, 4)
    assert list(out) == ['freq_hz', 'tx_freq_hz', 'tx_hz', 'tx_derived_by', 'rpt', 'split']
    assert cv.add_tx(out, SHIFTS, 4) == out
    nox = cv.add_tx({'freq_hz': 7100000, 'rpt': 'SIMP'}, SHIFTS, 4)
    assert list(nox)[-2:] == ['tx_hz', 'tx_derived_by']


def test_rule_lists_and_countries_come_from_the_spec():
    assert cv.TX_LISTS == ('channels', 'pms', 'special.five_mhz', 'special.emg', 'home')
    assert cv.COUNTRY_LABEL == {1: 'US', 2: 'JP', 3: 'UK', 4: 'EU', 5: 'AU', 6: 'X6'}


def test_every_fixture_entry_with_a_frequency_has_both_keys_and_wx_has_none():
    for name in ('adms_values', 'adms_band_shifts', 'rt_values', 'rt_country_us', 'rt_basic_new'):
        doc = load('synthetic_ftx1_%s.json' % name)
        entries = [e for k in ('channels', 'pms', 'home') for e in doc[k]] + doc['special']['five_mhz'] + doc['special']['emg']
        assert entries
        for e in entries:
            assert ('tx_hz' in e) == bool(e.get('freq_hz')) == ('tx_derived_by' in e), (name, e.get('slot'))
        for e in doc['special']['wx']:
            assert 'tx_hz' not in e


def test_adms_without_menu_block_uses_the_factory_shifts_and_with_it_the_stored_ones():
    plain = load('synthetic_ftx1_adms_basic.json')
    assert {e['tx_derived_by'] for e in plain['channels']} == {'simplex', 'band-shift:factory'}
    shifted = load('synthetic_ftx1_adms_band_shifts.json')
    by = {e['name']: e for e in shifted['channels']}
    assert by['DOWN 2M']['tx_hz'] == 145500000 - 800000 and by['DOWN 2M']['tx_derived_by'] == 'band-shift'
    assert by['UP 70CM']['tx_hz'] == 433500000 + 5000000
    assert by['DOWN 10M']['tx_hz'] == 29650000 - 50000
    assert by['UP 6M']['tx_hz'] == 51000000 + 400000
    assert by['OUT OF BAND']['tx_hz'] == 20000000
    assert by['SPLIT']['tx_hz'] == 147500000 and by['SPLIT']['tx_derived_by'] == 'split'
    stored = [r for r in shifted['unknown_hex'] if r['name'] == 'menu-radio' and 'unknown_hex' in r]
    assert stored and stored[0]['offset'] == 13684 and stored[0]['unknown_hex'] == '05002800100064'


def test_rt_documents_record_the_country_and_tags_follow_it():
    eu = load('synthetic_ftx1_rt_basic_new.json')
    us = load('synthetic_ftx1_rt_country_us.json')
    assert eu['vendor']['rtsystems']['conversion']['radio_country'] == 4
    assert us['vendor']['rtsystems']['conversion']['radio_country'] == 1
    assert 'country' not in eu['vendor']['rtsystems']['conversion']
    assert {e['tx_derived_by'] for e in us['channels'] if e['rpt'] == 'ARS' and not e['split']} == {'ars:US'}
    assert any(e['tx_derived_by'] == 'ars:EU' for e in load('synthetic_ftx1_rt_values.json')['channels'])


def test_adms_extra_bits_case():
    doc = load('synthetic_ftx1_adms_extra_bits.json')
    extra = doc['vendor']['adms19']['mem_ch_info']['extra_bits']
    assert extra == {'used': [1125, 1126], 'scan_skip': [7, 30, 1127], 'mgrp': [31, 1125]}
    assert list(doc['vendor']['adms19']['mem_ch_info']) == ['derived_bits', 'extra_bits']
    assert 'extra_bits' not in load('synthetic_ftx1_adms_basic.json')['vendor']['adms19']['mem_ch_info']
    # bits of listed entries are the entries' own, not extra
    listed = {e['slot']: e for e in doc['channels']}
    assert listed[0]['scan_skip'] and listed[0]['mgrp'] and set(extra['scan_skip']).isdisjoint(listed)


def test_generator_rejects_extra_bits_owned_by_a_listed_channel():
    dd = mf.Dictionary()
    c = mf.case_extra_bits()
    c.extra_bits = {'scan_skip': [0]}
    with pytest.raises(mf.GeneratorError):
        mf.build_case(dd, c)
    c.extra_bits = {'used': [5]}
    with pytest.raises(mf.GeneratorError):
        mf.build_case(dd, c)
    c.extra_bits = {'mgrp': [1128]}
    with pytest.raises(mf.GeneratorError):
        mf.build_case(dd, c)


def test_image_band_shifts_read_the_menu_items():
    dd = mf.Dictionary()
    img = bytearray(dd.image_size())
    assert mf.image_band_shifts(dd, img) == [0, 0, 0, 0]
    img[13684:13691] = bytes([5, 0, 40, 0, 16, 0, 100])
    assert mf.image_band_shifts(dd, img) == [50000, 400000, 800000, 5000000]


def test_unknown_listing_splits_at_long_zero_runs():
    buf = bytearray(300)
    assert mf.segment(buf, 10, 100) == [(10, 90, True)]
    buf[50] = 1
    buf[100] = 2
    assert mf.segment(buf, 0, 200) == [(0, 50, True), (50, 1, False), (51, 49, True), (100, 1, False), (101, 99, True)]
    buf2 = bytearray(100)
    buf2[10], buf2[40] = 1, 1                        # a zero gap shorter than 32 bytes stays inside the piece
    assert mf.segment(buf2, 0, 100) == [(0, 41, False), (41, 59, True)]
