#!/usr/bin/env python3
"""Generate the synthetic conformance corpus (SPEC R8; AGENTS.md "Data policy").

ADMS-19 `.FTX-1` files (this module), RT Systems `.FTX1` documents (tools/rt_fixtures.py) and the FTX-1 microSD files
(tools/sd_fixtures.py) and the FT-3185 images, RT documents and clone streams (tools/ft3185_fixtures.py). For every ADMS-19 case the tool writes under conformance/files/

    synthetic_ftx1_adms_<case>.FTX-1           the bytes
    synthetic_ftx1_adms_<case>.json            expected radio document (plain)
    synthetic_ftx1_adms_<case>.lossless.json   expected radio document (lossless: adds vendor.adms19.rebuild)
    synthetic_ftx1_adms_<case>.info.json       expected `info` facts

and conformance/MANIFEST.json = {"generator", "files": {relative path: sha256}} (sorted).

Everything here is made up: names, frequencies and comments are synthetic; the only pseudo-random data
come from a fixed-seed PRNG. Nothing is read from a real file, nothing touches the network.

Single source of truth: the 89-byte channel records, the MEM-CH INFO block, the region offsets and the
undecoded-range list are all taken from spec/dictionary/fields.json and enums.json at run time (a generic
encoder walks the dictionary). The only hand-written byte knowledge is

  * the MS-NRBF container writer (record type bytes, class names, fixed ids: facts of the container rules,
    restated in spec/ksy/ftx1_adms.ksy), whose constants live in the section "NRBF container" below;

Usage:
    uv run tools/make_fixtures.py                 write conformance/
    uv run tools/make_fixtures.py --out DIR       write DIR instead of conformance/
    uv run tools/make_fixtures.py --check [--out DIR]
        regenerate into a temporary directory and compare byte for byte with conformance/ (or DIR);
        every file in the manifest must be identical, and any file under files/, protocol/ or check/
        that the generator does not produce is an error (also under normalisation/) (a real file cannot slip in). Exit 1 on a difference.
"""
import argparse
import base64
import copy
import hashlib
import json
import os
import pathlib
import random
import re
import struct
import sys
import tempfile

import rt_convert as cv
from jsonschema import Draft202012Validator
from referencing import Registry, Resource
from referencing.jsonschema import DRAFT202012

ROOT = pathlib.Path(__file__).resolve().parents[1]
GENERATOR = 'tools/make_fixtures.py'
FORMAT = 'ftx1_adms'
IMAGE_FORMAT = 'ftx1_image'
LAYOUT = 'new'
SEED = 20261107

# Bit g of a slot bitmap is bit (g % 8) of byte (g // 8), least significant bit first.

# A made-up name or comment must not look like an amateur callsign (1-2 letters, a digit, 1-4 letters).
CALLSIGN_SHAPE = re.compile(r'(?<![A-Za-z0-9])[A-Za-z]{1,2}[0-9][A-Za-z]{1,4}(?![A-Za-z0-9])')


class GeneratorError(Exception):
    pass


# ---------------------------------------------------------------------------------------------- dictionary

class Dictionary:
    """fields.json + enums.json + version.json, indexed for the generic encoder."""

    def __init__(self, root=ROOT, layout=LAYOUT):
        self.layout = layout                  # image layout the geometry helpers answer for
        d = root / 'spec' / 'dictionary'
        self.fields_doc = json.loads((d / 'fields.json').read_text(encoding='utf-8'))
        self.enums_doc = json.loads((d / 'enums.json').read_text(encoding='utf-8'))
        self.spec_version = json.loads((d / 'version.json').read_text(encoding='utf-8'))['spec_version']
        self.menu_doc = json.loads((d / 'menu_ftx1.json').read_text(encoding='utf-8'))
        self.schema_dir = root / 'spec' / 'schema'
        self.records = {r['key']: r for r in self.fields_doc['records']}
        self.regions = {r['key']: r for r in self.fields_doc['regions']}
        self.formats = {f['key']: f for f in self.fields_doc['formats']}
        self.fields = {}
        for f in self.fields_doc['fields']:
            if f.get('derived'):
                continue  # a computed view of bytes another field encodes (e.g. a Kaitai value instance)
            self.fields.setdefault(f['record'], []).append(f)
        for fl in self.fields.values():
            fl.sort(key=lambda f: (f['offset'], int(f.get('mask', '0xFF'), 16) * -1))
        self.enum_by_name, self.enum_by_value = {}, {}
        for e in self.enums_doc['enums']:
            self.enum_by_name[e['key']] = {v['name']: v['value'] for v in e['values']}
            self.enum_by_value[e['key']] = {v['value']: v['name'] for v in e['values']}

    # layout geometry -------------------------------------------------------------------------------------
    def image_size(self):
        lay = [x for x in self.formats[IMAGE_FORMAT]['layouts'] if x['name'] == self.layout][0]
        return lay['size']

    def region(self, key):
        return self.regions[key]

    def categories(self):
        """[(name, offset, count, first_slot)] of the memory channel categories in slot order."""
        parent = 'ftx1_image.mem_ch_' + self.layout
        subs = [r for r in self.regions.values() if r.get('parent') == parent]
        subs.sort(key=lambda r: r['offset'])
        out, first = [], 0
        for r in subs:
            count = r.get('count', 1)
            out.append((r['key'].rsplit('.', 1)[1], r['offset'], count, first))
            first += count
        return out

    def undecoded_regions(self):
        """Top-level image regions of the layout that the ADMS-19 document keeps undecoded, in image order: regions
        of kind unknown/zero, and regions that are decoded elsewhere but listed raw_in for this container format."""
        regs = [r for r in self.regions.values()
                if r['format'] == IMAGE_FORMAT and self.layout in r['layouts'] and 'parent' not in r
                and (r['kind'] in ('unknown', 'zero') or FORMAT in r.get('raw_in', []))]
        regs.sort(key=lambda r: r['offset'])
        return regs

    # record helpers --------------------------------------------------------------------------------------
    def decoded_mask(self, record_key):
        """Per byte of the record: mask of the bits covered by decoded fields (sub-records included)."""
        size = self.records[record_key]['size']
        mask = [0] * size

        def walk(rk, base):
            for f in self.fields[rk]:
                if f['type'] == 'record':
                    walk(f['element'], base + f['offset'])
                elif f['kind'] == 'decoded':
                    if 'mask' in f:
                        mask[base + f['offset']] |= int(f['mask'], 16)
                    else:
                        for i in range(f['size']):
                            mask[base + f['offset'] + i] = 0xFF
        walk(record_key, 0)
        return mask

    def unknown_mask(self, record_key):
        """Bits of the record that are not covered by a decoded field (the residual bits)."""
        return [(~m) & 0xFF for m in self.decoded_mask(record_key)]

    def doc_keys(self, record_key):
        out = []

        def walk(rk):
            for f in self.fields[rk]:
                if f['type'] == 'record':
                    walk(f['element'])
                elif f['kind'] == 'decoded' and 'doc_key' in f:
                    out.append(f['doc_key'])
        walk(record_key)
        return out


# ------------------------------------------------------------------------------------- generic field encoder

def lookup(doc, dotted):
    cur = doc
    for part in dotted.split('.'):
        if not isinstance(cur, dict) or part not in cur:
            raise GeneratorError('document has no key %r (of %r)' % (part, dotted))
        cur = cur[part]
    return cur


def leaf_paths(doc, prefix=''):
    out = []
    for k, v in doc.items():
        p = prefix + k
        if isinstance(v, dict):
            out.extend(leaf_paths(v, p + '.'))
        else:
            out.append(p)
    return out


def shift_of(mask):
    return (mask & -mask).bit_length() - 1


def to_raw(dd, f, value):
    """Document value -> raw integer (enum names, scale)."""
    if 'enum' in f and isinstance(value, str):
        try:
            return dd.enum_by_name[f['enum']][value]
        except KeyError:
            raise GeneratorError('%s: %r is not in enum %s' % (f['key'], value, f['enum']))
    if f['type'] == 'flag':
        return 1 if value else 0
    if isinstance(value, bool) or not isinstance(value, int):
        raise GeneratorError('%s: expected an integer, got %r' % (f['key'], value))
    scale = f.get('scale', 1)
    if value % scale:
        raise GeneratorError('%s: %d is not a multiple of %d' % (f['key'], value, scale))
    return value // scale


def put_field(dd, buf, base, f, value):
    off = base + f['offset']
    t = f['type']
    if t == 'utf16be':
        text = value
        if len(text) > f['chars']:
            raise GeneratorError('%s: name %r longer than %d characters' % (f['key'], text, f['chars']))
        pad = chr(int(f['padding'][2:], 16))
        raw = (text + pad * (f['chars'] - len(text))).encode('utf-16-be')
        if len(raw) != f['size']:
            raise GeneratorError('%s: %r does not fit %d bytes in UTF-16BE' % (f['key'], text, f['size']))
        buf[off:off + f['size']] = raw
        return
    raw = to_raw(dd, f, value)
    if t in ('flag', 'bits'):
        mask = int(f['mask'], 16)
        sh = shift_of(mask)
        if raw < 0 or (raw << sh) & ~mask:
            raise GeneratorError('%s: value %r does not fit mask %s' % (f['key'], value, f['mask']))
        buf[off] |= (raw << sh) & mask
        return
    fmt = {'u8': '>B', 's8': '>b', 'u16be': '>H', 's16be': '>h', 'u32be': '>I'}.get(t)
    if fmt is None:
        raise GeneratorError('%s: unsupported field type %s' % (f['key'], t))
    try:
        buf[off:off + f['size']] = struct.pack(fmt, raw)
    except struct.error:
        raise GeneratorError('%s: value %r out of range for %s' % (f['key'], value, t))


def encode_record(dd, record_key, doc, residual_hex=None):
    """Encode a record document into bytes by walking the dictionary (sub-records included)."""
    size = dd.records[record_key]['size']
    buf = bytearray(size)
    used = []

    def walk(rk, base):
        for f in dd.fields[rk]:
            if f['type'] == 'record':
                walk(f['element'], base + f['offset'])
            elif f['kind'] == 'decoded':
                if 'doc_key' not in f:
                    raise GeneratorError('%s: decoded field without doc_key' % f['key'])
                put_field(dd, buf, base, f, lookup(doc, f['doc_key']))
                used.append(f['doc_key'])
    walk(record_key, 0)
    given = sorted(leaf_paths(doc))
    if given != sorted(used):
        raise GeneratorError('record document keys differ from the dictionary: extra %s, missing %s' % (
            sorted(set(given) - set(used)), sorted(set(used) - set(given))))
    if residual_hex:
        res = bytes.fromhex(residual_hex)
        if len(res) != size:
            raise GeneratorError('unknown_hex must be %d bytes' % size)
        um = dd.unknown_mask(record_key)
        for i, b in enumerate(res):
            if b & ~um[i] & 0xFF:
                raise GeneratorError('unknown_hex byte %d sets bits of decoded fields' % i)
            buf[i] |= b
    return bytes(buf)


def set_bits(buf, off, slots, bit_order):
    if bit_order != 'lsb0':
        raise GeneratorError('unsupported bitmap bit_order %r' % bit_order)
    for g in slots:
        buf[off + g // 8] |= 1 << (g % 8)


def encode_mem_ch_info(dd, doc):
    """doc: {memory_info:{...}, used:[slots], scan_skip:[...], mgrp:[...], vendor:{adms19:{mem_ch_info:{derived_bits}}}}"""
    rk = 'ftx1.mem_ch_info'
    buf = bytearray(dd.records[rk]['size'])
    for f in dd.fields[rk]:
        key = f['doc_key']
        if f['type'] == 'u16be':
            struct.pack_into('>H', buf, f['offset'], lookup(doc, key))
        elif f['type'] == 'bitmap':
            set_bits(buf, f['offset'], lookup(doc, key), f.get('bit_order'))
        else:
            raise GeneratorError('%s: unsupported type %s' % (f['key'], f['type']))
    return bytes(buf)


def image_band_shifts(dd, image):
    """The four stored RPT SHIFT settings of a radio image in Hz (28, 50, 144, 430 MHz), in the order of the bands of the
    rule rt_band_shifts: the cells of the menu items, stored value times the item's `mul` (or `unit_scale`) kHz."""
    items = {it['key']: it for it in dd.menu_doc['items']}
    out = []
    for band in cv.RULES['rt_band_shifts']['bands']:
        it = items[band['menu_item']]
        st = it['storage']['image']
        raw = int.from_bytes(b''.join(bytes(image[c['offset']:c['offset'] + c['size']]) for c in st['cells']), 'big')
        kilohertz = raw * (st.get('transform', {}).get('mul') or it['value'].get('unit_scale', 1))
        out.append(kilohertz * 1000)
    return out


# ---------------------------------------------------------------------------------------------- case data

def default_record():
    """A complete channel document (everything the record decodes) with plain made-up defaults."""
    def grp(width, shift, agc, with_apf=False, with_bkin=True, with_width=True):
        g = {'notch': False, 'cont': False}
        if with_apf:
            g['apf'] = False
        g['agc'] = agc
        if with_bkin:
            g['bkin'] = False
        g['dnf'] = False
        g['cont_hz'] = 1500
        g['notch_hz'] = 1500
        if with_width:
            g['width_hz'] = width
            g['shift_hz'] = shift
        return g
    return {
        'name': '', 'freq_hz': 145500000, 'tx_freq_hz': 0,
        'mode': 'FM', 'ipo': 'IPO', 'att': False, 'sdx': False, 'tuner': False, 'ant': False, 'tag': False,
        'rpt': 'SIMP', 'rpt_freq_raw': 0, 'split': False, 'tone': 'OFF', 'ctcss_hz': '100.0', 'dcs': '023',
        'dg_id_rx': 0, 'dg_id_tx': 0, 'dnr': 0, 'nb': 0, 'clar_raw': 0,
        'narrow': {'ssb': False, 'cw': False, 'rtty': False, 'data': False, 'digi': False},
        'modes': {
            'SSB': grp(2400, 0, 'AUTO'),
            'CW': grp(500, 0, 'FAST', with_apf=True),
            'RTTY': grp(500, 0, 'FAST', with_bkin=False),
            'DATA': grp(3000, 0, 'FAST', with_bkin=False),
            'AM': grp(0, 0, 'AUTO', with_width=False),
            'FM': {'agc': 'FAST', 'bkin': False},
        },
    }


HOME_DEFAULTS = [(7100000, 'LSB'), (50500000, 'USB'), (118000000, 'AM'), (145500000, 'FM'), (433500000, 'FM')]


def apply_overrides(rec, overrides):
    """Overrides use '__' for nesting: narrow__ssb=True, modes__SSB__agc='FAST'."""
    for k, v in overrides.items():
        cur = rec
        parts = k.split('__')
        for p in parts[:-1]:
            cur = cur[p]
        if parts[-1] not in cur:
            raise GeneratorError('unknown record key %r' % k)
        cur[parts[-1]] = v
    return rec


class Case:
    def __init__(self, name, dict_version=3):
        self.name = name
        self.dict_version = dict_version
        self.slots = {}          # slot -> {'scan_skip', 'mgrp', 'rec', 'unknown_hex'}
        self.stale = {}          # unused slot -> record document (content stays in the image, used bit clear)
        self.home = []
        for i, (freq, mode) in enumerate(HOME_DEFAULTS):
            self.home.append({'rec': apply_overrides(default_record(), {'freq_hz': freq, 'mode': mode}),
                              'unknown_hex': None})
        self.memory_info = {'vfo_l_ch_no': 0, 'vfo_r_ch_no': 0}
        self.comments = {'MEM-CH': {}, 'HOME': {}}
        self.extra_bits = {}     # 'used' / 'scan_skip' / 'mgrp' -> slots no listed channel owns (unlisted slots, padding bits 1125-1127)
        self.patches = []        # (image offset, bytes) written last: bytes of an undecoded block
        self.country = cv.TX_COUNTRY_WITHOUT_RECORD   # RadioCountry named on export; only the ARS tags of tx_derived_by show it

    def ch(self, slot, name, freq, scan_skip=False, mgrp=False, unknown_hex=None, **overrides):
        if slot in self.slots:
            raise GeneratorError('slot %d used twice' % slot)
        rec = apply_overrides(default_record(), dict(name=name, freq_hz=freq, **overrides))
        self.slots[slot] = {'scan_skip': scan_skip, 'mgrp': mgrp, 'rec': rec, 'unknown_hex': unknown_hex}
        return rec


def case_empty():
    return Case('empty')


def case_basic():
    c = Case('basic')
    c.ch(0, 'ALPHA', 145500000, mgrp=True, tone='ENC', ctcss_hz='100.0')
    c.ch(1, 'BRAVO 2', 433500000, scan_skip=True, rpt='-', tone='TSQ', ctcss_hz='88.5')
    c.ch(9, 'TEST', 7100000, mode='LSB')
    c.ch(999, 'PMS LOW', 144000000)
    c.ch(1000, 'PMS HIGH', 146000000)
    c.ch(1114, 'EMG', 5167500)
    for k in range(10):
        c.ch(1115 + k, 'WX %d' % (k + 1), 162400000 + 25000 * k, mode='FM-N')
    c.memory_info = {'vfo_l_ch_no': 5, 'vfo_r_ch_no': 9}
    return c


def case_categories():
    c = Case('categories')
    for i, slot in enumerate([0, 998, 999, 1000, 1097, 1098, 1099, 1113, 1114, 1115, 1124]):
        c.ch(slot, 'CAT %d' % slot, 7000000 + 1000000 * i)
    return c


def case_values():
    dd = Dictionary()
    c = Case('values')
    slot = [0]

    def add(name, freq, **ov):
        c.ch(slot[0], name, freq, **ov)
        slot[0] += 1

    # every operating mode value
    for i, (mode, code) in enumerate(dd.enum_by_name['ftx1.mode'].items()):
        add('MODE %d' % code, 7000000 + 2500000 * i, mode=mode)
    # every tone mode
    for t in dd.enum_by_name['ftx1.sql_type']:
        add('T ' + t, 145000000, tone=t, ctcss_hz='88.5', dcs='023')
    # CTCSS and DCS first/last
    ct = list(dd.enum_by_name['ftx1.ctcss'])
    dc = list(dd.enum_by_name['ftx1.dcs'])
    add('CTCSS FIRST', 145100000, tone='TSQ', ctcss_hz=ct[0])
    add('CTCSS LAST', 145150000, tone='TSQ', ctcss_hz=ct[-1])
    add('DCS FIRST', 145200000, tone='DCS', dcs=dc[0])
    add('DCS LAST', 145250000, tone='DCS', dcs=dc[-1])
    # every AGC value in every mode group
    for a in dd.enum_by_name['ftx1.agc']:
        add('AGC ' + a, 14000000, modes__SSB__agc=a, modes__CW__agc=a, modes__RTTY__agc=a,
            modes__DATA__agc=a, modes__AM__agc=a, modes__FM__agc=a)
    # every narrow bit
    for k in ('ssb', 'cw', 'rtty', 'data', 'digi'):
        add('NAR ' + k.upper(), 14100000, **{'narrow__' + k: True})
    # every IPO value
    for v in dd.enum_by_name['ftx1.ipo']:
        add('IPO ' + v, 14200000, ipo=v)
    add('ALL FLAGS', 14250000, att=True, sdx=True, tuner=True, ant=True, tag=True)
    # every repeater direction
    for d in dd.enum_by_name['ftx1.rpt_dir']:
        add('RPT ' + d, 438500000, rpt=d, tone='ENC' if d != 'SIMP' else 'OFF')
    add('SPLIT', 145500000, split=True, tx_freq_hz=147500000)
    add('ARS SPLIT', 433000000, rpt='ARS', split=True, tx_freq_hz=438000000)
    # shifts, widths, contour and notch positions, levels
    add('SHIFT NEG', 7100000, modes__SSB__shift_hz=-1200, modes__CW__shift_hz=-400,
        modes__RTTY__shift_hz=-200, modes__DATA__shift_hz=-1200)
    add('SHIFT POS', 7100000, modes__SSB__shift_hz=1200, modes__CW__shift_hz=400,
        modes__RTTY__shift_hz=200, modes__DATA__shift_hz=1200)
    add('WIDTH MIN', 7100000, modes__SSB__width_hz=300, modes__CW__width_hz=50,
        modes__RTTY__width_hz=250, modes__DATA__width_hz=300)
    add('WIDTH MAX', 7100000, modes__SSB__width_hz=4000, modes__CW__width_hz=4000,
        modes__RTTY__width_hz=4000, modes__DATA__width_hz=4000)
    for label, hz in (('MIN', 10), ('MAX', 3200)):
        ov = {}
        for g in ('SSB', 'CW', 'RTTY', 'DATA', 'AM'):
            ov['modes__%s__cont' % g] = True
            ov['modes__%s__notch' % g] = True
            ov['modes__%s__cont_hz' % g] = hz
            ov['modes__%s__notch_hz' % g] = hz
        add('CONT ' + label, 7150000, **ov)
    add('DNR NB 10', 7160000, dnr=10, nb=10)
    add('DGID 0/99', 145300000, dg_id_rx=0, dg_id_tx=99)
    add('DGID 99/0', 145310000, dg_id_rx=99, dg_id_tx=0)
    # names
    add('ABCDEFGHIJKL', 7170000)
    add('ÄÖÜß°', 7180000)
    add('Ω', 7190000)
    add('', 7195000)
    add('RAW WORDS', 7196000, clar_raw=1234, rpt_freq_raw=12345)
    return c


def case_unknown_bits():
    dd = Dictionary()
    c = Case('unknown_bits')
    um = dd.unknown_mask('ftx1.channel_record')
    every = bytes(um).hex()                       # all unnamed bits of the record set
    lone = bytearray(len(um))                     # a single unnamed bit, the last one
    last = max(i for i, m in enumerate(um) if m)
    lone[last] = um[last] & -um[last]
    c.ch(0, 'UNK ALL', 145500000, unknown_hex=every)
    c.ch(1, 'UNK ONE', 433500000, unknown_hex=bytes(lone).hex())
    c.ch(2, 'PLAIN', 7100000, mode='LSB')
    # an unused slot that keeps stale content (the used bit stays clear)
    c.stale[7] = apply_overrides(default_record(), {'name': 'STALE', 'freq_hz': 145600000})
    return c


def case_extra_bits():
    """Bits of the used, scan-skip and mgrp bitmaps that no listed channel carries (the document's mem_ch_info.extra_bits)."""
    c = Case('extra_bits')
    c.ch(0, 'LISTED', 145500000, scan_skip=True, mgrp=True)
    c.ch(1, 'PLAIN', 7100000, mode='LSB')
    c.stale[7] = apply_overrides(default_record(), {'name': 'STALE', 'freq_hz': 145600000})
    c.extra_bits = {'scan_skip': [7, 30, 1127], 'mgrp': [31, 1125], 'used': [1125, 1126]}
    return c


def case_country_uk():
    """Exported with RadioCountry 3 (UK): the ARS tag and offset follow that table; the document does not record the country."""
    c = Case('country_uk')
    c.country = 3
    c.ch(0, 'ARS UK', 433100000, rpt='ARS')
    c.ch(1, 'ARS UK UP', 434700000, rpt='ARS')
    c.ch(2, 'ARS EU ONLY', 145700000, rpt='ARS')
    c.ch(3, 'MINUS', 145500000, rpt='-')
    return c


def case_band_shifts():
    """RPT SHIFT settings present in the image (an undecoded block of an ADMS-19 file): tx_hz uses them, not the factory shifts."""
    c = Case('band_shifts')
    c.ch(0, 'DOWN 2M', 145500000, rpt='-', tone='ENC', ctcss_hz='100.0')
    c.ch(1, 'UP 70CM', 433500000, rpt='+')
    c.ch(2, 'DOWN 10M', 29650000, rpt='-')
    c.ch(3, 'UP 6M', 51000000, rpt='+')
    c.ch(4, 'OUT OF BAND', 20000000, rpt='-')
    c.ch(5, 'SPLIT', 145500000, split=True, tx_freq_hz=147500000)
    # 28 MHz: 5 x 10 kHz (u8), 50 MHz: 40 x 10 kHz, 144 MHz: 16 x 50 kHz, 430 MHz: 100 x 50 kHz (u16 big endian)
    c.patches.append((13684, bytes([5, 0, 40, 0, 16, 0, 100])))
    return c


def case_comments():
    c = Case('comments', dict_version=5)
    c.ch(0, 'ALPHA', 145500000)
    c.ch(1, 'BRAVO 2', 433500000)
    c.ch(2, 'UMLAUT', 7100000, mode='LSB')
    c.ch(3, 'LONG', 7150000, mode='LSB')
    c.ch(4, 'TWIN A', 145600000)
    c.ch(5, 'TWIN B', 145700000)
    c.ch(999, 'PMS LOW', 144000000)
    c.comments['MEM-CH'] = {
        1: '0123456789' * 10,                          # 100 characters
        2: 'äöü€',                                     # UTF-8 multi-byte
        3: ('LONG COMMENT ' * 12).rstrip(),            # more than 128 bytes: two-byte length prefix
        4: 'TEST NOTE',                                # the same text twice: each is written in full
        5: 'TEST NOTE',
        999: 'PMS NOTE',
    }
    c.comments['HOME'] = {2: 'HOME NOTE'}
    return c


CASES = [case_empty, case_basic, case_categories, case_values, case_unknown_bits, case_comments, case_extra_bits,
         case_band_shifts, case_country_uk]


# --------------------------------------------------------------------------------------------- NRBF container
# Constants of the MS-NRBF writer below: record type bytes, class and library names, fixed object ids.
# They restate the container rules documented in spec/ksy/ftx1_adms.ksy and the dictionary regions
# ftx1_adms.*; they are not byte offsets of the radio image.

MODEL_CODE = 'AH084M'
LIBRARY = 'ADMS19, Version=1.0.1.0, Culture=neutral, PublicKeyToken=null'
ROOT_CLASS = 'ADMS19.FObject'
ASM = 'mscorlib, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089'
STR_T = '[System.String, %s]' % ASM
ENUM_T = 'System.Collections.Generic.IEnumerable`1[%s]' % STR_T
DICT_CLASS = 'System.Collections.Generic.Dictionary`2[%s,[%s, %s]]' % (STR_T, ENUM_T, ASM)
PAIR_CLASS = 'System.Collections.Generic.KeyValuePair`2[%s,[%s, %s]]' % (STR_T, ENUM_T, ASM)
COMPARER_CLASS = 'System.Collections.Generic.GenericEqualityComparer`1[%s]' % STR_T
HASH_SIZE = 3
KEYS = ('MEM-CH', 'HOME')
HOME_ITEMS = 5

(R_HEADER, R_CLASS_WITH_ID, R_SYS_CLASS_TYPES, R_CLASS_TYPES, R_STRING, R_ARRAY, R_REF, R_NULL,
 R_END, R_LIBRARY, R_NULL256, R_NULL_MULTI, R_PRIM_ARRAY, R_STR_ARRAY) = (0, 1, 4, 5, 6, 7, 9, 10, 11, 12, 13, 14, 15, 17)


def s4(v):
    return struct.pack('<i', v)


def varint7(n):
    out = bytearray()
    while True:
        b, n = n & 0x7F, n >> 7
        if n:
            out.append(b | 0x80)
        else:
            out.append(b)
            return bytes(out)


def nstr(s):
    b = s.encode('utf-8')
    return varint7(len(b)) + b


def nrbf_prefix(image_len):
    """Stream header, library, FObject class, member values and byte-array header: 541 bytes."""
    out = bytearray()
    out += bytes([R_HEADER]) + s4(1) + s4(-1) + s4(1) + s4(0)
    out += bytes([R_LIBRARY]) + s4(2) + nstr(LIBRARY)
    out += bytes([R_CLASS_TYPES]) + s4(1) + nstr(ROOT_CLASS) + s4(4)
    for n in ('buffer', 'modelCode', 'memoryUsage', 'comments'):
        out += nstr(n)
    out += bytes([7, 1, 0, 3])                                   # primitive array, string, primitive, system class
    out += bytes([2]) + bytes([15]) + nstr(DICT_CLASS)           # byte; uint32; the Dictionary type name
    out += s4(2)                                                 # library id
    out += bytes([R_REF]) + s4(3)
    out += bytes([R_STRING]) + s4(4) + nstr(MODEL_CODE)
    out += struct.pack('<I', image_len)                          # memoryUsage
    out += bytes([R_REF]) + s4(5)
    out += bytes([R_PRIM_ARRAY]) + s4(3) + s4(image_len) + bytes([2])
    return bytes(out)


def nrbf_trailer(version, comments):
    """Comments dictionary graph and MessageEnd. comments = {'MEM-CH': [item...], 'HOME': [item...]},
    an item is a str (comment text, '' = empty) or None (null)."""
    out = bytearray()
    out += bytes([R_SYS_CLASS_TYPES]) + s4(5) + nstr(DICT_CLASS) + s4(4)
    for n in ('Version', 'Comparer', 'HashSize', 'KeyValuePairs'):
        out += nstr(n)
    out += bytes([0, 3, 0, 3])
    out += bytes([8]) + nstr(COMPARER_CLASS) + bytes([8]) + nstr(PAIR_CLASS + '[]')
    out += s4(version) + bytes([R_REF]) + s4(6) + s4(HASH_SIZE) + bytes([R_REF]) + s4(7)
    out += bytes([R_SYS_CLASS_TYPES]) + s4(6) + nstr(COMPARER_CLASS) + s4(0)
    out += bytes([R_ARRAY]) + s4(7) + bytes([0]) + s4(1) + s4(len(KEYS)) + bytes([3]) + nstr(PAIR_CLASS)
    out += bytes([R_SYS_CLASS_TYPES]) + s4(-8) + nstr(PAIR_CLASS) + s4(2) + nstr('key') + nstr('value')
    out += bytes([1, 3]) + nstr('System.String[]')
    out += bytes([R_STRING]) + s4(9) + nstr(KEYS[0]) + bytes([R_REF]) + s4(10)
    out += bytes([R_CLASS_WITH_ID]) + s4(-11) + s4(-8)
    out += bytes([R_STRING]) + s4(12) + nstr(KEYS[1]) + bytes([R_REF]) + s4(13)
    state = {'next': 14, 'empty': None}

    def string_record(text):
        rid = state['next']
        state['next'] += 1
        out.extend(bytes([R_STRING]) + s4(rid) + nstr(text))
        return rid

    for array_id, key in ((10, KEYS[0]), (13, KEYS[1])):
        items = comments[key]
        out += bytes([R_STR_ARRAY]) + s4(array_id) + s4(len(items))
        i = 0
        while i < len(items):
            it = items[i]
            if it is None:
                j = i
                while j < len(items) and items[j] is None:
                    j += 1
                n = j - i
                if n <= 2:
                    out += bytes([R_NULL]) * n
                elif n <= 255:
                    out += bytes([R_NULL256, n])
                else:
                    out += bytes([R_NULL_MULTI]) + s4(n)
                i = j
                continue
            if it == '':
                if state['empty'] is None:
                    state['empty'] = string_record('')
                else:
                    out += bytes([R_REF]) + s4(state['empty'])
            else:
                string_record(it)
            i += 1
    out += bytes([R_END])
    return bytes(out)


# --------------------------------------------------------------------------------------------- building

def slot_label(cat, idx):
    if cat == 'normal':
        return str(idx + 1)
    if cat == 'pms':
        return '%s%d' % ('LU'[idx % 2], idx // 2 + 1)
    return {'five_mhz': '5MHz-%d', 'emg': 'EMG-%d', 'wx': 'WX-%d'}[cat] % (idx + 1)


MAG_CLASSES = (('mag_hf', 100000, 29999999), ('mag_50', 50000000, 54000000), ('mag_air', 108000000, 137000000),
               ('mag_vhf', 144000000, 148000000), ('mag_uhf', 430000000, 450000000))
BITMAP_BITS = 1128
MAG_ALL_RANGE = (100000, 470000000)   # "valid frequency": inside the receive coverage


def derived_bits(used_freqs):
    """MagAll for every used slot with a valid frequency, plus the class bitmap its frequency belongs to.
    These are vendor data exported as slot lists; no rule is claimed (reserved bitmaps stay empty)."""
    bits = {k: [] for k in ('mag_all', 'mag_hf', 'mag_50', 'mag_air', 'mag_vhf', 'mag_uhf', 'mag_mgrp',
                            'reserved00', 'reserved01', 'reserved02', 'reserved03', 'reserved04')}
    for slot in sorted(used_freqs):
        f = used_freqs[slot]
        if MAG_ALL_RANGE[0] <= f <= MAG_ALL_RANGE[1]:
            bits['mag_all'].append(slot)
            for key, lo, hi in MAG_CLASSES:
                if lo <= f <= hi:
                    bits[key].append(slot)
                    break
    return bits


def build_image(dd, case):
    size = dd.image_size()
    image = bytearray(size)
    cats = dd.categories()
    total = sum(c[2] for c in cats)
    rec_size = dd.records['ftx1.channel_record']['size']

    def slot_offset(slot):
        for name, off, count, first in cats:
            if first <= slot < first + count:
                return off + (slot - first) * rec_size
        raise GeneratorError('slot %d out of range' % slot)

    for slot in range(total):
        o = slot_offset(slot)
        if slot in case.slots:
            s = case.slots[slot]
            image[o:o + rec_size] = encode_record(dd, 'ftx1.channel_record', s['rec'], s['unknown_hex'])
        elif slot in case.stale:
            image[o:o + rec_size] = encode_record(dd, 'ftx1.channel_record', case.stale[slot])
        else:
            image[o:o + rec_size] = b'\xff' * rec_size
    home = dd.region('ftx1_image.home')
    for i, h in enumerate(case.home):
        o = home['offset'] + i * rec_size
        image[o:o + rec_size] = encode_record(dd, 'ftx1.channel_record', h['rec'], h['unknown_hex'])
    used_freqs = {s: v['rec']['freq_hz'] for s, v in case.slots.items()}
    for key, extra in case.extra_bits.items():
        for s in extra:
            if not (s >= total if key == 'used' else s not in case.slots):
                raise GeneratorError('extra_bits %s: slot %d is owned by a listed channel' % (key, s))
            if s >= BITMAP_BITS:
                raise GeneratorError('extra_bits %s: slot %d is beyond the bitmap' % (key, s))
    info_doc = {
        'memory_info': case.memory_info,
        'used': sorted(list(case.slots) + case.extra_bits.get('used', [])),
        'scan_skip': sorted([s for s, v in case.slots.items() if v['scan_skip']] + case.extra_bits.get('scan_skip', [])),
        'mgrp': sorted([s for s, v in case.slots.items() if v['mgrp']] + case.extra_bits.get('mgrp', [])),
        'vendor': {'adms19': {'mem_ch_info': {'derived_bits': derived_bits(used_freqs)}}},
    }
    mi = dd.region('ftx1_image.mem_ch_info')
    image[mi['offset']:mi['offset'] + mi['size']] = encode_mem_ch_info(dd, info_doc)
    for off, chunk in case.patches:
        image[off:off + len(chunk)] = chunk
    return bytes(image), info_doc['vendor']['adms19']['mem_ch_info']['derived_bits'], cats, total


def comment_items(case, total, null_from):
    mem = []
    for i in range(total):
        mem.append(None if i >= null_from else case.comments['MEM-CH'].get(i, ''))
    home = [case.comments['HOME'].get(i, '') for i in range(HOME_ITEMS)]
    return {'MEM-CH': mem, 'HOME': home}


def segment(buf, start, end, min_zero=cv.RULES['rt_undecoded_listing']['min_zero_run']):
    """Split buf[start:end] into (offset, length, is_zero) pieces by the rule rt_undecoded_listing: zero runs of at least
    min_zero bytes are zero pieces, a range that is zero all through is one zero piece."""
    if end <= start:
        return []
    if not any(buf[start:end]):
        return [(start, end - start, True)]
    runs, i = [], start
    while i < end:
        if buf[i] == 0:
            j = i
            while j < end and buf[j] == 0:
                j += 1
            if j - i >= min_zero:
                runs.append((i, j))
            i = j
        else:
            i += 1
    out, pos = [], start
    for a, b in runs:
        if a > pos:
            out.append((pos, a - pos, False))
        out.append((a, b - a, True))
        pos = b
    if pos < end:
        out.append((pos, end - pos, False))
    return out


def sha256(b):
    return hashlib.sha256(b).hexdigest()


def check_text(where, text):
    if CALLSIGN_SHAPE.search(text):
        raise GeneratorError('%s: %r looks like a callsign' % (where, text))


def entry_doc(head, s):
    doc = dict(head)
    doc.update(copy.deepcopy(s['rec']))
    if s['unknown_hex'] and any(bytes.fromhex(s['unknown_hex'])):
        doc['unknown_hex'] = s['unknown_hex']
    return doc


def build_case(dd, case):
    """Returns (file bytes, plain doc, lossless doc, info)."""
    for slot, s in case.slots.items():
        check_text('slot %d name' % slot, s['rec']['name'])
    for key, d in case.comments.items():
        for idx, text in d.items():
            check_text('comment %s[%d]' % (key, idx), text)
    image, bits, cats, total = build_image(dd, case)
    cat_by_name = {c[0]: c for c in cats}
    null_from = cat_by_name['five_mhz'][3]            # the 5 MHz, EMG and WX slots are null comment items
    items = comment_items(case, total, null_from)
    prefix = nrbf_prefix(len(image))
    trailer = nrbf_trailer(case.dict_version, items)
    data = prefix + image + trailer

    sections = {'normal': [], 'pms': [], 'five_mhz': [], 'emg': [], 'wx': []}
    for slot in sorted(case.slots):
        for name, off, count, first in cats:
            if first <= slot < first + count:
                head = {'slot': slot, 'number': slot_label(name, slot - first), 'used': True,
                        'scan_skip': case.slots[slot]['scan_skip'], 'mgrp': case.slots[slot]['mgrp']}
                sections[name].append(entry_doc(head, case.slots[slot]))
    home_bands = dd.enum_by_value['ftx1.home_band']
    home = [entry_doc({'band': home_bands[i], 'index': i}, h) for i, h in enumerate(case.home)]

    # unused slots: runs of consecutive slots with identical 89-byte content
    rec_size = dd.records['ftx1.channel_record']['size']
    contents = {}
    for name, off, count, first in cats:
        for k in range(count):
            contents[first + k] = image[off + k * rec_size: off + (k + 1) * rec_size]
    runs = []
    for slot in range(total):
        if slot in case.slots:
            continue
        rec = contents[slot]
        if runs and runs[-1]['first_slot'] + runs[-1]['count'] == slot and runs[-1]['record_hex'] == rec.hex():
            runs[-1]['count'] += 1
        else:
            runs.append({'first_slot': slot, 'count': 1, 'record_hex': rec.hex()})

    def text_map(d):
        return {str(k): d[k] for k in sorted(d)}
    nulls = total - null_from
    comments = {
        'MEM-CH': {'length': total, 'null_runs': [[null_from, nulls]] if nulls else [],
                   'text': text_map(case.comments['MEM-CH'])},
        'HOME': {'length': HOME_ITEMS, 'null_runs': [], 'text': text_map(case.comments['HOME'])},
    }
    unknown = []
    for r in dd.undecoded_regions():
        name = r['key'].split('.', 1)[1]
        if name.endswith('_' + LAYOUT):
            name = name[:-len(LAYOUT) - 1]
        for off, length, is_zero in segment(image, r['offset'], r['offset'] + r['size']):
            chunk = image[off:off + length]
            e = {'name': name.replace('_', '-'), 'offset': off, 'length': length}
            if is_zero:
                e['zero'] = True
                e['sha256'] = sha256(chunk)
            else:
                e['unknown_hex'] = chunk.hex()
            unknown.append(e)

    mem_ch_info = {'derived_bits': bits}
    extra = {k: sorted(case.extra_bits[k]) for k in ('used', 'scan_skip', 'mgrp') if case.extra_bits.get(k)}
    if extra:
        mem_ch_info['extra_bits'] = extra
    # tx_hz / tx_derived_by (rule tx_derivation): the shifts stored in the image, the factory shifts when all four are 0
    stored = image_band_shifts(dd, image)
    shifts = tuple(stored) if any(stored) else None
    for name in ('normal', 'pms', 'five_mhz', 'emg'):
        sections[name] = [cv.add_tx(e, shifts, case.country) for e in sections[name]]
    home = [cv.add_tx(e, shifts, case.country) for e in home]

    plain = {
        'radio': 'FTX-1', 'model_code': MODEL_CODE, 'layout': LAYOUT,
        'source': {'format': FORMAT, 'file': {'size': len(data), 'sha256': sha256(data)}},
        'channels': sections['normal'], 'pms': sections['pms'],
        'special': {'five_mhz': sections['five_mhz'], 'emg': sections['emg'], 'wx': sections['wx']},
        'home': home,
        'memory_info': dict(case.memory_info),
        'vendor': {'adms19': {
            'container': {
                'kind': 'NRBF (.NET BinaryFormatter)',
                'stream': {'root_id': 1, 'header_id': -1, 'major': 1, 'minor': 0},
                'library': LIBRARY, 'root_class': ROOT_CLASS, 'memory_usage': len(image),
                'comments_dictionary': {'version': case.dict_version, 'hash_size': HASH_SIZE},
                'image_offset': len(prefix), 'image_length': len(image)},
            'comments': comments,
            'mem_ch_info': mem_ch_info,
            'unused_slot_records': runs,
        }},
        'unknown_hex': unknown,
    }
    lossless = copy.deepcopy(plain)
    lossless['vendor']['adms19']['rebuild'] = {
        'nrbf_prefix_b64': base64.b64encode(prefix).decode('ascii'),
        'nrbf_trailer_b64': base64.b64encode(trailer).decode('ascii'),
        'note': 'raw container bytes around the image; reused verbatim by the builder while the container fields above are unchanged',
    }
    n_comments = sum(1 for d in case.comments.values() for t in d.values() if t)
    info = {
        'format': FORMAT, 'radio': 'FTX-1', 'layout': LAYOUT, 'model_code': MODEL_CODE,
        'file_size': len(data), 'image_offset': len(prefix), 'image_length': len(image),
        'slots_used': {k: len(v) for k, v in sections.items()},
        'home_count': len(home), 'comments_non_empty': n_comments,
    }
    return data, plain, lossless, info


# --------------------------------------------------------------------------------------------- bare image

# ADMS-19 cases whose image is also written as a bare FTX-1 image (`synthetic_ftx1_image_<case>.bin`)
BARE_IMAGE_CASES = ('empty', 'basic', 'categories', 'values', 'unknown_bits', 'extra_bits', 'band_shifts')


def bare_image(data, plain, info):
    """The bare image of an ADMS-19 case and its expected document (rule ftx1_image_document): the same radio sections,
    `source.format` ftx1_image, no model code (the stream holds it, not the image), and none of the container's keys."""
    img = data[info['image_offset']:info['image_offset'] + info['image_length']]
    doc = copy.deepcopy(plain)
    del doc['model_code']
    doc['source'] = {'format': 'ftx1_image', 'file': {'size': len(img), 'sha256': sha256(img)}}
    keep = doc['vendor']['adms19']
    doc['vendor'] = {'adms19': {'mem_ch_info': keep['mem_ch_info'], 'unused_slot_records': keep['unused_slot_records']}}
    inf = {'format': 'ftx1_image', 'radio': 'FTX-1', 'layout': info['layout'], 'file_size': len(img),
           'slots_used': info['slots_used'], 'home_count': info['home_count']}
    return img, doc, inf


# --------------------------------------------------------------------------------------------- output

def schema_validator(dd):
    resources = []
    for p in sorted(dd.schema_dir.glob('*.json')):
        s = json.loads(p.read_text(encoding='utf-8'))
        res = Resource.from_contents(s, default_specification=DRAFT202012)
        resources.append((p.name, res))
        if '$id' in s:
            resources.append((s['$id'], res))
    registry = Registry().with_resources(resources)
    schema = json.loads((dd.schema_dir / 'radio.schema.json').read_text(encoding='utf-8'))
    return Draft202012Validator(schema, registry=registry)


def dump_json(doc):
    return (json.dumps(doc, indent=2, ensure_ascii=False) + '\n').encode('utf-8')


def generate(out_dir):
    """Write the corpus into out_dir (files/ and MANIFEST.json). Returns the manifest dict."""
    os.environ['SOURCE_DATE_EPOCH'] = os.environ.get('SOURCE_DATE_EPOCH', '1793923200')   # 2026-11-07
    random.seed(SEED)                                                                      # no randomness is used
    dd = Dictionary()
    validator = schema_validator(dd)
    out_dir = pathlib.Path(out_dir)
    files_dir = out_dir / 'files'
    files_dir.mkdir(parents=True, exist_ok=True)
    manifest = {}

    def write(rel, data):
        p = out_dir / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(data)
        manifest[rel] = sha256(data)

    for make in CASES:
        case = make()
        data, plain, lossless, info = build_case(dd, case)
        for label, doc in (('plain', plain), ('lossless', lossless)):
            errs = sorted(validator.iter_errors(doc), key=lambda e: list(e.absolute_path))
            if errs:
                raise GeneratorError('%s (%s) does not validate: %s at %s' % (
                    case.name, label, errs[0].message[:200], list(errs[0].absolute_path)))
        base = 'files/synthetic_%s_%s' % (FORMAT, case.name)
        write(base + '.FTX-1', data)
        write(base + '.json', dump_json(plain))
        write(base + '.lossless.json', dump_json(lossless))
        write(base + '.info.json', dump_json(info))
        if case.name in BARE_IMAGE_CASES:
            img, bplain, binfo = bare_image(data, plain, info)
            errs = sorted(validator.iter_errors(bplain), key=lambda e: list(e.absolute_path))
            if errs:
                raise GeneratorError('bare image %s does not validate: %s at %s' % (case.name, errs[0].message[:200], list(errs[0].absolute_path)))
            bbase = 'files/synthetic_ftx1_image_%s' % case.name
            write(bbase + '.bin', img)
            write(bbase + '.json', dump_json(bplain))
            write(bbase + '.lossless.json', dump_json(bplain))
            write(bbase + '.info.json', dump_json(binfo))
    import rt_fixtures
    for make in rt_fixtures.CASES:
        case = make()
        data, plain, lossless, info = rt_fixtures.build_case(case)
        for label, doc in (('plain', plain), ('lossless', lossless)):
            errs = sorted(validator.iter_errors(doc), key=lambda e: list(e.absolute_path))
            if errs:
                raise GeneratorError('rt %s (%s) does not validate: %s at %s' % (
                    case.name, label, errs[0].message[:200], list(errs[0].absolute_path)))
        base = 'files/synthetic_%s_%s' % (rt_fixtures.FORMAT, case.name)
        write(base + '.FTX1', data)
        write(base + '.json', dump_json(plain))
        write(base + '.lossless.json', dump_json(lossless))
        write(base + '.info.json', dump_json(info))
    import sd_fixtures
    sd = sd_fixtures.Sd(dd)
    for make in sd_fixtures.CASES:
        case = make()
        data, plain, lossless, info = sd.build_case(case)
        for label, doc in (('plain', plain), ('lossless', lossless)):
            errs = sorted(validator.iter_errors(doc), key=lambda e: list(e.absolute_path))
            if errs:
                raise GeneratorError('sd %s (%s) does not validate: %s at %s' % (
                    case.name, label, errs[0].message[:200], list(errs[0].absolute_path)))
        base = 'files/synthetic_%s_%s' % (sd_fixtures.FORMAT, case.name)
        write(base + '.dat', data)
        write(base + '.json', dump_json(plain))
        write(base + '.lossless.json', dump_json(lossless))
        write(base + '.info.json', dump_json(info))
    import ft3185_fixtures
    for case in ft3185_fixtures.all_cases():
        ft3185_fixtures.check_names(case)
        data, plain, lossless, info = ft3185_fixtures.build_case(case)
        for label, doc in (('plain', plain), ('lossless', lossless)):
            errs = sorted(validator.iter_errors(doc), key=lambda e: list(map(str, e.absolute_path)))
            if errs:
                raise GeneratorError('ft3185 %s %s (%s) does not validate: %s at %s' % (
                    case.kind, case.name, label, errs[0].message[:200], list(errs[0].absolute_path)))
        base = 'files/synthetic_%s_%s' % (case.format, case.name)
        write(base + case.ext, data)
        write(base + '.json', dump_json(plain))
        write(base + '.lossless.json', dump_json(lossless))
        write(base + '.info.json', dump_json(info))
    import check_fixtures
    findings_validator = Draft202012Validator(json.loads((dd.schema_dir / 'findings.schema.json').read_text(encoding='utf-8')))
    for c in check_fixtures.all_cases(dd):
        errs = sorted(findings_validator.iter_errors(c['findings']), key=lambda e: list(e.absolute_path))
        if errs:
            raise GeneratorError('check case %s does not validate: %s' % (c['name'], errs[0].message[:200]))
        write('check/%s.%s' % (c['name'], c['ext']), c['data'])
        write('check/%s.findings.json' % c['name'], dump_json(c['findings']))
    import normalise
    case_validator = Draft202012Validator(json.loads((dd.schema_dir / 'normalisation_case.schema.json').read_text(encoding='utf-8')))
    for name, case in normalise.cases().items():
        errs = sorted(case_validator.iter_errors(case), key=lambda e: list(e.absolute_path))
        if errs:
            raise GeneratorError('normalisation case %s does not validate: %s' % (name, errs[0].message[:200]))
        write('normalisation/%s.json' % name, dump_json(case))
    import protocol_fixtures
    for rel, data in protocol_fixtures.generate(dd).items():
        write(rel, data)
    full = {'generator': GENERATOR, 'files': dict(sorted(manifest.items()))}
    (out_dir / 'MANIFEST.json').write_bytes(dump_json(full))
    return full


def check(target):
    """Regenerate into a temporary directory and compare with target. Returns a list of problems."""
    target = pathlib.Path(target)
    problems = []
    with tempfile.TemporaryDirectory() as tmp:
        fresh = generate(tmp)
        tmp = pathlib.Path(tmp)
        for rel in list(fresh['files']) + ['MANIFEST.json']:
            p = target / rel
            if not p.is_file():
                problems.append('missing: ' + rel)
            elif p.read_bytes() != (tmp / rel).read_bytes():
                problems.append('differs: ' + rel)
    allowed = set(fresh['files'])
    for sub in ('files', 'protocol', 'check', 'normalisation'):
        d = target / sub
        if d.is_dir():
            for p in sorted(d.rglob('*')):
                if p.is_file() and p.relative_to(target).as_posix() not in allowed:
                    problems.append('not produced by the generator: ' + p.relative_to(target).as_posix())
    return problems


def main(argv=None):
    ap = argparse.ArgumentParser(description='Generate or check the synthetic conformance corpus.')
    ap.add_argument('--check', action='store_true', help='compare a fresh generation with the existing corpus; exit 1 on any difference')
    ap.add_argument('--out', default=str(ROOT / 'conformance'), help='corpus directory (default: conformance/)')
    a = ap.parse_args(argv)
    try:
        if a.check:
            problems = check(a.out)
            for p in problems:
                print('ERROR ' + p)
            print('fixtures check: %d problem(s)' % len(problems))
            return 1 if problems else 0
        manifest = generate(a.out)
    except GeneratorError as e:
        print('ERROR generator: %s' % e, file=sys.stderr)
        return 1
    print('wrote %d file(s) to %s' % (len(manifest['files']), a.out))
    return 0


if __name__ == '__main__':
    sys.exit(main())
