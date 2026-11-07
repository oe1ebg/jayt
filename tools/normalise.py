"""Nearest-value normalisation (SPEC R6), implemented from the rules of spec/dictionary/normalisation.json.

A rule of kind `nearest_value` lists the values one program cannot represent and the nearest value it accepts. This module
evaluates such a rule on a radio document (or a fragment with the same keys) and returns the notes the rule documents.
It also holds the conformance cases (conformance/normalisation/<case>.json) that the generator writes and the unit test
replays: the inputs and the expected outputs are written out here by hand, not computed by the evaluator.
"""
import copy
import json
import pathlib

ROOT = pathlib.Path(__file__).resolve().parents[1]


def load_rules(root=ROOT):
    doc = json.loads((root / 'spec' / 'dictionary' / 'normalisation.json').read_text(encoding='utf-8'))
    return {r['key']: r for r in doc['rules']}


RULES = load_rules()


def _lists(doc, paths):
    """The lists of entries named by the dotted paths that the document has."""
    for path in paths:
        cur = doc
        for part in path.split('.'):
            cur = cur.get(part) if isinstance(cur, dict) else None
        if isinstance(cur, list):
            yield from cur


def apply_nearest(rule_key, doc, rules=None):
    """Apply the nearest_value rule `rule_key` to a copy of `doc`. Returns (new document, notes).

    A value of `values[i].key` under each group of `values[i].group` (`modes.*`: every key of the entry's `modes`) of each entry
    of the rule's `lists` that is non-zero (zero stays when `zero_stays`) and outside [min, max] becomes the nearest bound.
    One note per distinct (group, key, old, new), sorted by those four, with the number of entries it changed."""
    rule = (rules or RULES)[rule_key]
    p = rule['params']
    out = copy.deepcopy(doc)
    changed = {}
    for entry in _lists(out, p['lists']):
        for spec in p['values']:
            container, star = spec['group'].split('.')
            if star != '*':
                raise ValueError('only a group of the form <key>.* is defined')
            for group, values in (entry.get(container) or {}).items():
                v = (values or {}).get(spec['key'])
                if not isinstance(v, int) or isinstance(v, bool):
                    continue
                if v == 0 and spec.get('zero_stays'):
                    continue
                if spec['min'] <= v <= spec['max']:
                    continue
                new = spec['min'] if v < spec['min'] else spec['max']
                values[spec['key']] = new
                k = (group, spec['key'], v, new, spec['unit'])
                changed[k] = changed.get(k, 0) + 1
    notes = []
    for (group, key, old, new, unit), count in sorted(changed.items(), key=lambda kv: kv[0][:4]):
        notes.append(p['note'].format(group=group, key=key, old=old, new=new, unit=unit, count=count, program=p['program'],
                                      entries=p['note_entries'][0 if count == 1 else 1]))
    return out, notes


# ---------------------------------------------------------------------------------------------------- the cases
def _entry(slot, **groups):
    return {'slot': slot, 'modes': {g: dict(v) for g, v in groups.items()}}


def _case(rule, description, document, expected, notes):
    return {'rule': rule, 'target': 'rtsystems', 'description': description, 'document': document, 'expected': expected,
            'notes': notes}


def cases():
    """{case name: case document}. `document` is a fragment of a radio document that has the keys the rule reads."""
    rule = 'rt_filter_limits'
    out = {}
    out['rt_contour_below'] = _case(
        rule, 'Contour positions below the RT list (ADMS-19 accepts 10 Hz and up) become the lowest RT position.',
        {'channels': [_entry(0, SSB={'cont_hz': 10, 'notch_hz': 1500}), _entry(1, CW={'cont_hz': 40, 'notch_hz': 1500})]},
        {'channels': [_entry(0, SSB={'cont_hz': 50, 'notch_hz': 1500}), _entry(1, CW={'cont_hz': 50, 'notch_hz': 1500})]},
        ['CW cont_hz 40 Hz is outside the list of RT, written as 50 Hz (1 entry)',
         'SSB cont_hz 10 Hz is outside the list of RT, written as 50 Hz (1 entry)'])
    out['rt_contour_above'] = _case(
        rule, 'A contour position above the RT list becomes the highest RT position.',
        {'channels': [_entry(0, AM={'cont_hz': 3250, 'notch_hz': 1500})]},
        {'channels': [_entry(0, AM={'cont_hz': 3200, 'notch_hz': 1500})]},
        ['AM cont_hz 3250 Hz is outside the list of RT, written as 3200 Hz (1 entry)'])
    out['rt_notch_above'] = _case(
        rule, 'A notch position above the RT list becomes the highest RT position; the lowest RT notch position is 10 Hz and stays.',
        {'channels': [_entry(0, DATA={'cont_hz': 1500, 'notch_hz': 4000}, RTTY={'cont_hz': 1500, 'notch_hz': 10})]},
        {'channels': [_entry(0, DATA={'cont_hz': 1500, 'notch_hz': 3200}, RTTY={'cont_hz': 1500, 'notch_hz': 10})]},
        ['DATA notch_hz 4000 Hz is outside the list of RT, written as 3200 Hz (1 entry)'])
    out['rt_zero_stays'] = _case(
        rule, 'Zero is not a position (RT shows an empty cell) and is left alone.',
        {'channels': [_entry(0, SSB={'cont_hz': 0, 'notch_hz': 0})]},
        {'channels': [_entry(0, SSB={'cont_hz': 0, 'notch_hz': 0})]},
        [])
    out['rt_in_range'] = _case(
        rule, 'Values on and inside the limits are not changed and give no note.',
        {'channels': [_entry(0, SSB={'cont_hz': 50, 'notch_hz': 10}, CW={'cont_hz': 3200, 'notch_hz': 3200})]},
        {'channels': [_entry(0, SSB={'cont_hz': 50, 'notch_hz': 10}, CW={'cont_hz': 3200, 'notch_hz': 3200})]},
        [])
    out['rt_counted'] = _case(
        rule, 'The same change in several entries of different lists gives one note with the number of entries.',
        {'channels': [_entry(0, SSB={'cont_hz': 10, 'notch_hz': 1500}), _entry(1, SSB={'cont_hz': 10, 'notch_hz': 1500})],
         'pms': [_entry(999, SSB={'cont_hz': 10, 'notch_hz': 1500})],
         'special': {'five_mhz': [_entry(1099, SSB={'cont_hz': 10, 'notch_hz': 1500})], 'emg': [], 'wx': [
             _entry(1115, SSB={'cont_hz': 10, 'notch_hz': 1500})]}},
        {'channels': [_entry(0, SSB={'cont_hz': 50, 'notch_hz': 1500}), _entry(1, SSB={'cont_hz': 50, 'notch_hz': 1500})],
         'pms': [_entry(999, SSB={'cont_hz': 50, 'notch_hz': 1500})],
         'special': {'five_mhz': [_entry(1099, SSB={'cont_hz': 50, 'notch_hz': 1500})], 'emg': [], 'wx': [
             _entry(1115, SSB={'cont_hz': 10, 'notch_hz': 1500})]}},
        ['SSB cont_hz 10 Hz is outside the list of RT, written as 50 Hz (4 entries)'])
    return out
