"""Unit tier for tools/normalise.py and the nearest-value cases (SPEC R6 acceptance): data-free."""
import copy
import re
import json
import pathlib
import sys

import jsonschema
import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import normalise as N  # noqa: E402

REAL = pathlib.Path(__file__).resolve().parents[2]
CASES = N.cases()
NEAREST = {n: c for n, c in CASES.items() if not n.startswith('cross_')}
CROSS = {n: c for n, c in CASES.items() if n.startswith('cross_')}


@pytest.mark.parametrize('name', sorted(NEAREST))
def test_case_yields_the_documented_nearest_value_with_its_note(name):
    case = CASES[name]
    before = copy.deepcopy(case['document'])
    out, notes = N.apply_nearest(case['rule'], case['document'])
    assert out == case['expected']
    assert notes == case['notes']
    assert case['document'] == before                      # the input is not modified


def test_cases_are_written_to_the_corpus():
    for name, case in CASES.items():
        on_disk = json.loads((REAL / 'conformance' / 'normalisation' / (name + '.json')).read_text(encoding='utf-8'))
        assert on_disk == case


def test_rule_data_comes_from_the_spec():
    rule = N.RULES['rt_filter_limits']
    assert rule['rule'] == 'nearest_value' and rule['params']['target'] == 'rtsystems'
    limits = {v['key']: (v['min'], v['max']) for v in rule['params']['values']}
    assert limits == {'cont_hz': (50, 3200), 'notch_hz': (10, 3200)}
    changed = copy.deepcopy(N.RULES)
    changed['rt_filter_limits']['params']['values'][0]['min'] = 100
    out, notes = N.apply_nearest('rt_filter_limits', {'channels': [{'modes': {'SSB': {'cont_hz': 60}}}]}, changed)
    assert out['channels'][0]['modes']['SSB']['cont_hz'] == 100 and len(notes) == 1


def test_fixture_document_with_values_the_program_cannot_show():
    """The ADMS-19 `values` fixture holds contour 10 Hz in five mode groups: each becomes 50 Hz with one note."""
    doc = json.loads((REAL / 'conformance' / 'files' / 'synthetic_ftx1_adms_values.json').read_text(encoding='utf-8'))
    out, notes = N.apply_nearest('rt_filter_limits', doc)
    assert notes == ['%s cont_hz 10 Hz is outside the list of RT, written as 50 Hz (1 entry)' % g
                     for g in ('AM', 'CW', 'DATA', 'RTTY', 'SSB')]
    changed = [e for e in out['channels'] if e['name'] == 'CONT MIN']
    assert all(e['modes'][g]['cont_hz'] == 50 and e['modes'][g]['notch_hz'] == 10
               for e in changed for g in ('SSB', 'CW', 'RTTY', 'DATA', 'AM'))
    # the maximum (3200 Hz) and everything else are untouched
    top = [e for e in out['channels'] if e['name'] == 'CONT MAX'][0]
    assert top['modes']['SSB']['cont_hz'] == 3200 and top['modes']['SSB']['notch_hz'] == 3200


def test_non_integers_and_missing_values_are_ignored():
    doc = {'channels': [{'modes': {'SSB': {'cont_hz': None}, 'CW': {}}}, {'modes': None}, {}]}
    out, notes = N.apply_nearest('rt_filter_limits', doc)
    assert out == doc and notes == []


# ------------------------------------------------------------------------------------------------- cross-radio
SCHEMAS = REAL / 'spec' / 'schema'


def _validator(name):
    return jsonschema.Draft202012Validator(json.loads((SCHEMAS / name).read_text(encoding='utf-8')),
                                           format_checker=None)


@pytest.mark.parametrize('name', sorted(CROSS))
def test_cross_case_converts_to_the_documented_fragment_with_its_notes(name):
    case = CROSS[name]
    before = copy.deepcopy(case['document'])
    if 'refusal' in case:
        with pytest.raises(N.TemplateRequired) as err:
            N.apply_cross(case['rule'], case['document'], template=case.get('template', False))
        assert str(err.value) == case['refusal'] and case['expected'] == {}
        assert case['notes'] == N.apply_cross(case['rule'], case['document'], template=True)[1]      # the notes of the conversion itself
    else:
        out, notes = N.apply_cross(case['rule'], case['document'], template=case.get('template', False))
        assert out == case['expected']
        assert notes == case['notes']
    assert case['document'] == before


def test_cross_cases_validate_against_the_case_schema():
    v = _validator('normalisation_case.schema.json')
    for name, case in CASES.items():
        assert not list(v.iter_errors(case)), name


def test_cross_rules_use_kinds_of_the_schema_and_carry_their_marks():
    schema = json.loads((SCHEMAS / 'normalisation.schema.json').read_text(encoding='utf-8'))
    kinds = set(schema['$defs']['rule']['properties']['rule']['enum'])
    for key in ('cross_slot_map', 'cross_home', 'cross_name_filter', 'cross_ft3185_to_ftx1', 'cross_ftx1_to_ft3185', 'cross_template'):
        rule = N.RULES[key]
        assert rule['rule'] in kinds and rule['evidence'] in ('C', 'E', '?') and rule['source'] and rule['doc']


def test_every_note_of_the_rules_is_covered_by_a_case():
    given = {re.sub(r' \(\d+ entries\)$', '', n) for c in CROSS.values() for n in c['notes']}
    slots, home, name = (N.RULES[k]['params'] for k in ('cross_slot_map', 'cross_home', 'cross_name_filter'))
    expected = set(slots['notes'].values()) | {home['ft3185_to_ftx1']['note_defaults'], home['ftx1_to_ft3185']['note_missing'], name['note']}
    for rule in ('cross_ft3185_to_ftx1', 'cross_ftx1_to_ft3185'):
        p = N.RULES[rule]['params']
        expected |= {dn['note'] for dn in p['document_notes']}
    a = N.RULES['cross_ft3185_to_ftx1']['params']
    expected |= {a['decode']['note'], a['dcs_invert']['note'], a['offset']['non_standard']['note'], a['power']['note']}
    b = N.RULES['cross_ftx1_to_ft3185']['params']
    expected |= {b['notes']['range']}

    def covered(text):
        if '{' not in text:
            return text in given
        head, tail = text.split('{', 1)[0], text.rsplit('}', 1)[1]
        return any(g.startswith(head) and g.endswith(tail) for g in given)
    templated = {a['tone']['note'], b['tone']['note'], b['notes']['mode']}
    missing = [t for t in expected | templated if not covered(t)]
    assert not missing


def test_notes_are_sorted_and_counted():
    for c in CROSS.values():
        assert c['notes'] == sorted(c['notes'])
    assert any(n.endswith(' (3 entries)') for c in CROSS.values() for n in c['notes'])
    assert not any(n.endswith(' (1 entries)') for c in CROSS.values() for n in c['notes'])
    for rule in ('cross_ft3185_to_ftx1', 'cross_ftx1_to_ft3185'):
        assert 'sorted by text' in N.RULES[rule]['params']['note_order'] and "(N entries)" in N.RULES[rule]['params']['notes_given']


def test_rule_data_is_what_the_evaluator_uses():
    changed = copy.deepcopy(N.RULES)
    changed['cross_ftx1_to_ft3185']['params']['accept']['freq_max_hz'] = 146000000
    doc = {'channels': [{'slot': 0, 'used': True, 'name': 'A', 'freq_hz': 145500000, 'mode': 'FM', 'rpt': 'SIMP'},
                        {'slot': 1, 'used': True, 'name': 'B', 'freq_hz': 147000000, 'mode': 'FM', 'rpt': 'SIMP'}]}
    out, notes = N.apply_cross('cross_ftx1_to_ft3185', doc, changed, template=True)
    assert [e['slot'] for e in out['channels']] == [0] and notes == ['channel outside 136-174 MHz dropped', 'no 2 m HOME channel: the HOME comes from the template']
    changed['cross_name_filter']['params']['max_chars'] = 3
    out, _ = N.apply_cross('cross_ftx1_to_ft3185', {'channels': [doc['channels'][0] | {'name': 'ABCDE'}]}, changed, template=True)
    assert out['channels'][0]['name'] == 'ABC'


def test_rule_values_of_the_facts():
    name = N.RULES['cross_name_filter']['params']
    assert len(name['charset']) == name['charset_size'] == 58 and name['max_chars'] == 6
    assert not set('\\|[]^') & set(name['charset'])
    acc = N.RULES['cross_ftx1_to_ft3185']['params']['accept']
    assert (acc['freq_min_hz'], acc['freq_max_hz']) == (136000000, 174000000)
    home = N.RULES['cross_home']['params']['ft3185_to_ftx1']['defaults']
    assert [(d['band'], d['freq_hz'], d['mode']) for d in home] == [
        ('HF', 29300000, 'FM'), ('50MHz', 51000000, 'FM'), ('AIR', 118000000, 'AM'), ('144MHz', 145500000, 'FM'), ('430MHz', 433000000, 'FM')]


def test_round_trip_ft3185_to_ftx1_and_back_keeps_the_shared_fields():
    case = CROSS['cross_ft3185_to_ftx1_repeater_pair']
    ftx1, _ = N.apply_cross('cross_ft3185_to_ftx1', case['document'])
    back, notes = N.apply_cross('cross_ftx1_to_ft3185', ftx1, template=True)
    assert notes == ['no 2 m HOME channel: the HOME comes from the template']
    for a, b in zip(case['document']['channels'], back['channels']):
        for k in ('slot', 'number', 'used', 'scan_skip', 'name', 'freq_hz', 'mode', 'rpt', 'offset_hz', 'tone', 'ctcss_hz', 'dcs'):
            assert a[k] == b[k], k


def test_to_the_ft3185_needs_a_template_and_from_the_ft3185_does_not():
    with pytest.raises(N.TemplateRequired):
        N.apply_cross('cross_ftx1_to_ft3185', {'channels': []})
    assert N.apply_cross('cross_ft3185_to_ftx1', {'channels': []}) == ({'channels': []}, ['HOME bands the FT-3185 does not have get ADMS-19 defaults'])
    with pytest.raises(ValueError):
        N.apply_cross('rt_filter_limits', {})


def test_only_keys_the_ft3185_document_has_are_written():
    out, _ = N.apply_cross('cross_ftx1_to_ft3185', CROSS['cross_ftx1_to_ft3185_ars']['document'], template=True)
    assert not {'tx_hz', 'tx_derived_by', 'tx_freq_hz', 'modes', 'narrow', 'mgrp', 'ipo'} & set(out['channels'][0])
    out, _ = N.apply_cross('cross_ft3185_to_ftx1', CROSS['cross_ft3185_to_ftx1_split']['document'])
    assert not {'offset_hz', 'step', 'tx_power', 'show_name', 'ctcss_dec_hz'} & set(out['channels'][0])
