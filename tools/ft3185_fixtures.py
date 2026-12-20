"""Synthetic FT-3185 conformance fixtures (SPEC R8): radio images, RT Systems `.FT3185` documents and clone streams.

Called by tools/make_fixtures.py. For every case this module

  * builds the file bytes from made-up values, walking the dictionary (spec/dictionary/fields.json, enums.json, the menu
    dictionary menu_ft3185.json) so that no byte offset or code is written twice;
  * derives the expected radio documents (plain and lossless) and the `info` facts from those bytes with a reading of
    the spec that is independent of the writer: the record and block fields of the dictionary, the menu dictionary's
    storage and value rules, and the conversion rules of spec/dictionary/normalisation.json (ft3185_rt_*,
    ft3185_tx_derivation in tx_derivation.params.ft3185, ft3185_undecoded_listing).

A test decodes every case back (decode(encode(case)) agrees with the case) and the Kaitai-generated parsers must agree
with the expected document too (tools/spec_check.py --kaitai). Nothing is read from a real file; names are made up.

The RT part (document <-> image conversion, vendor section) is in tools/ft3185_rt_fixtures.py.
"""
import copy
import hashlib
import json
import re
import struct

import make_fixtures as mf
from make_fixtures import GeneratorError

IMAGE_FORMAT, RT_FORMAT, WIRE_FORMAT = 'ft3185_image', 'ft3185_rt', 'ft3185_wire'
RADIO = 'FT-3185'

_D = mf.ROOT / 'spec' / 'dictionary'
_FJ = json.loads((_D / 'fields.json').read_text(encoding='utf-8'))
_EJ = json.loads((_D / 'enums.json').read_text(encoding='utf-8'))
_NJ = json.loads((_D / 'normalisation.json').read_text(encoding='utf-8'))
MENU = json.loads((_D / 'menu_ft3185.json').read_text(encoding='utf-8'))
RULES = {r['key']: r['params'] for r in _NJ['rules']}
REG = {r['key']: r for r in _FJ['regions'] if r['key'].startswith('ft3185')}
REC = {r['key']: r for r in _FJ['records'] if r['key'].startswith('ft3185')}
FIELDS = {}
for _f in _FJ['fields']:
    if _f['key'].startswith('ft3185') and not _f.get('derived'):
        FIELDS.setdefault(_f['record'], []).append(_f)
for _l in FIELDS.values():
    _l.sort(key=lambda f: (f['offset'], -int(f.get('mask', '0xFF'), 16)))
FBY = {f['key']: f for fl in FIELDS.values() for f in fl}
ENUM_NAME = {e['key']: {v['name']: v['value'] for v in e['values']} for e in _EJ['enums']}
ENUM_VAL = {e['key']: {v['value']: v['name'] for v in e['values']} for e in _EJ['enums']}
IMAGE_SIZE = _FJ['formats'][[f['key'] for f in _FJ['formats']].index(IMAGE_FORMAT)]['layouts'][0]['size']
CR, MI, NM = 'ft3185.channel_record', 'ft3185.mem_info', 'ft3185.name'
CR_SIZE, NAME_SIZE = REC[CR]['size'], REC[NM]['size']
MODEL_CODE = 'AH087N'
NSLOT, NMEM = 220, 200
LISTING = RULES['ft3185_undecoded_listing']
TXD = RULES['tx_derivation']['ft3185']
NAME_RULE = RULES['ft3185_rt_name']


def sha(b):
    return hashlib.sha256(bytes(b)).hexdigest()


def img_off(name):
    return REG['ft3185_image.' + name]['offset']


# ------------------------------------------------------------------------------------------------ field codec
def shift_of(mask):
    return mf.shift_of(mask)


def bcd_get(b, scale):
    digits = ''.join('%02x' % x for x in reversed(bytes(b)))
    if not digits.isdigit():
        raise GeneratorError('not a BCD number: %s' % bytes(b).hex())
    return int(digits) * scale


def bcd_put(value, scale, size):
    if value % scale or value < 0 or value // scale >= 10 ** (2 * size):
        raise GeneratorError('value %r does not fit %d BCD bytes of unit %d' % (value, size, scale))
    digits = '%0*d' % (2 * size, value // scale)
    return bytes(int(digits[i:i + 2], 16) for i in range(2 * size - 2, -2, -2))


def raw_get(f, buf, base=0):
    off = base + f['offset']
    t = f['type']
    if t in ('flag', 'bits'):
        m = int(f['mask'], 16)
        return (buf[off] & m) >> shift_of(m)
    if t == 'u8':
        cnt = f.get('count')
        return list(buf[off:off + cnt]) if cnt else buf[off]
    if t == 'bcd_le':
        return bcd_get(buf[off:off + f['size']], f.get('scale', 1))
    if t == 'u16le':
        return struct.unpack_from('<H', buf, off)[0]
    if t == 'u32le':
        return struct.unpack_from('<I', buf, off)[0]
    if t == 'u24le':
        return int.from_bytes(buf[off:off + 3], 'little')
    return bytes(buf[off:off + f['size']])


def raw_put(f, buf, base, value):
    off = base + f['offset']
    t = f['type']
    if t in ('flag', 'bits'):
        m = int(f['mask'], 16)
        sh = shift_of(m)
        value = int(value)
        if value < 0 or (value << sh) & ~m:
            raise GeneratorError('%s: value %r does not fit mask %s' % (f['key'], value, f['mask']))
        buf[off] = (buf[off] & ~m & 0xFF) | (value << sh)
    elif t == 'u8':
        vals = value if f.get('count') else [value]
        for i, v in enumerate(vals):
            if not 0 <= v < 256:
                raise GeneratorError('%s: %r out of range' % (f['key'], v))
            buf[off + i] = v
    elif t == 'bcd_le':
        buf[off:off + f['size']] = bcd_put(value, f.get('scale', 1), f['size'])
    elif t == 'u16le':
        struct.pack_into('<H', buf, off, value)
    elif t == 'u32le':
        struct.pack_into('<I', buf, off, value)
    elif t == 'u24le':
        buf[off:off + 3] = int(value).to_bytes(3, 'little')
    else:
        if len(value) != f['size']:
            raise GeneratorError('%s: expected %d bytes' % (f['key'], f['size']))
        buf[off:off + f['size']] = value


def enum_out(f, raw):
    e = f.get('enum')
    if e and isinstance(raw, int) and not isinstance(raw, bool):
        return ENUM_VAL[e].get(raw, raw)
    return raw


def enum_in(f, value):
    e = f.get('enum')
    if e and isinstance(value, str):
        try:
            return ENUM_NAME[e][value]
        except KeyError:
            raise GeneratorError('%s: %r is not in enum %s' % (f['key'], value, e))
    return value


def put_doc(doc, path, value):
    parts = path.split('.')
    for p in parts[:-1]:
        doc = doc.setdefault(p, {})
    doc[parts[-1]] = value


def get_doc(doc, path, default=None):
    for p in path.split('.'):
        if not isinstance(doc, dict) or p not in doc:
            return default
        doc = doc[p]
    return doc


# ------------------------------------------------------------------------------------------------ names
def name_doc(b8):
    """8 name bytes -> document text: ff x 8 is the empty name, 6 printable characters then ff ff is the text with trailing
    blanks stripped; anything else (including a name of blanks only) stays {"hex"} so that the bytes can be rebuilt."""
    b8 = bytes(b8)
    if b8 == b'\xff' * NAME_SIZE:
        return ''
    head = b8[:6]
    if b8[6:] == b'\xff\xff' and all(32 <= c < 127 for c in head) and head.rstrip(b' ') and head == head.rstrip(b' ').ljust(6):
        return head.rstrip(b' ').decode('ascii')
    return {'hex': b8.hex()}


def fixed_text(b, pad=0xFF):
    """Fixed-width text field of the raw trees: trailing pad bytes stripped; a plain string when what is left is printable ASCII and the
    field equals it followed by pad bytes only (blanks are kept), else {"hex"} of the whole field."""
    b = bytes(b)
    t = b.rstrip(bytes([pad]))
    if all(32 <= c < 127 for c in t):
        return t.decode('ascii')
    return {'hex': b.hex()}


def name_bytes(doc):
    if isinstance(doc, dict):
        return bytes.fromhex(doc['hex'])
    if doc == '':
        return b'\xff' * NAME_SIZE
    if len(doc) > 6 or not all(32 <= ord(c) < 127 for c in doc):
        raise GeneratorError('name %r does not fit the image' % doc)
    return doc.encode('ascii').ljust(6) + b'\xff\xff'


# ------------------------------------------------------------------------------------------------ channel records
ENTRY_ORDER = ['freq_hz', 'offset_hz', 'tx_freq_hz', 'tx_hz', 'tx_derived_by', 'mode', 'rpt', 'split', 'tone', 'ctcss_hz', 'ctcss_dec_hz', 'dcs', 'dcs_dec',
               'step', 'tx_power', 'step_change', 'clock_shift', 'auto_step', 'dcs_invert', 'reference', 'bell']
UNKNOWN_KEYS = ['unknown_0', 'unknown_4', 'unknown_1_123', 'unknown_1_7']
# default record of a slot nobody uses (factory content kept by the vendor program's write): clock/auto-step bits as the radio
# writes them, step 12.5k, power nibble 9, offset 600 kHz, CTCSS index 12 both ways
DEFAULT_RECORD = bytes.fromhex('e000039000000000' + '00000600' + '0c0c0000')
SPLIT_DIR = ENUM_NAME['ft3185.offset_dir']['SPLIT']


def record_values(rec):
    """16-byte channel record -> dict of document keys (dictionary order, plus split and the derived tx keys)."""
    rec = bytes(rec)
    out = {}
    for f in FIELDS[CR]:
        if f['kind'] == 'decoded' and 'doc_key' in f:
            v = raw_get(f, rec)
            if f['type'] == 'flag':
                v = bool(v)
            out[f['doc_key']] = enum_out(f, v)
        elif f.get('doc_key') and f['kind'] in ('zero', 'unknown'):
            v = raw_get(f, rec)
            if v:
                out[f['doc_key']] = bool(v) if f['type'] == 'flag' else v
    out['split'] = ((rec[2] >> 4) == SPLIT_DIR)
    if out['split']:                         # the odd direction: rpt SIMP, the word is the transmit frequency
        out['rpt'] = 'SIMP'
        out['tx_freq_hz'] = out.pop('offset_hz')
    return out


def derive_tx(v):
    """-> (tx_hz, tx_derived_by) by the steps of normalisation rule tx_derivation.params.ft3185."""
    by = {s['key']: s['derived_by'] for s in TXD['steps']}
    if v['split']:
        return v['tx_freq_hz'], by['split']
    if v['rpt'] == '-':
        return v['freq_hz'] - v['offset_hz'], by['offset']
    if v['rpt'] == '+':
        return v['freq_hz'] + v['offset_hz'], by['offset']
    return v['freq_hz'], by['simplex']


def ordered(head, v, extra_unknown=True):
    e = dict(head)
    for k in ENTRY_ORDER:
        if k in v:
            e[k] = v[k]
    for k in UNKNOWN_KEYS:
        if k in v:
            e[k] = v[k]
    return e


def with_tx(v):
    v = dict(v)
    v['tx_hz'], v['tx_derived_by'] = derive_tx(v)
    return v


def encode_record(vals, base=DEFAULT_RECORD):
    """Document keys (as record_values returns them) -> 16 record bytes, starting from `base`."""
    buf = bytearray(base)
    vals = dict(vals)
    if 'tx_freq_hz' in vals:
        vals['offset_hz'] = vals.pop('tx_freq_hz')
        vals['split'] = True
    for f in FIELDS[CR]:
        k = f.get('doc_key')
        if k and k in vals and f['kind'] in ('decoded', 'zero', 'unknown'):
            v = vals[k]
            if f['type'] == 'flag':
                v = int(bool(v))
            raw_put(f, buf, 0, enum_in(f, v))
    if vals.get('split') and not (buf[2] >> 4) == SPLIT_DIR:
        buf[2] = (buf[2] & 0x0F) | (SPLIT_DIR << 4)
    return bytes(buf)


# ------------------------------------------------------------------------------------------------ the menu
ITEMS = {it['key']: it for it in MENU['items'] + MENU['other_items']}
BASES = MENU['bases']
FUNCTION_ITEMS = [it['key'] for it in sorted(MENU['items'], key=lambda i: i['number'])]      # item i+1 -> key
KEY_OF_NUMBER = {it['number']: it['key'] for it in MENU['items']}


def _cells(it):
    c = it['storage']['image']
    return BASES[c['base']]['offset'], c['cells']


def menu_get(it, img):
    base, cells = _cells(it)
    return [bytes(img[base + c['offset']:base + c['offset'] + c['size']]) for c in cells]


def setting_value(it, img):
    """Stored value of a menu item -> document value (rule of the item's `value`)."""
    v = it['value']
    t = v['type']
    base, cells = _cells(it)
    if t == 'enum':
        c = cells[0]
        raw = img[base + c['offset']]
        if 'mask' in c:
            m = int(c['mask'], 16)
            raw = (raw & m) >> shift_of(m)
        for e in v['values']:
            if e['code'] == raw:
                return e['value']
        return raw
    if t == 'int':
        return img[base + cells[0]['offset']]
    if t == 'pair':
        a, b = img[base + cells[0]['offset']:base + cells[0]['offset'] + 2]
        if v['min'] <= a <= v['max'] and v['min'] <= b <= v['max']:
            return '%02d.%02d' % (a, b)
        return [a, b]
    if t == 'text_list':
        return [dtmf_doc(img[base + c['offset']:base + c['offset'] + c['size']]) for c in cells]
    if t == 'function_list':
        return function_doc(img[base + cells[0]['offset']:base + cells[0]['offset'] + cells[0]['size']])
    raise GeneratorError('value type %r' % t)


def put_setting(it, img, value):
    v = it['value']
    t = v['type']
    base, cells = _cells(it)
    if t == 'enum':
        c = cells[0]
        code = value
        if isinstance(value, str):
            code = next(e['code'] for e in v['values'] if e['value'] == value)
        if 'mask' in c:
            m = int(c['mask'], 16)
            img[base + c['offset']] = (img[base + c['offset']] & ~m & 0xFF) | (code << shift_of(m))
        else:
            img[base + c['offset']] = code
    elif t == 'int':
        img[base + cells[0]['offset']] = value
    elif t == 'pair':
        a, b = (int(x) for x in value.split('.')) if isinstance(value, str) else value
        img[base + cells[0]['offset']:base + cells[0]['offset'] + 2] = bytes([a, b])
    elif t == 'text_list':
        for c, val in zip(cells, value):
            img[base + c['offset']:base + c['offset'] + c['size']] = dtmf_bytes(val)
    elif t == 'function_list':
        img[base + cells[0]['offset']:base + cells[0]['offset'] + cells[0]['size']] = function_bytes(value)
    else:
        raise GeneratorError('value type %r' % t)


def dtmf_doc(b16):
    """16 DTMF bytes -> text: zero = empty; text padded with `-`; trailing `-` removed; other bytes stay {"hex"}."""
    b16 = bytes(b16)
    if not any(b16):
        return ''
    t = b16.rstrip(b'-')
    if t and all(32 <= c < 127 for c in b16) and t.ljust(len(b16), b'-') == b16:
        return t.decode('ascii')
    return {'hex': b16.hex()}


def dtmf_bytes(doc):
    if isinstance(doc, dict):
        return bytes.fromhex(doc['hex'])
    if doc == '':
        return bytes(16)
    if len(doc) > 16:
        raise GeneratorError('DTMF memory %r longer than 16' % doc)
    return doc.encode('ascii').ljust(16, b'-')


def function_doc(b44):
    """44 bytes (byte i = F slot of menu item i+1, 0 = none) -> {F1..F9: item key or '-'} or {raw_enable_menus: [...]}."""
    b44 = list(b44)
    slots = [b for b in b44 if b]
    if all(b <= 9 for b in b44) and len(set(slots)) == len(slots):
        out = {'F%d' % s: '-' for s in range(1, 10)}
        for i, b in enumerate(b44):
            if b:
                out['F%d' % b] = FUNCTION_ITEMS[i]
        return out
    return {'raw_enable_menus': b44}


def function_bytes(doc):
    if 'raw_enable_menus' in doc:
        return bytes(doc['raw_enable_menus'])
    out = bytearray(44)
    for s in range(1, 10):
        k = doc.get('F%d' % s, '-')
        if k != '-':
            out[FUNCTION_ITEMS.index(k)] = s
    return bytes(out)


def settings_doc(img):
    """The settings object of an image (rule: menu dictionary storage and values), in menu order."""
    out = {}
    items = sorted([it for it in MENU['items'] if it['kind'] == 'value'], key=lambda i: i['number'])
    for it in items:
        put_doc(out, it['doc_key'][len('settings.'):], setting_value(it, img))
    other = {}
    for it in MENU['other_items']:
        if it['doc_key'].startswith('settings.other.') and 'image' in it['storage']:
            other[it['doc_key'][len('settings.other.'):]] = setting_value(it, img)
    out['other'] = other
    # the function list comes before `other` in the document? keep the dictionary order: items (incl. function list), other
    fl = next(it for it in MENU['other_items'] if it['key'] == 'function_list')
    out = {k: v for k, v in out.items() if k != 'other'}
    put_doc(out, 'function_list', setting_value(fl, img))
    out['other'] = other
    return out


# ------------------------------------------------------------------------------------------------ the image
def slot_label(slot):
    if slot < NMEM:
        return str(slot)
    i = slot - NMEM
    return '%s%d' % ('LU'[i % 2], i // 2)


def info_off(slot):
    return img_off('mem_info') + slot if slot < NMEM else img_off('limit_info') + slot - NMEM


def rec_off(slot):
    return img_off('mem_chan') + CR_SIZE * slot if slot < NMEM else img_off('limit_chan') + CR_SIZE * (slot - NMEM)


def name_off(slot):
    return img_off('mem_names') + NAME_SIZE * slot if slot < NMEM else img_off('limit_names') + NAME_SIZE * (slot - NMEM)


def flag_values(b):
    out = {}
    for f in FIELDS[MI]:
        if f.get('doc_key') and f['kind'] == 'decoded':
            out[f['doc_key']] = bool(raw_get(f, [b]))
    return out


def flag_unknown(b):
    for f in FIELDS[MI]:
        if f['kind'] != 'decoded' and f.get('doc_key'):
            return raw_get(f, [b])
    return 0


def flag_byte(vals, unknown=0):
    buf = bytearray(1)
    for f in FIELDS[MI]:
        if f.get('doc_key') and f['kind'] == 'decoded' and f['doc_key'] in vals:
            raw_put(f, buf, 0, int(bool(vals[f['doc_key']])))
        elif f.get('doc_key') and f['kind'] != 'decoded' and unknown:
            raw_put(f, buf, 0, unknown)
    return bytes(buf)


def slot_entry(img, slot, raw_name=False):
    b = img[info_off(slot)]
    v = flag_values(b)
    e = {'slot': slot, 'number': slot_label(slot)}
    e['used'], e['scan_skip'], e['show_name'], e['priority'] = v['used'], v['scan_skip'], v['show_name'], v['priority']
    nb = img[name_off(slot):name_off(slot) + NAME_SIZE]
    e['name'] = fixed_text(nb) if raw_name else name_doc(nb)
    rv = with_tx(record_values(img[rec_off(slot):rec_off(slot) + CR_SIZE]))
    e.update(ordered({}, rv))
    u = flag_unknown(b)
    if u:
        e['info_unknown'] = u
    return e


def home_entry(img):
    b = img[img_off('home_info')]
    v = flag_values(b)
    e = {'index': 0, 'used': v['used'], 'scan_skip': v['scan_skip'], 'show_name': v['show_name'], 'priority': v['priority'],
         'name': name_doc(img[img_off('home_name'):img_off('home_name') + NAME_SIZE])}
    e.update(ordered({}, with_tx(record_values(img[img_off('home'):img_off('home') + CR_SIZE]))))
    u = flag_unknown(b)
    if u:
        e['info_unknown'] = u
    return e


def vfo_entry(rec, index=0):
    return ordered({'index': index}, with_tx(record_values(rec)))


def pmg_doc(img):
    o = img_off('pmg')
    recs = [vfo_entry(img[o + i * CR_SIZE:o + (i + 1) * CR_SIZE], i) for i in range(5)]
    f = {x['key']: x for x in FIELDS['ft3185.pmg']}
    return {'auto_scan': enum_out(f['ft3185.pmg.auto_scan'], img[o + 80]), 'count': img[o + 81], 'current': img[o + 82], 'channels': recs}


def extra_info(img):
    o = img_off('extra_info')
    out = []
    for i in range(9):
        v = flag_values(img[o + i])
        e = {'used': v['used'], 'show_name': v['show_name'], 'priority': v['priority'], 'scan_skip': v['scan_skip']}
        if flag_unknown(img[o + i]):
            e['unknown'] = flag_unknown(img[o + i])
        out.append(e)
    return out


def wx_doc(img):
    o = img_off('wx_names')
    return [{'number': 'WX-%d' % (i + 1), 'name': fixed_text(img[o + i * NAME_SIZE:o + (i + 1) * NAME_SIZE])} for i in range(10)]


def runs(items):
    """[(slot, key)] -> [first, count, key] runs of consecutive slots with the same key."""
    out = []
    for slot, key in items:
        if out and out[-1][2] == key and out[-1][0] + out[-1][1] == slot:
            out[-1][1] += 1
        else:
            out.append([slot, 1, key])
    return out


def unused_runs(img):
    """Runs of consecutive unused slots with the same 25-byte slot record: flag byte, channel record, name."""
    items = []
    for slot in range(NSLOT):
        if not img[info_off(slot)] & 1:
            rec = bytes([img[info_off(slot)]]) + bytes(img[rec_off(slot):rec_off(slot) + CR_SIZE]) + bytes(img[name_off(slot):name_off(slot) + NAME_SIZE])
            items.append((slot, rec.hex()))
    return [{'first_slot': a, 'count': n, 'record_hex': h} for a, n, h in runs(items)]


def segment(buf, start, end):
    return mf.segment(buf, start, end, LISTING['min_zero_run'])


def undecoded_regions(prefix_names=False, base=0):
    """[(name, offset, end)] of the image regions of kind unknown or zero in image order."""
    out = []
    for r in sorted((r for r in REG.values() if r['format'] == IMAGE_FORMAT), key=lambda r: r['offset']):
        if r['kind'] in ('unknown', 'zero') and 'record' not in r:
            name = r.get('doc_name') if prefix_names else r['key'].split('.', 1)[1].replace('_', '-')
            out.append((name or r['key'], base + r['offset'], base + r['offset'] + r['size']))
    return out


def unknown_list(buf, regions):
    out = []
    for name, a, b in regions:
        for off, ln, z in segment(buf, a, b):
            e = {'name': name, 'offset': off, 'length': ln}
            if z:
                e['zero'] = True
                e['sha256'] = sha(bytes(ln))
            else:
                e['unknown_hex'] = bytes(buf[off:off + ln]).hex()
            out.append(e)
    return out


def operating_mode_out(raw):
    """Document value of image byte 59: the name of enum ft3185.operating_mode, else the number."""
    return ENUM_VAL['ft3185.operating_mode'].get(raw, raw)


def image_doc(img, fmt, size, digest):
    """The radio document of an image (plain; the lossless one is the same)."""
    img = bytes(img)
    doc = {'radio': RADIO, 'model_code': img[:6].decode('ascii'),
           'source': {'format': fmt, 'file': {'size': size, 'sha256': digest}}}
    used = [s for s in range(NSLOT) if img[info_off(s)] & 1]
    doc['channels'] = [slot_entry(img, s) for s in used if s < NMEM]
    doc['pms'] = [slot_entry(img, s) for s in used if s >= NMEM]
    doc['special'] = {'wx': wx_doc(img)}
    doc['home'] = [home_entry(img)]
    doc['vfo'] = [vfo_entry(img[img_off('vfo'):img_off('vfo') + CR_SIZE])]
    doc['pmg'] = pmg_doc(img)
    doc['settings'] = settings_doc(img)
    mode = img[img_off('operating_mode')]
    other = {'header': {'region': img[6]}, 'operating_mode': operating_mode_out(mode), 'extra_info': extra_info(img)}
    doc['other'] = other
    doc['vendor'] = {'image': {'unused_slot_records': unused_runs(img)}}
    doc['unknown_hex'] = unknown_list(img, undecoded_regions(prefix_names=True))
    return doc


# ------------------------------------------------------------------------------------------------ building an image
def base_image(factory=False):
    """A made-up radio image the way a read of an unused radio looks: header AH087N, region 0 and the text FT-3185,
    names ff-filled, the reserved ranges at the values seen, every slot unused with the default record."""
    img = bytearray(IMAGE_SIZE)
    img[0:6] = MODEL_CODE.encode('ascii')
    img[7:16] = b'FT-3185' + b'\0\0'
    for s in range(NSLOT):
        img[rec_off(s):rec_off(s) + CR_SIZE] = DEFAULT_RECORD
        img[name_off(s):name_off(s) + NAME_SIZE] = b'\xff' * NAME_SIZE
    img[img_off('vfo'):img_off('vfo') + CR_SIZE] = DEFAULT_RECORD
    img[img_off('home'):img_off('home') + CR_SIZE] = DEFAULT_RECORD
    o = img_off('pmg')
    for i in range(5):
        img[o + i * CR_SIZE:o + (i + 1) * CR_SIZE] = DEFAULT_RECORD
    img[img_off('home_name'):img_off('home_name') + NAME_SIZE] = b'\xff' * NAME_SIZE
    img[img_off('wx_names'):img_off('wx_names') + 80] = b'\xff' * 80
    img[img_off('reserved_1124'):img_off('reserved_1124') + 7] = b'\xff' * 7
    img[img_off('reserved_180c'):img_off('reserved_180c') + 24] = b'\xff' * 24
    img[img_off('reserved_1874') + 10:img_off('reserved_1874') + 16] = b'\xff' * 6
    for k, v in (('pag_cdr', '05.47'), ('pag_cdt', '05.47')):
        put_setting(ITEMS[k], img, v)
    put_setting(ITEMS['function_list'], img, {'F1': 'rpt_rev' if 'rpt_rev' in ITEMS else '-'})
    return img


class Case:
    def __init__(self, name, kind, **kw):
        self.name, self.kind = name, kind          # kind: image, rt, wire
        self.img = base_image()
        self.kw = kw

    # editing helpers (document terms)
    def channel(self, slot, name, freq, rpt='SIMP', offset=600000, flags=None, unknown_info=0, **vals):
        v = {'freq_hz': freq, 'rpt': rpt}
        if 'tx_freq_hz' not in vals:
            v['offset_hz'] = offset
        v.update(vals)
        self.img[rec_off(slot):rec_off(slot) + CR_SIZE] = encode_record(v)
        self.img[name_off(slot):name_off(slot) + NAME_SIZE] = name_bytes(name)
        f = {'used': True, 'scan_skip': False, 'show_name': False, 'priority': False}
        f.update(flags or {})
        self.img[info_off(slot)] = flag_byte(f, unknown_info)[0]

    def setting(self, key, value):
        put_setting(ITEMS[key], self.img, value)

    def raw(self, offset, data):
        self.img[offset:offset + len(data)] = bytes(data)

    @property
    def ext(self):
        return {'image': '.bin', 'rt': '.FT3185', 'wire': '.bin'}[self.kind]

    @property
    def format(self):
        return {'image': IMAGE_FORMAT, 'rt': RT_FORMAT, 'wire': WIRE_FORMAT}[self.kind]


def case_image_empty():
    return Case('empty', 'image')


def case_image_basic():
    c = Case('basic', 'image')
    c.setting('beep', 'LOW')
    c.channel(0, 'CALL1', 145500000, flags={'show_name': True, 'priority': True}, step='12.5k', tx_power='LOW2', reference=3, ctcss_hz='100.0',
              ctcss_dec_hz='100.0', auto_step=True)
    c.channel(1, 'RPT A', 145625000, rpt='-', tone='TSQ', ctcss_hz='88.5', ctcss_dec_hz='88.5', step='12.5k', tx_power='HIGH', reference=3)
    c.channel(2, 'RPT B', 145175000, rpt='+', offset=1000000, mode='FM-N', tone='ENC', ctcss_hz='110.9', step='25k', tx_power='LOW3', scan=None) if False else None
    c.channel(2, 'RPT B', 145175000, rpt='+', offset=1000000, mode='FM-N', tone='ENC', ctcss_hz='110.9', step='25k', tx_power='LOW3',
              flags={'scan_skip': True})
    c.channel(3, 'SPLIT', 145500000, rpt='SIMP', tx_freq_hz=147500000, tone='REV TONE', ctcss_hz='100.0', ctcss_dec_hz='123.0', step='5k', tx_power='LOW')
    c.channel(4, 'DCS 1', 145450000, tone='DCS', dcs='023', dcs_dec='754', dcs_invert=True, bell=5, step_change=True, clock_shift=True)
    c.channel(5, 'AB', 145700000, tone='PAGER')
    c.raw(name_off(5), b'AB\xff\xff\xff\xff\xff\xff')               # ff padding instead of blanks: kept raw
    c.channel(6, 'EMPTY', 145800000, tone='D CODE', flags={'show_name': True})
    c.raw(name_off(6), b'\xff' * 8)
    c.channel(7, 'T DCS', 145900000, tone='T DCS')
    c.channel(8, 'D TONE', 145950000, tone='D TONE')
    c.channel(199, 'LAST', 146000000)
    c.channel(NMEM, 'L0', 144000000)
    c.channel(NMEM + 1, 'U0', 146000000)
    return c


def case_image_values():
    c = Case('values', 'image')
    c.channel(0, 'MAXBCD', 999999990, offset=999999990, mode='FM-N', rpt='+', step='9k', tx_power='HIGH', ctcss_hz='254.1', ctcss_dec_hz='254.1',
              bell=7, reference=3)
    c.channel(1, 'MINBCD', 10, offset=0, rpt='-', step='100k', tx_power='LOW', tone='ENC', ctcss_hz='67.0', dcs='754')
    c.channel(2, 'STEPS', 145000000, step='6.25k', tx_power='LOW')
    for i, st in enumerate(['5k', '10k', '15k', '20k', '25k', '50k']):
        c.channel(3 + i, st.upper(), 144000000 + i * 5000, step=st)
    c.channel(9, 'RAWENM', 145000000, tone=9, tx_power=0, step=ENUM_NAME['ft3185.step']['9k'])      # raw values outside the tables
    c.channel(10, 'RAWIDX', 145000000, ctcss_hz=60, dcs=110)
    c.channel(11, 'BLANKS', 145000000)
    c.raw(name_off(11), b'      \xff\xff')
    c.channel(12, 'SIX', 145000000)
    c.raw(name_off(12), b'ABCDEF\xff\xff')
    c.channel(13, '1', 145000000)
    c.raw(name_off(13), b' A B  \xff\xff')
    c.setting('apo', 'OFF')
    return c


def case_image_unknown_bits():
    c = Case('unknown_bits', 'image')
    c.channel(0, 'UNK1', 145500000, unknown_0=True, unknown_4=True, unknown_1_123=5, unknown_1_7=True, flags={'priority': True}, unknown_info=9)
    c.channel(1, 'UNK2', 145600000)
    c.raw(img_off('header_reserved'), bytes(range(1, 10)))
    c.raw(7 - 1, b'\x09')                                              # region byte
    c.raw(img_off('adjustment'), b'\xcc' * 32)
    c.raw(img_off('backup_a'), bytes([0x77, 0, 0, 0, 1, 0, 0, 0, 0, 0, 5]))
    c.raw(img_off('operating_mode'), bytes([0xA7]))
    c.raw(img_off('backup_b') + 3, b'\x10\x20\x30')
    c.raw(img_off('set_mode_reserved_a') + 2, b'\x01')
    c.raw(img_off('reserved_1085') + 47, b'\x02')
    c.raw(img_off('reserved_1124'), b'\x00\x01\xff\xff\xff\xff\xff')
    c.raw(img_off('reserved_1874'), b'\x00' * 9 + b'\x01' + b'\xff' * 6)
    c.raw(img_off('reserved_1884') + 79, b'\x01')
    c.raw(img_off('extra_info') + 2, bytes([0xAF]))
    c.raw(img_off('extra_info') + 3, bytes([0x95]))
    return c


def case_image_settings():
    c = Case('settings', 'image')
    c.channel(0, 'MENU', 145500000)
    for k, v in (('apo', '8.0H'), ('ar_mod', 'OUTRNG'), ('ar_int', '1 MIN'), ('bclo', 'ON'), ('beep', 'HIGH'), ('dimmer', 'MAX'), ('dtmf', 'AUTO'),
                 ('dt_dly', '1SEC'), ('dt_spd', '100MS'), ('mcgain', 'MAX'), ('prg_p1', 'WX-CH'), ('prg_p2', 'ARTS'), ('prg_p3', 'DW'), ('prg_p4', 'T-CALL'),
                 ('rpt_ars', 'ON'), ('dw_rvt', 'ON'), ('sql_exp', 'ON'), ('ts_mut', 'ON'), ('ts_spd', 'SLOW'), ('tot', '30MIN'), ('wx_alt', 'ON'),
                 ('wx_vol', 'MAX.VOL'), ('pag_cdr', '50.01'), ('pag_cdt', '12.34'), ('dtmf_selection', 3), ('dtmf_edit', 4),
                 ('memory_mode_list', 5), ('last_func_key', 6)):
        c.setting(k, v)
    c.raw(img_off('operating_mode'), bytes([ENUM_NAME['ft3185.operating_mode']['PMG']]))      # the byte the old ARTS bit set
    names = list(ITEMS['dt_mem']['value'].keys()) and ['0123456789ABCD*#', '12', '', '12A*#', '---', {'hex': '31320000' + '2d' * 12}, 'D', '#', '*A', '99']
    c.setting('dt_mem', names)
    c.raw(img_off('dtmf') + 2 * 16, b'\x00' * 16)
    c.raw(img_off('dtmf') + 4 * 16, b'-' * 16)
    c.raw(img_off('dtmf') + 5 * 16, b'12\x00' + b'-' * 13)
    c.setting('function_list', {'F1': 'home', 'F2': 'rpt_rev', 'F9': 'tx_pwr'})
    return c


def case_image_settings_raw():
    c = Case('settings_raw', 'image')
    for k, raw in (('apo', 9), ('beep', 7), ('tot', 200), ('prg_p1', 12), ('wx_vol', 2)):
        c.raw(BASES['image_set_mode']['offset'] + ITEMS[k]['storage']['image']['cells'][0]['offset'], bytes([raw]))
    c.raw(BASES['image_set_mode']['offset'] + 15, bytes([0, 51, 60, 0]))          # pager codes out of range
    c.raw(BASES['image_set_mode']['offset'] + 40, bytes([1, 1] + [0] * 42))        # function list: two items on slot 1 (unclean)
    return c


def case_image_blocks():
    c = Case('blocks', 'image')
    c.channel(0, 'CALL1', 145500000)
    for i in range(NMEM, NSLOT):
        if i % 3 == 0:
            c.channel(i, slot_label(i), 144000000 + (i - NMEM) * 100000)
    hf = {'used': True, 'show_name': True, 'priority': False, 'scan_skip': True}
    c.raw(img_off('home'), encode_record({'freq_hz': 145500000, 'offset_hz': 600000, 'rpt': 'SIMP', 'step': '12.5k', 'tx_power': 'HIGH'}))
    c.raw(img_off('home_name'), name_bytes('HOME'))
    c.raw(img_off('home_info'), flag_byte(hf))
    c.raw(img_off('vfo'), encode_record({'freq_hz': 146520000, 'offset_hz': 600000, 'rpt': 'SIMP', 'step': '25k', 'tx_power': 'LOW2', 'auto_step': True}))
    o = img_off('pmg')
    for i, (f, r, off) in enumerate([(144500000, 'SIMP', 600000), (145200000, '-', 600000), (145700000, '+', 600000), (145300000, 'SIMP', 147300000)]):
        c.raw(o + i * CR_SIZE, encode_record({'freq_hz': f, 'rpt': r, 'tx_power': 'HIGH', **({'tx_freq_hz': off} if i == 3 else {'offset_hz': off})}))
    c.raw(o + 80, bytes([1, 4, 2]))
    names = [b'', b'WX ONE', b'WX 2', b'', b'', b'', b'', b'', b'', b'WX 10']
    for i, n in enumerate(names):
        if n:
            c.raw(img_off('wx_names') + i * NAME_SIZE, name_bytes(n.decode()))
    return c


def case_wire_basic():
    c = case_image_basic()
    c.name, c.kind = 'basic', 'wire'
    return c


def case_wire_blocks():
    c = case_image_blocks()
    c.name, c.kind = 'blocks', 'wire'
    return c


# ------------------------------------------------------------------------------------------------ the clone stream
def frame_plan():
    """Data frames of the stream: one 16-byte frame at 0, then 32-byte frames from 0x30, the last one short."""
    plan = [(0, 16)]
    a = 48
    while a < IMAGE_SIZE:
        n = min(32, IMAGE_SIZE - a)
        plan.append((a, n))
        a += n
    return plan


def make_stream(img):
    out = bytearray(bytes.fromhex('53030056'))
    for a, n in frame_plan():
        f = bytes([0x54, n + 3, a >> 8, a & 255]) + bytes(img[a:a + n])
        out += f + bytes([sum(f) & 255])
    out += bytes.fromhex('450146')
    return bytes(out)


def stream_image(data):
    """Reassemble the image of a stream (bytes never sent stay zero); also the grouped frame list of the document."""
    img = bytearray(IMAGE_SIZE)
    frames = []
    pos = 4
    while data[pos] == 0x54:
        n = data[pos + 1] - 3
        a = data[pos + 2] << 8 | data[pos + 3]
        if sum(data[pos:pos + n + 4]) & 255 != data[pos + n + 4]:
            raise GeneratorError('bad checksum in generated stream')
        img[a:a + n] = data[pos + 4:pos + 4 + n]
        if frames and frames[-1]['length'] == n and frames[-1]['addr'] + n * frames[-1]['count'] == a:
            frames[-1]['count'] += 1
        else:
            frames.append({'addr': a, 'length': n, 'count': 1})
        pos += n + 5
    return bytes(img), frames


def build_image_case(c):
    data = bytes(c.img)
    doc = image_doc(data, IMAGE_FORMAT, len(data), sha(data))
    info = {'format': IMAGE_FORMAT, 'radio': RADIO, 'model_code': MODEL_CODE, 'file_size': len(data),
            'slots_used': {'channels': len(doc['channels']), 'pms': len(doc['pms'])}, 'home_used': doc['home'][0]['used']}
    return data, doc, copy.deepcopy(doc), info


def build_wire_case(c):
    img = bytearray(c.img)
    img[16:48] = bytes(32)                                  # never transferred
    data = make_stream(img)
    img2, frames = stream_image(data)
    assert img2 == bytes(img)
    doc = image_doc(img2, WIRE_FORMAT, len(data), sha(data))
    doc['vendor']['wire'] = {'start': 'S', 'frames': frames, 'end': 'E'}
    info = {'format': WIRE_FORMAT, 'radio': RADIO, 'model_code': MODEL_CODE, 'file_size': len(data),
            'frames': sum(f['count'] for f in frames), 'data_bytes': sum(f['count'] * f['length'] for f in frames)}
    return data, doc, copy.deepcopy(doc), info


def build_case(c):
    if c.kind == 'image':
        return build_image_case(c)
    if c.kind == 'wire':
        return build_wire_case(c)
    import ft3185_rt_fixtures as rtf
    return rtf.build_rt_case(c)


def check_names(c):
    for s in range(NSLOT):
        d = name_doc(c.img[name_off(s):name_off(s) + NAME_SIZE])
        if isinstance(d, str):
            mf.check_text('slot %d name' % s, d)


CASES = [case_image_empty, case_image_basic, case_image_values, case_image_unknown_bits, case_image_settings, case_image_settings_raw,
         case_image_blocks, case_wire_basic]


def all_cases():
    """Every FT-3185 case, image and stream cases first, then the RT documents."""
    import ft3185_rt_fixtures as rtf
    return [mk() for mk in CASES + rtf.CASES]
