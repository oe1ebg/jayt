"""Unit tier for tools/normalise.py and the nearest-value cases (SPEC R6 acceptance): data-free."""
import copy
import json
import pathlib
import sys

import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import normalise as N  # noqa: E402

REAL = pathlib.Path(__file__).resolve().parents[2]
CASES = N.cases()


@pytest.mark.parametrize('name', sorted(CASES))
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
