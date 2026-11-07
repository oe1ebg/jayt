"""Conversion between an RT Systems document channel and a radio channel, implemented from spec/dictionary/normalisation.json.

The `.FTX1` document stores a channel the way the vendor program shows it (295-byte record: receive and transmit
frequency, offset, direction, its own mode numbers). The radio document stores the radio's own encoding (89-byte image
record). The vendor program's library converts one into the other when it reads from or writes to a radio, and the
radio document of an RT file is the document channel run through that conversion (SPEC R4, `Radio document`).

Every table and number of the rules (ARS country tables, band shifts and their clamp, direction numbers and the
mapping of directions, the derivation of tx_hz) is read from normalisation.json; this module only evaluates them.
"""
import json
import pathlib

ROOT = pathlib.Path(__file__).resolve().parents[1]


def load_rules(root=ROOT):
    doc = json.loads((root / 'spec' / 'dictionary' / 'normalisation.json').read_text(encoding='utf-8'))
    return doc, {r['key']: r['params'] for r in doc['rules']}


DOC, RULES = load_rules()

# Country tables of the automatic repeater shift: country number -> [(low Hz, high Hz, offset Hz, 'minus'/'plus')]
ARS_TABLES = {c['number']: [(e['low_hz'], e['high_hz'], e['offset_hz'], e['direction']) for e in c['ars']] for c in DOC['countries']}
COUNTRY_FALLBACK = RULES['rt_country']['fallback']
COUNTRY_LABEL = {c['number']: c.get('label', c['name']) for c in DOC['countries']}
_TX = RULES['tx_derivation']
TX_COUNTRY_WITHOUT_RECORD = _TX['country_sources']['without_record']
TX_LISTS = tuple(_TX['applies_to'])
_BANDS = RULES['rt_band_shifts']['bands']
BAND_RANGES = tuple((b['low_hz'], b['high_hz']) for b in _BANDS)
FACTORY_SHIFTS = tuple(b['factory_shift_hz'] for b in _BANDS)
_VALID_ABOVE = RULES['rt_band_shifts']['valid_above_hz']
_VALID_MAX = RULES['rt_band_shifts']['valid_max_hz']
NONE_MARKER = RULES['rt_band_shifts']['none_marker_hz']
_DIR = RULES['rt_direction']
NUMBER = _DIR['rt_numbers']
NAME_OF = {v: k for k, v in NUMBER.items()}
SIMPLEX, MINUS, PLUS, DUP_MINUS, DUP_PLUS, SPLIT, ARS = (NUMBER[k] for k in ('simplex', 'minus', 'plus', 'dup_minus', 'dup_plus', 'split', 'ars'))
TO_RADIO = _DIR['to_radio']


def ars(rx, country):
    """-> (offset Hz, 'minus'/'plus'/None) of the automatic repeater shift at `rx`."""
    for lo, hi, off, d in ARS_TABLES.get(country if country in ARS_TABLES else COUNTRY_FALLBACK):
        if lo <= rx <= hi:
            return off, d
    return 0, None


def band_offset(rx, shifts):
    """The repeater shift of the band that contains `rx` (shifts in the order of the bands), else 0."""
    for (lo, hi), shift in zip(BAND_RANGES, shifts):
        if lo <= rx <= hi:
            return shift
    return 0


def clamp_shifts(shifts):
    """A stored shift outside (valid_above, valid_max] is replaced by the factory shift of its band."""
    return tuple(v if _VALID_ABOVE < v <= _VALID_MAX else d for v, d in zip(shifts, FACTORY_SHIFTS))


def derive_tx(rx, rpt, split, tx_word, shifts, country):
    """Radio channel -> (tx Hz, offset Hz, RT direction number).

    rpt: the radio direction name ('-', 'SIMP', '+', 'ARS'); split: the split flag; tx_word: the radio's separate
    transmit frequency (used only when split is set); shifts: the band shifts to use."""
    if split:
        return tx_word, 0, SPLIT
    if rpt == 'ARS':
        off, adir = ars(rx, country)
    else:
        off, adir = band_offset(rx, shifts), None
    if off == NONE_MARKER:
        off = 0
    if rpt == '-':
        return rx - off, off, MINUS
    if rpt == 'SIMP':
        return rx, 0, SIMPLEX
    if rpt == '+':
        return rx + off, off, PLUS
    return (rx - off if adir == 'minus' else rx + off if adir == 'plus' else rx), off, ARS


def radio_direction(rx, tx, offset, rt_dir, shifts, country):
    """Document channel -> (radio direction name, split flag, tx word) by the rules of rt_direction."""
    name = NAME_OF.get(rt_dir, 'other')
    aoff, adir = ars(rx, country)
    if name == 'ars' and offset != aoff:                       # ars_degrade
        name = 'simplex' if rx == tx else 'minus' if tx < rx else 'plus'
        if name == 'simplex':
            offset = 0
    if name in ('minus', 'plus'):
        if offset == aoff and name == adir:                    # ars_promote
            name = 'ars'
        elif offset != band_offset(rx, shifts):                # split_promote
            name = 'split'
    t = TO_RADIO[name]
    return t['direction'], t['split'], (tx if t['split'] else 0)


def tx_of_entry(entry, shifts, country):
    """Entry of a radio document -> (tx_hz, tx_derived_by) by the rule tx_derivation, or None without a receive frequency.

    shifts: the four stored band shifts in Hz to use; None means the file carries none (all four stored shifts were 0):
    the factory shifts apply and the tag is `band-shift:factory`."""
    rx = entry.get('freq_hz')
    if not rx:
        return None
    tag = 'band-shift'
    if shifts is None:
        shifts, tag = FACTORY_SHIFTS, 'band-shift:factory'
    if entry.get('split'):
        return entry.get('tx_freq_hz', 0), 'split'
    rpt = entry.get('rpt')
    if rpt == 'SIMP':
        return rx, 'simplex'
    if rpt in ('-', '+'):
        off = band_offset(rx, shifts)
        if off == NONE_MARKER:
            off = 0
        return (rx - off if rpt == '-' else rx + off), tag
    off, adir = ars(rx, country)
    if not off:
        return rx, 'ambiguous'
    label = COUNTRY_LABEL.get(country, str(country))
    return (rx - off if adir == 'minus' else rx + off), 'ars:' + label


def add_tx(entry, shifts, country):
    """Copy of the entry with tx_hz and tx_derived_by (placed directly after tx_freq_hz, else last); the entry itself
    when no receive frequency is known."""
    t = tx_of_entry(entry, shifts, country)
    if t is None:
        return entry
    out = {}
    for k, v in entry.items():
        if k in ('tx_hz', 'tx_derived_by'):
            continue
        out[k] = v
        if k == 'tx_freq_hz':
            out['tx_hz'], out['tx_derived_by'] = t
    if 'tx_hz' not in out:
        out['tx_hz'], out['tx_derived_by'] = t
    return out
