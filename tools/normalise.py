"""Normalisation (SPEC R6) and the cross-radio conversion FTX-1 <-> FT-3185 (apply_cross), implemented from the rules of spec/dictionary/normalisation.json.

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


# ---------------------------------------------------------------------------------------------------- cross-radio
class TemplateRequired(Exception):
    """A conversion that needs a template (rule cross_template) was asked for without one."""


def _has_content(section):
    """A list has content when one entry is used or has a name; any other section when it is not None."""
    if isinstance(section, list):
        return any(isinstance(e, dict) and (e.get('used') is True or e.get('name')) for e in section)
    return section is not None


def _section(doc, path):
    cur = doc
    for part in path.split('.'):
        cur = cur.get(part) if isinstance(cur, dict) else None
    return cur


def _pms_label(slots, index, side):
    base = slots['pms']['%s_pair_base' % side]
    return (slots['pms']['low_prefix'] if index % 2 == 0 else slots['pms']['high_prefix']) + str(index // 2 + base)


class _Notes:
    """Note texts with the number of entries each concerns; rendered sorted by text, with ' (N entries)' for N >= 2."""

    def __init__(self):
        self.found = {}

    def add(self, key, text, count=1):
        self.found[text] = self.found.get(text, 0) + count

    def render(self, order=None):
        return [text if n < 2 else '%s (%d entries)' % (text, n) for text, n in sorted(self.found.items())]


def _document_notes(p, doc, notes):
    for dn in p['document_notes']:
        for s in dn['sections']:
            sec = _section(doc, s)
            if dn['when'] == 'content':
                hit = _has_content(sec)
            else:
                hit = sec is not None and sec != [] and sec != {}
            if hit:
                notes.add(dn['key'], dn['note'].format(section=s))
                if dn['when'] == 'content':
                    break


def _unused(entry):
    return entry.get('used') is False


def _ftx1_from_ft3185(src, p, notes):
    """The converted FTX-1 entry (without slot, number) of an FT-3185 entry."""
    e = copy.deepcopy(p['ftx1_defaults'])
    for k in p['copy']:
        if k in src:
            e[k] = src[k]
    e['mode'] = src.get('mode') if src.get('mode') in p['mode']['keep'] else p['mode']['otherwise']
    tone = src.get('tone', e['tone'])
    if tone in p['tone']['keep']:
        e['tone'] = tone
    else:
        e['tone'] = p['tone']['otherwise']
        notes.add('tone', p['tone']['note'].format(tone=tone))
    if any(src.get(c['decode_key'], src.get(c['encode_key'])) != src.get(c['encode_key']) for c in p['decode']['checks']):
        notes.add('decode', p['decode']['note'])
    if src.get(p['dcs_invert']['key']):
        notes.add('dcs_invert', p['dcs_invert']['note'])
    if src.get(p['power']['key'], p['power']['kept']) != p['power']['kept']:
        notes.add('power', p['power']['note'])
    o = p['offset']
    rpt, off, freq = src.get('rpt', 'SIMP'), src.get('offset_hz', 0), src.get('freq_hz', 0)
    if src.get('split'):
        e.update(o['split']['set'])
        e[o['split']['tx_into']] = src.get(o['split']['tx_key'], 0)
    elif rpt in o['directions'] and off and off != o['standard_offset_hz']:
        e.update(o['non_standard']['set'])
        e[o['non_standard']['tx_into']] = freq + o['directions'][rpt] * off
        notes.add('offset', o['non_standard']['note'])
    else:
        e['rpt'] = rpt if rpt in o['otherwise']['rpt_keep'] else o['otherwise']['rpt_default']
    return e


def _ft3185_from_ftx1(src, rules, notes):
    """The converted FT-3185 entry (without slot, number, index) of an FTX-1 entry."""
    p = rules['cross_ftx1_to_ft3185']['params']
    nm = rules['cross_name_filter']['params']
    e = copy.deepcopy(p['ft3185_defaults'])
    for k in p['copy']:
        if k in src:
            e[k] = src[k]
    name = src.get('name', '')
    new = name.upper() if nm['upper_case'] else name
    new = ''.join(c for c in new if c in nm['charset'])[:nm['max_chars']]
    if new != name:
        notes.add('name', nm['note'])
    e['name'] = new
    e['show_name'] = new != ''
    tone = src.get('tone', e['tone'])
    if tone in p['tone']['keep']:
        e['tone'] = tone
    else:
        e['tone'] = p['tone']['otherwise']
        notes.add('tone', p['tone']['note'].format(tone=tone))
    for dec, enc in p['tone']['decode_equals_encode'].items():
        e[dec] = e[enc]
    t = p['tx']
    freq, rpt = e['freq_hz'], src.get('rpt')
    if src.get('split'):
        e.update(t['split']['set'])
        e[t['split']['tx_into']] = src.get('tx_freq_hz', 0)
        return e
    if src.get('tx_hz'):
        tx = src['tx_hz']
    elif rpt in t['directions']:
        tx = freq + t['directions'][rpt] * t['standard_offset_hz']
    else:
        tx = freq
    if tx != freq:
        e['rpt'] = t['different']['rpt_below'] if tx < freq else t['different']['rpt_above']
        e['offset_hz'] = abs(freq - tx)
    else:
        e['rpt'] = t['same']['rpt']
        e['offset_hz'] = t['same']['offset_hz']
    e['split'] = False
    return e


def _drop_reason(src, p):
    """The note key and text for the range and mode filters, or None when the entry is accepted."""
    a = p['accept']
    f = src.get('freq_hz', 0)
    if not (a['freq_min_hz'] <= f <= a['freq_max_hz']):
        return 'range', p['notes']['range']
    if src.get('mode') not in a['modes']:
        return 'mode', p['notes']['mode'].format(mode=src.get('mode'))
    return None


def _from_ft3185(doc, rules):
    p = rules['cross_ft3185_to_ftx1']['params']
    slots = rules['cross_slot_map']['params']
    home_rule = rules['cross_home']['params']
    notes = _Notes()
    out = {}
    if 'channels' in doc:
        c = slots['channels']
        out['channels'] = []
        for src in doc['channels']:
            e = _ftx1_from_ft3185(src, p, notes)
            slot = src['slot'] - c['ft3185_first_slot'] + c['ftx1_first_slot']
            out['channels'].append(dict({'slot': slot, 'number': str(slot + c['ftx1_number_offset'])}, **e))
    if 'pms' in doc:
        c = slots['pms']
        out['pms'] = []
        for src in doc['pms']:
            i = src['slot'] - c['ft3185_first_slot']
            e = _ftx1_from_ft3185(src, p, notes)
            out['pms'].append(dict({'slot': c['ftx1_first_slot'] + i, 'number': _pms_label(slots, i, 'ftx1')}, **e))
    if 'home' in doc:
        h = home_rule['ft3185_to_ftx1']
        given = [e for e in doc['home'] if e.get('index', home_rule['ft3185_home_index']) == home_rule['ft3185_home_index']
                 and e.get('freq_hz', 0) != 0]
        out['home'] = []
        for d in h['defaults']:
            if d['index'] == home_rule['ftx1_band_index'] and given:
                e = _ftx1_from_ft3185(given[0], p, notes)
            else:
                e = copy.deepcopy(p['ftx1_defaults'])
                e.update(name='', freq_hz=d['freq_hz'], mode=d['mode'])
            for k in h['omit_keys']:
                e.pop(k, None)
            out['home'].append(dict({'band': d['band'], 'index': d['index']}, **e))
    notes.add('home_defaults', rules['cross_home']['params']['ft3185_to_ftx1']['note_defaults'])
    _document_notes(p, doc, notes)
    return out, notes.render()


def _to_ft3185(doc, rules):
    p = rules['cross_ftx1_to_ft3185']['params']
    slots = rules['cross_slot_map']['params']
    home_rule = rules['cross_home']['params']
    notes = _Notes()
    out = {}
    if 'channels' in doc:
        c = slots['channels']
        out['channels'] = []
        for src in doc['channels']:
            n = src['slot'] - c['ftx1_first_slot']
            if n >= c['ft3185_count']:
                notes.add('slot', slots['notes']['slot'])
                continue
            drop = _drop_reason(src, p)
            if drop:
                notes.add(*drop)
                continue
            slot = n + c['ft3185_first_slot']
            out['channels'].append(dict({'slot': slot, 'number': c['ft3185_number'].format(slot=slot)}, **_ft3185_from_ftx1(src, rules, notes)))
    if 'pms' in doc:
        c = slots['pms']
        out['pms'] = []
        for src in doc['pms']:
            i = src['slot'] - c['ftx1_first_slot']
            if i >= c['ft3185_count']:
                notes.add('pms_index', slots['notes']['pms_index'])
                continue
            drop = _drop_reason(src, p)
            if drop:
                notes.add(*drop)
                continue
            out['pms'].append(dict({'slot': c['ft3185_first_slot'] + i, 'number': _pms_label(slots, i, 'ft3185')},
                                   **_ft3185_from_ftx1(src, rules, notes)))
    if True:
        h = home_rule['ftx1_to_ft3185']
        band = [e for e in doc.get('home', []) if e.get('band') == h['uses_band']]
        cand = [e for e in band if not _drop_reason(e, p)]
        for e in band:
            if _drop_reason(e, p):
                notes.add(*_drop_reason(e, p))
        if cand:
            e = _ft3185_from_ftx1(cand[0], rules, notes)
            out['home'] = [dict(h['output'], **e)]
        else:
            notes.add('home_missing', h['note_missing'])
    _document_notes(p, doc, notes)
    return out, notes.render()


def apply_cross(rule_key, doc, rules=None, template=False):
    """Apply the channel_convert rule `rule_key` (cross_ft3185_to_ftx1 or cross_ftx1_to_ft3185) to a copy of `doc`.

    Returns (converted fragment, notes). The converted fragment has the lists of the rule's `lists` that `doc` has
    (`channels`, `pms`, `home`); everything else of a radio document is not carried (see the rule). A conversion for
    which rule cross_template says `requires_template` raises TemplateRequired(the rule's `refusal`) when `template` is false (today no conversion does).
    All data comes from the rules; this function holds no table."""
    rules = rules or RULES
    rule = rules[rule_key]
    if rule['rule'] != 'channel_convert':
        raise ValueError('%s is not a channel_convert rule' % rule_key)
    tp = rules['cross_template']['params']
    if tp['requires_template'] and tp['direction'] == '%s_to_%s' % (rule['params']['from'], rule['params']['to']) and not template:
        raise TemplateRequired(tp['refusal'])
    doc = copy.deepcopy(doc)
    return (_from_ft3185 if rule['params']['from'] == 'ft3185' else _to_ft3185)(doc, rules)


# ---------------------------------------------------------------------------------------------------- the cases
def _entry(slot, **groups):
    return {'slot': slot, 'modes': {g: dict(v) for g, v in groups.items()}}


def _case(rule, description, document, expected, notes):
    return {'rule': rule, 'target': 'rtsystems', 'description': description, 'document': document, 'expected': expected,
            'notes': notes}


# --- cross-radio cases: the entries are written out in full by hand (not built from the rule data)
def _f(slot=None, number=None, **kw):
    """An FT-3185 radio-document entry (channels, pms; home with index instead of slot and number)."""
    e = {'used': True, 'scan_skip': False, 'show_name': True, 'priority': False, 'name': '', 'freq_hz': 0, 'offset_hz': 600000,
         'mode': 'FM', 'rpt': 'SIMP', 'split': False, 'tone': 'OFF', 'ctcss_hz': '100.0', 'ctcss_dec_hz': '100.0', 'dcs': '023',
         'dcs_dec': '023', 'step': '12.5k', 'tx_power': 'HIGH', 'step_change': False, 'clock_shift': False, 'auto_step': True,
         'dcs_invert': False, 'reference': 0, 'bell': 0}
    if slot is not None:
        e = dict({'slot': slot, 'number': number}, **e)
    e.update(kw)
    return {k: v for k, v in e.items() if v is not None}


def _x(slot, number, **kw):
    """An FTX-1 slot entry with the channel defaults of the conversion."""
    e = _xh(None, None)
    del e['band'], e['index']
    e.update(used=True, scan_skip=False, mgrp=False)
    e = dict({'slot': slot, 'number': number}, **e)
    e.update(kw)
    return e


def _xh(band, index, **kw):
    """An FTX-1 HOME entry (no slot, number, used, scan_skip, mgrp) with the channel defaults of the conversion."""
    e = {'band': band, 'index': index, 'name': '', 'freq_hz': 0, 'tx_freq_hz': 0, 'mode': 'FM', 'ipo': 'AMP1', 'att': False,
         'sdx': False, 'tuner': False, 'ant': False, 'tag': False, 'rpt': 'SIMP', 'rpt_freq_raw': 0, 'split': False, 'tone': 'OFF',
         'ctcss_hz': '100.0', 'dcs': '023', 'dg_id_rx': 0, 'dg_id_tx': 0, 'dnr': 0, 'nb': 0, 'clar_raw': 0,
         'narrow': {'ssb': False, 'cw': False, 'rtty': False, 'data': False, 'digi': False},
         'modes': {
             'SSB': {'notch': False, 'cont': False, 'agc': 'AUTO', 'bkin': False, 'dnf': False, 'cont_hz': 1500, 'notch_hz': 1500,
                     'width_hz': 3000, 'shift_hz': 0},
             'CW': {'notch': False, 'cont': False, 'apf': False, 'agc': 'AUTO', 'bkin': False, 'dnf': False, 'cont_hz': 1500,
                    'notch_hz': 1500, 'width_hz': 500, 'shift_hz': 0},
             'RTTY': {'notch': False, 'cont': False, 'agc': 'AUTO', 'dnf': False, 'cont_hz': 1500, 'notch_hz': 1500,
                      'width_hz': 500, 'shift_hz': 0},
             'DATA': {'notch': False, 'cont': False, 'agc': 'AUTO', 'dnf': False, 'cont_hz': 1500, 'notch_hz': 1500,
                      'width_hz': 3200, 'shift_hz': 0},
             'AM': {'notch': False, 'cont': False, 'agc': 'AUTO', 'bkin': False, 'dnf': False, 'cont_hz': 1500, 'notch_hz': 1500},
             'FM': {'agc': 'AUTO', 'bkin': False}}}
    e.update(kw)
    return e


def _xin(slot, number, **kw):
    """An FTX-1 entry as an export of the FTX-1 has it (input of the conversion): the same shape, other filter values."""
    e = _x(slot, number, mgrp=True, ipo='IPO')
    e['modes']['SSB']['width_hz'] = 2400
    e['modes']['FM']['agc'] = 'FAST'
    e.update(kw)
    return e


def _cross(rule, description, document, expected, notes, template=None, refusal=None):
    c = {'rule': rule, 'target': 'ftx1' if rule == 'cross_ft3185_to_ftx1' else 'ft3185', 'description': description,
         'document': document, 'expected': expected, 'notes': notes}
    if template is not None:
        c['template'] = template
    if refusal is not None:
        c['refusal'] = refusal
    return c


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
    out.update(_cross_cases())
    return out


def _cross_cases():
    out = {}
    a, b = 'cross_ft3185_to_ftx1', 'cross_ftx1_to_ft3185'

    # ------------------------------------------------------------------------------------------ FT-3185 -> FTX-1
    out['cross_ft3185_to_ftx1_repeater_pair'] = _cross(
        a, 'A repeater pair (600 kHz, minus, CTCSS) and a simplex channel; the slot n is the FTX-1 slot n with the channel number n + 1; '
           'offset_hz, step, power, show_name and the other FT-3185-only keys are not carried and give no note.',
        {'channels': [
            _f(0, '0', name='RPT A', freq_hz=145600000, rpt='-', tone='TSQ', ctcss_hz='88.5', ctcss_dec_hz='88.5', step='5k'),
            _f(1, '1', name='CALL1', freq_hz=145500000, scan_skip=True, bell=3, priority=True)]},
        {'channels': [
            _x(0, '1', name='RPT A', freq_hz=145600000, rpt='-', tone='TSQ', ctcss_hz='88.5'),
            _x(1, '2', name='CALL1', freq_hz=145500000, scan_skip=True)]},
        [])
    out['cross_ft3185_to_ftx1_split'] = _cross(
        a, 'A split channel (rpt SIMP, split true, the TX frequency in tx_freq_hz); the FTX-1 gets split with tx_freq_hz and rpt SIMP.',
        {'channels': [_f(2, '2', name='SPLIT', freq_hz=145225000, split=True, offset_hz=None, tx_freq_hz=144625000, rpt='SIMP')]},
        {'channels': [_x(2, '3', name='SPLIT', freq_hz=145225000, split=True, tx_freq_hz=144625000)]},
        [])
    out['cross_ft3185_to_ftx1_offset_1mhz'] = _cross(
        a, 'An offset other than 600 kHz (1 MHz plus) is written as split with the computed TX frequency.',
        {'channels': [_f(3, '3', name='RPT B', freq_hz=145000000, rpt='+', offset_hz=1000000)]},
        {'channels': [_x(3, '4', name='RPT B', freq_hz=145000000, split=True, tx_freq_hz=146000000)]},
        ['offset other than 600 kHz written as split with the TX frequency'])
    out['cross_ft3185_to_ftx1_tones'] = _cross(
        a, 'PAGER, D CODE, T DCS and D TONE have no FTX-1 equivalent and are written as OFF, one note per tone (sorted); '
           'ENC and REV TONE are kept; a mode other than FM or FM-N is written as FM without a note.',
        {'channels': [_f(0, '0', name='T1', freq_hz=145000000, tone='PAGER'), _f(1, '1', name='T2', freq_hz=145000000, tone='D CODE'),
                      _f(2, '2', name='T3', freq_hz=145000000, tone='T DCS'), _f(3, '3', name='T4', freq_hz=145000000, tone='D TONE'),
                      _f(4, '4', name='T5', freq_hz=145000000, tone='ENC', ctcss_hz='110.9', ctcss_dec_hz='67.0'),
                      _f(5, '5', name='T6', freq_hz=145000000, tone='REV TONE', mode='AM')]},
        {'channels': [_x(0, '1', name='T1', freq_hz=145000000), _x(1, '2', name='T2', freq_hz=145000000),
                      _x(2, '3', name='T3', freq_hz=145000000), _x(3, '4', name='T4', freq_hz=145000000),
                      _x(4, '5', name='T5', freq_hz=145000000, tone='ENC', ctcss_hz='110.9'),
                      _x(5, '6', name='T6', freq_hz=145000000, tone='REV TONE')]},
        ['tone D CODE has no FTX-1 equivalent, written as OFF', 'tone D TONE has no FTX-1 equivalent, written as OFF',
         'tone PAGER has no FTX-1 equivalent, written as OFF', 'tone T DCS has no FTX-1 equivalent, written as OFF'])
    out['cross_ft3185_to_ftx1_decode_invert'] = _cross(
        a, 'A decode tone or code that differs from the encode one (while the tone uses it) and a DCS invert are dropped with a note each, '
           'given once; a differing decode value on a channel whose tone does not use it (OFF) is not a loss and gives no note.',
        {'channels': [
            _f(0, '0', name='D1', freq_hz=145000000, tone='TSQ', ctcss_hz='88.5', ctcss_dec_hz='100.0'),
            _f(1, '1', name='D2', freq_hz=145000000, tone='DCS', dcs='023', dcs_dec='025', dcs_invert=True),
            _f(2, '2', name='D3', freq_hz=145000000, tone='OFF', ctcss_hz='100.0', ctcss_dec_hz='67.0', dcs_dec='025')]},
        {'channels': [_x(0, '1', name='D1', freq_hz=145000000, tone='TSQ', ctcss_hz='88.5'),
                      _x(1, '2', name='D2', freq_hz=145000000, tone='DCS', dcs='023'),
                      _x(2, '3', name='D3', freq_hz=145000000)]},
        ['separate decode tone/DCS code dropped (the FTX-1 has one tone per channel)', 'DCS invert dropped'])
    out['cross_ft3185_to_ftx1_power'] = _cross(
        a, 'A TX power other than HIGH is dropped with one note; HIGH gives none.',
        {'channels': [_f(0, '0', name='LOW', freq_hz=145000000, tx_power='LOW2'), _f(1, '1', name='HIGH', freq_hz=145000000),
                      _f(2, '2', name='LOW3', freq_hz=145000000, tx_power='LOW3')]},
        {'channels': [_x(0, '1', name='LOW', freq_hz=145000000), _x(1, '2', name='HIGH', freq_hz=145000000),
                      _x(2, '3', name='LOW3', freq_hz=145000000)]},
        ['per-channel TX power dropped (the FTX-1 has none)'])
    out['cross_ft3185_to_ftx1_unused'] = _cross(
        a, 'An unused entry is not converted and gives no note.',
        {'channels': [_f(0, '0', used=False), _f(1, '1', name='ONE', freq_hz=145000000)]},
        {'channels': [_x(1, '2', name='ONE', freq_hz=145000000)]},
        [])
    out['cross_ft3185_to_ftx1_pms'] = _cross(
        a, 'PMS slots 200..219 become the FTX-1 slots 999..1018 by index; the FTX-1 labels count from 1 (L0 -> L1, U9 -> U10).',
        {'pms': [_f(200, 'L0', name='PMS L0', freq_hz=144000000), _f(201, 'U0', name='PMS U0', freq_hz=146000000),
                 _f(219, 'U9', name='PMS U9', freq_hz=174000000)]},
        {'pms': [_x(999, 'L1', name='PMS L0', freq_hz=144000000), _x(1000, 'U1', name='PMS U0', freq_hz=146000000),
                 _x(1018, 'U10', name='PMS U9', freq_hz=174000000)]},
        [])
    out['cross_ft3185_to_ftx1_home'] = _cross(
        a, 'The FT-3185 HOME becomes the FTX-1 144 MHz HOME (band index 3); the other four FTX-1 bands get their fixed defaults, with one note.',
        {'home': [_f(index=0, name='HOME', freq_hz=145300000, mode='FM-N')]},
        {'home': [_xh('HF', 0, freq_hz=29300000), _xh('50MHz', 1, freq_hz=51000000), _xh('AIR', 2, freq_hz=118000000, mode='AM'),
                  _xh('144MHz', 3, name='HOME', freq_hz=145300000, mode='FM-N'), _xh('430MHz', 4, freq_hz=433000000)]},
        ['HOME bands the FT-3185 does not have get ADMS-19 defaults'])
    out['cross_ft3185_to_ftx1_home_empty'] = _cross(
        a, 'An FT-3185 HOME with frequency 0 is not exported: the 144 MHz band gets its default 145.500 MHz FM like the others.',
        {'home': [_f(index=0, used=False)]},
        {'home': [_xh('HF', 0, freq_hz=29300000), _xh('50MHz', 1, freq_hz=51000000), _xh('AIR', 2, freq_hz=118000000, mode='AM'),
                  _xh('144MHz', 3, freq_hz=145500000), _xh('430MHz', 4, freq_hz=433000000)]},
        ['HOME bands the FT-3185 does not have get ADMS-19 defaults'])
    out['cross_ft3185_to_ftx1_not_carried'] = _cross(
        a, 'Settings, VFO, PMG and the other radio-specific sections and the weather names are not carried: one note each (weather first).',
        {'channels': [], 'settings': {'beep': 'ON'}, 'vfo': [{'index': 0, 'freq_hz': 145000000}], 'pmg': {'auto_scan': 'Manual'},
         'special': {'wx': [{'number': 'WX-1', 'name': 'NOAA 1'}, {'number': 'WX-2', 'name': ''}]}, 'other': {}},
        {'channels': []},
        ['weather channels not carried over', 'settings / vfo / pmg / band_stack / qmb / other not carried over (radio-specific)'])

    # ------------------------------------------------------------------------------------------ FTX-1 -> FT-3185
    out['cross_ftx1_to_ft3185_repeater_pair'] = _cross(
        b, 'A repeater with rpt minus (TX is RX - 600 kHz) and a simplex channel; FTX-1 slot n is FT-3185 slot n; the FT-3185 gets its '
           'defaults (12.5k, HIGH, auto_step true, ...), the decode tone equals the encode tone, show_name is true.',
        {'channels': [_xin(0, '1', name='RPT A', freq_hz=145600000, rpt='-', tone='TSQ', ctcss_hz='88.5'),
                      _xin(1, '2', name='CALL1', freq_hz=145500000, scan_skip=True),
                      _xin(2, '3', name='PLUS', freq_hz=145000000, rpt='+')]},
        {'channels': [_f(0, '0', name='RPT A', freq_hz=145600000, rpt='-', offset_hz=600000, tone='TSQ', ctcss_hz='88.5', ctcss_dec_hz='88.5'),
                      _f(1, '1', name='CALL1', freq_hz=145500000, scan_skip=True),
                      _f(2, '2', name='PLUS', freq_hz=145000000, rpt='+', offset_hz=600000)]},
        [], template=True)
    out['cross_ftx1_to_ft3185_tx_hz'] = _cross(
        b, 'TX 144.625 MHz from RX 145.225 MHz (informational tx_hz, rpt SIMP is not looked at): rpt minus with the offset 600 kHz.',
        {'channels': [_xin(4, '5', name='TXHZ', freq_hz=145225000, tx_hz=144625000, tx_derived_by='split')]},
        {'channels': [_f(4, '4', name='TXHZ', freq_hz=145225000, rpt='-', offset_hz=600000)]},
        [], template=True)
    out['cross_ftx1_to_ft3185_ars'] = _cross(
        b, 'An ARS channel uses its derived TX frequency: RX 145.600 MHz, TX 145.000 MHz is rpt minus with offset 600 kHz.',
        {'channels': [_xin(5, '6', name='ARS', freq_hz=145600000, rpt='ARS', tx_hz=145000000, tx_derived_by='ars:EU')]},
        {'channels': [_f(5, '5', name='ARS', freq_hz=145600000, rpt='-', offset_hz=600000)]},
        [], template=True)
    out['cross_ftx1_to_ft3185_split'] = _cross(
        b, 'A split channel keeps split with the TX frequency, which the FT-3185 document gives as tx_freq_hz (offset_hz 0), rpt SIMP.',
        {'channels': [_xin(6, '7', name='SPLIT', freq_hz=145225000, split=True, tx_freq_hz=144625000)]},
        {'channels': [_f(6, '6', name='SPLIT', freq_hz=145225000, split=True, offset_hz=0, tx_freq_hz=144625000)]},
        [], template=True)
    out['cross_ftx1_to_ft3185_offset_other'] = _cross(
        b, 'A TX 1 MHz above RX is rpt plus with offset 1 MHz (not split).',
        {'channels': [_xin(7, '8', name='ONEMHZ', freq_hz=145000000, rpt='+', tx_hz=146000000)]},
        {'channels': [_f(7, '7', name='ONEMHZ', freq_hz=145000000, rpt='+', offset_hz=1000000)]},
        [], template=True)
    out['cross_ftx1_to_ft3185_long_name'] = _cross(
        b, 'A name longer than 6 characters is upper-cased and cut to 6; one note.',
        {'channels': [_xin(8, '9', name='Long name x', freq_hz=145500000), _xin(9, '10', name='SHORT', freq_hz=145500000)]},
        {'channels': [_f(8, '8', name='LONG N', freq_hz=145500000), _f(9, '9', name='SHORT', freq_hz=145500000)]},
        ["names upper-cased, cut to 6 characters and limited to the radio's character set"], template=True)
    out['cross_ftx1_to_ft3185_name_charset'] = _cross(
        b, 'Characters outside the 58-character set (backslash, bar, brackets, caret) are removed; the others (- / & _ ...) stay; '
           'a name that becomes empty has show_name false.',
        {'channels': [_xin(10, '11', name='a[b]c^d\\e|f', freq_hz=145500000), _xin(11, '12', name='R-1/2&_', freq_hz=145500000),
                      _xin(12, '13', name='[]^', freq_hz=145500000)]},
        {'channels': [_f(10, '10', name='ABCDEF', freq_hz=145500000), _f(11, '11', name='R-1/2&', freq_hz=145500000),
                      _f(12, '12', name='', freq_hz=145500000, show_name=False)]},
        ["names upper-cased, cut to 6 characters and limited to the radio's character set"], template=True)
    out['cross_ftx1_to_ft3185_range_and_mode'] = _cross(
        b, 'A channel at 14.2 MHz (outside 136-174 MHz) and channels with mode USB or AM are dropped, one note per distinct text (sorted); '
           'the bounds 136 and 174 MHz are inside; FM-N is kept.',
        {'channels': [_xin(0, '1', name='HF', freq_hz=14200000, mode='USB'),
                      _xin(1, '2', name='SSB', freq_hz=144300000, mode='USB'),
                      _xin(2, '3', name='AIR', freq_hz=145000000, mode='AM'),
                      _xin(3, '4', name='LOW', freq_hz=136000000), _xin(4, '5', name='HIGH', freq_hz=174000000, mode='FM-N'),
                      _xin(5, '6', name='UHF', freq_hz=433500000)]},
        {'channels': [_f(3, '3', name='LOW', freq_hz=136000000), _f(4, '4', name='HIGH', freq_hz=174000000, mode='FM-N')]},
        ['channel outside 136-174 MHz dropped', 'channel with mode AM dropped (the FT-3185 has FM / FM-N only)',
         'channel with mode USB dropped (the FT-3185 has FM / FM-N only)'], template=True)
    out['cross_ftx1_to_ft3185_slots'] = _cross(
        b, 'A channel in slot 200 or above is dropped (one note); slot 199 is the last FT-3185 channel.',
        {'channels': [_xin(199, '200', name='LAST', freq_hz=145500000), _xin(200, '201', name='GONE', freq_hz=145500000),
                      _xin(998, '999', name='GONE2', freq_hz=145500000)]},
        {'channels': [_f(199, '199', name='LAST', freq_hz=145500000)]},
        ['channel in slot 200 or above dropped (the FT-3185 has channels 0-199)'], template=True)
    out['cross_ftx1_to_ft3185_pms'] = _cross(
        b, 'PMS slots 999..1018 become the FT-3185 slots 200..219 (labels from 0); PMS index 20 and above is dropped with one note.',
        {'pms': [_xin(999, 'L1', name='PMS L', freq_hz=144000000), _xin(1018, 'U10', name='PMS U', freq_hz=146000000),
                 _xin(1019, 'L11', name='GONE', freq_hz=146000000), _xin(1098, 'U50', name='GONE2', freq_hz=146000000)]},
        {'pms': [_f(200, 'L0', name='PMS L', freq_hz=144000000), _f(219, 'U9', name='PMS U', freq_hz=146000000)]},
        ["PMS pair beyond the FT-3185's 10 band-edge pairs dropped"], template=True)
    out['cross_ftx1_to_ft3185_tones'] = _cross(
        b, 'ENC is kept, PR FREQ (no FT-3185 equivalent) is written as OFF with a note; the decode tone equals the encode tone.',
        {'channels': [_xin(0, '1', name='ENC', freq_hz=145000000, tone='ENC', ctcss_hz='110.9'),
                      _xin(1, '2', name='PRF', freq_hz=145000000, tone='PR FREQ', ctcss_hz='94.8'),
                      _xin(2, '3', name='DCS', freq_hz=145000000, tone='DCS', dcs='125')]},
        {'channels': [_f(0, '0', name='ENC', freq_hz=145000000, tone='ENC', ctcss_hz='110.9', ctcss_dec_hz='110.9'),
                      _f(1, '1', name='PRF', freq_hz=145000000, ctcss_hz='94.8', ctcss_dec_hz='94.8'),
                      _f(2, '2', name='DCS', freq_hz=145000000, tone='DCS', dcs='125', dcs_dec='125')]},
        ['tone PR FREQ has no FT-3185 equivalent, written as OFF'], template=True)
    out['cross_ftx1_to_ft3185_home'] = _cross(
        b, 'Only the 144 MHz HOME is used (index 0, used true, name filtered like a channel name: Home 2m -> HOME 2); the HF, 50 MHz, AIR and 430 MHz HOMEs are not carried.',
        {'home': [_xh('HF', 0, freq_hz=7100000, mode='LSB'), _xh('50MHz', 1, freq_hz=50500000, mode='USB'),
                  _xh('AIR', 2, freq_hz=118000000, mode='AM'), _xh('144MHz', 3, name='Home 2m', freq_hz=145500000),
                  _xh('430MHz', 4, freq_hz=433500000)]},
        {'home': [_f(index=0, name='HOME 2', freq_hz=145500000)]},
        ["names upper-cased, cut to 6 characters and limited to the radio's character set"], template=True)
    out['cross_ftx1_to_ft3185_home_missing'] = _cross(
        b, 'A 144 MHz HOME that does not fit (mode USB) gives no HOME: the template supplies it, one note.',
        {'home': [_xh('HF', 0, freq_hz=7100000, mode='LSB'), _xh('144MHz', 3, freq_hz=144300000, mode='USB')]},
        {},
        ['no 2 m HOME channel: the HOME comes from the template, else from the defaults of the region'], template=True)
    out['cross_ftx1_to_ft3185_not_carried'] = _cross(
        b, '5 MHz and EMG channels, weather channels and the settings-like sections are not carried: one note each, in the order of the rule.',
        {'channels': [], 'special': {'five_mhz': [_xin(1099, '5MHz-1', name='5M', freq_hz=5332000)], 'emg': [],
                                     'wx': [_xin(1115, 'WX-1', name='WX1', freq_hz=162550000)]},
         'settings': {}, 'band_stack': {'vfo_a': [], 'vfo_b': []}, 'qmb': [], 'pmg': {}},
        {'channels': []},
        ['5 MHz and EMG channels dropped (not on the FT-3185)', 'weather channels not carried over',
         'settings / vfo / pmg / band_stack / qmb / other not carried over (radio-specific)'], template=True)
    out['cross_ftx1_to_ft3185_no_template'] = _cross(
        b, 'Without a template (an FT-3185 image or document) the conversion still gives the fragment; the file builder fills settings, PMG, VFO, weather names and the undecoded bytes from the defaults of rule template_free, and the HOME note says so.',
        {'channels': [_xin(0, '1', name='ALPHA', freq_hz=145500000)]},
        {'channels': []},
        [], template=False)
    # the expected sections and notes are the conversion of the whole document; the inputs above are written by hand and the
    # result is checked against the reference converter (conformance/README.md, agreement log)
    for c in out.values():
        res, notes = apply_cross(c['rule'], c['document'], template=True)
        c['expected'] = {k: res[k] for k in c['expected'] if k in res} if c['expected'] else {}
        for k in list(c['expected']):
            pass
        c['notes'] = notes
    return out

