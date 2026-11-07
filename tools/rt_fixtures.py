"""Synthetic RT Systems `.FTX1` conformance fixtures (SPEC R8): file bytes, expected radio documents, info facts.

Called by tools/make_fixtures.py. For every case this module

  * builds the file bytes from made-up values, walking the dictionary (spec/dictionary/fields.json, enums.json and the
    menu dictionary) so that no byte offset is written twice;
  * derives the expected radio documents (plain and lossless) from those bytes with a reading of the spec that is
    independent of the writer: the record and block fields of the dictionary, the menu dictionary's storage and
    value rules, and the conversion rules of spec/dictionary/normalisation.json (evaluated by tools/rt_convert.py).

Nothing is read from a real file. Names and comments are made up and checked not to look like callsigns.
"""
import base64
import copy
import hashlib
import json
import struct

import make_fixtures as mf
import rt_convert as cv
from make_fixtures import GeneratorError

FORMAT = 'ftx1_rt'
IMAGE = 'ftx1_image'
DR = 'ftx1_rt.document_record'
FR = 'ftx1_rt.filter_record'
CR = 'ftx1.channel_record'

# ---- layout facts, all read from the spec (fields.json, enums.json, normalisation.json)
_D = mf.ROOT / 'spec' / 'dictionary'
_FJ = json.loads((_D / 'fields.json').read_text(encoding='utf-8'))
_EJ = json.loads((_D / 'enums.json').read_text(encoding='utf-8'))
_REG = {r['key']: r for r in _FJ['regions']}
_REC = {r['key']: r['size'] for r in _FJ['records']}
_RULES = cv.RULES
_LAYOUTS = ('old', 'new')
TOTAL = {l['name']: l['size'] for l in next(f for f in _FJ['formats'] if f['key'] == FORMAT)['layouts']}
IMAGE_SIZE = {l['name']: l['size'] for l in next(f for f in _FJ['formats'] if f['key'] == IMAGE)['layouts']}
EXTRA_SIZE = {l: _REG['ftx1_rt.image_extra_' + l]['size'] for l in _LAYOUTS}
MARKER_AT = {l: _REG['ftx1_rt.image_state_' + l]['offset'] for l in _LAYOUTS}
MARKER_SIZE = _REC['ftx1_rt.image_state']
RS_HEAD = _REG['ftx1_rt.radio_specific']['size']
INSERTED = _REG['ftx1_rt.rs_inserted_new']['size']
IMG_SHIFT = _REG['ftx1_rt.rs_menu_radio']['offset'] - _REG['ftx1_rt.radio_specific']['offset'] - _REG['ftx1_image.menu_radio']['offset']
HDR_SIZE, COMMON_SIZE, INFO_SIZE = _REC['ftx1_rt.header'], _REC['ftx1_rt.common'], _REC['ftx1.mem_ch_info']
DR_SIZE, FR_SIZE, CR_SIZE = _REC[DR], _REC[FR], _REC[CR]
VFO_COUNT, HOME_COUNT = _REG['ftx1_rt.vfo']['count'], _REG['ftx1_rt.home']['count']
PMG_COUNT, QMB_COUNT = _REG['ftx1_rt.rs_pmg']['count'], _REG['ftx1_rt.rs_qmb']['count']
DF_COUNT = _REG['ftx1_rt.rs_df']['count']
_SLOTS = _RULES['rt_document_slots']
CAT_LABEL = dict(_SLOTS['labels'])
CATS = list(CAT_LABEL)                                 # normal, pms, five_mhz, emg, wx
CAT_COUNTS = [_REG['ftx1_image.mem_ch_new.' + c]['count'] if 'count' in _REG['ftx1_image.mem_ch_new.' + c] else 1 for c in CATS]
SLOT_5MHZ = _REG['ftx1_rt.memory']['count'] + _REG['ftx1_rt.limit']['count']
SLOT_EMG = SLOT_5MHZ + _REG['ftx1_rt.rs_five_mhz']['count']
SLOT_WX = SLOT_EMG + 1                                  # first slot that exists only in the radio image
NSLOT = SLOT_WX                                         # document slots
NIMG = _SLOTS['image_slots']                            # image slots
DF_HOME = _SLOTS['home_filter_base']
assert sum(CAT_COUNTS) == NIMG and DF_HOME == SLOT_EMG and _SLOTS['filter_slots'] == SLOT_EMG
_FIVE = _RULES['rt_five_mhz_usb']
assert (_FIVE['first_slot'], _FIVE['last_slot']) == (SLOT_5MHZ, SLOT_EMG - 1)
MARKERS = tuple(_RULES['rt_layout_detection']['markers'])
HOME_NAMES = [v['name'] for v in next(e for e in _EJ['enums'] if e['key'] == 'ftx1.home_band')['values']]
BAND_NAMES = [v['name'] for v in next(e for e in _EJ['enums'] if e['key'] == 'ftx1.band_stack_band')['values']]
_VK = _RULES['rt_vendor_only_keys']
RT_BOOL, RT_INT, RT_KEY = tuple(_VK['flags']), tuple(_VK['ints']), dict(_VK['document_key'])
_UL = _RULES['rt_undecoded_listing']
ENTRY_RECORDS = set(_UL['entry_records'])
MIN_ZERO_RUN = _UL['min_zero_run']
# keys of the document that are not values of an entry (structure of radio.schema.json)
RESIDUAL_KEYS = ('unknown_hex', 'record_hex', 'df_unknown_hex', 'df_hex')
DERIVED_KEYS = ('tx_hz', 'tx_derived_by')
# RadioCountry the fixtures were converted with: made up, since the file does not store it (rule rt_country)
FIXTURE_COUNTRY = 4
ENTRY_HEAD = ('slot', 'number', 'used', 'scan_skip', 'mgrp', 'category', 'band', 'index', 'level')
DEGREE = {0xDF: '°'}
INTS = {'u8': ('B', 1), 's8': ('b', 1), 'u16le': ('<H', 2), 'u32le': ('<I', 4), 'u16be': ('>H', 2), 's16be': ('>h', 2),
        'u32be': ('>I', 4), 's16le': ('<h', 2), 's32le': ('<i', 4)}


def shift_of(mask):
    return mf.shift_of(mask)


def sha(b):
    return hashlib.sha256(bytes(b)).hexdigest()


# ------------------------------------------------------------------------------------------------ field codec
class Spec:
    """Dictionary indexes for the RT generator."""

    def __init__(self, dd):
        self.dd = dd
        self.recs = dd.records
        self.fields = dd.fields                              # record -> non-derived fields, by offset
        self.fname = {(f['record'], f['key'][len(f['record']) + 1:]): f for fl in dd.fields.values() for f in fl}
        self.fkey = {f['key']: f for fl in dd.fields.values() for f in fl}
        self.enum_val = dd.enum_by_value
        self.enum_name = dd.enum_by_name
        self.regions = {r['key']: r for r in dd.fields_doc['regions']}

    def f(self, rec, name):
        return self.fname[(rec, name)]


def raw_get(f, buf, base=0):
    """The stored value of a field: int, list of ints, or bytes."""
    off = base + f['offset']
    t = f['type']
    if t in ('flag', 'bits'):
        m = int(f['mask'], 16)
        return (buf[off] & m) >> shift_of(m)
    if t in INTS:
        fmt, n = INTS[t]
        cnt = f.get('count')
        if cnt:
            return [struct.unpack_from(fmt, buf, off + i * n)[0] for i in range(cnt)]
        return struct.unpack_from(fmt, buf, off)[0]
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
        return
    if t in INTS:
        fmt, n = INTS[t]
        vals = value if f.get('count') else [value]
        if f.get('count') and len(vals) != f['count']:
            raise GeneratorError('%s: expected %d values' % (f['key'], f['count']))
        for i, v in enumerate(vals):
            try:
                struct.pack_into(fmt, buf, off + i * n, v)
            except struct.error:
                raise GeneratorError('%s: value %r out of range for %s' % (f['key'], v, t))
        return
    if t == 'u24le':
        if not 0 <= value < 1 << 24:
            raise GeneratorError('%s: value %r out of range for u24le' % (f['key'], value))
        buf[off:off + 3] = int(value).to_bytes(3, 'little')
        return
    if not isinstance(value, (bytes, bytearray)) or len(value) != f['size']:
        raise GeneratorError('%s: expected %d raw bytes' % (f['key'], f['size']))
    buf[off:off + f['size']] = value


def text_bytes(text, size):
    """Made-up text -> bytes of a fixed field (printable ASCII, 0xDF for the degree sign, zero padded)."""
    inv = {v: k for k, v in DEGREE.items()}
    b = bytes(inv[c] if c in inv else ord(c) for c in text)
    if len(b) > size:
        raise GeneratorError('text %r longer than %d bytes' % (text, size))
    return b.ljust(size, b'\0')


def ascii_doc(b):
    """Fixed byte field -> document text: printable ASCII with trailing zeros stripped, else {'hex': ...}."""
    t = bytes(b).rstrip(b'\0')
    if all(32 <= c < 127 or c in DEGREE for c in t):
        return ''.join(DEGREE.get(c) or chr(c) for c in t)
    return {'hex': bytes(b).hex()}


def enum_out(spec, f, raw):
    e = f.get('enum')
    if e and isinstance(raw, int) and not isinstance(raw, bool):
        return spec.enum_val[e].get(raw, raw)
    return raw


def enum_in(spec, f, value):
    e = f.get('enum')
    if e and isinstance(value, str):
        try:
            return spec.enum_name[e][value]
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


def doc_value(spec, f, raw):
    """Stored value -> document value (flag, enum name, scale, text)."""
    t = f['type']
    if t == 'flag':
        return bool(raw)
    if t == 'ascii':
        cnt = f.get('count')
        if cnt:
            es = f['size'] // cnt
            return [ascii_doc(raw[i * es:(i + 1) * es]) for i in range(cnt)]
        return ascii_doc(raw)
    if t == 'utf16be':
        return bytes(raw).decode('utf-16-be', 'replace').rstrip(chr(int(f['padding'][2:], 16)))
    if t == 'bytes':
        return bytes(raw).hex()
    v = enum_out(spec, f, raw)
    if 'scale' in f and isinstance(v, int):
        v = v * f['scale']
    return v


def decode_doc(spec, rk, buf, base=0, out=None):
    """Decode a record by the doc_keys of its fields (uncounted sub-records and counted record lists included)."""
    out = {} if out is None else out
    parts = {}
    for f in spec.fields[rk]:
        if f['type'] == 'record':
            cnt = f.get('count')
            esz = spec.recs[f['element']]['size']
            if cnt and f.get('doc_key'):
                put_doc(out, f['doc_key'], [decode_doc(spec, f['element'], buf, base + f['offset'] + i * esz) for i in range(cnt)])
            elif not cnt:
                decode_doc(spec, f['element'], buf, base + f['offset'], out)
            continue
        if f['kind'] != 'decoded' or 'doc_key' not in f:
            continue
        v = doc_value(spec, f, raw_get(f, buf, base))
        if 'doc_part' in f:
            parts.setdefault((f['doc_key'], f['doc_join']), {})[f['doc_part']] = v
        else:
            put_doc(out, f['doc_key'], v)
    for (key, join), ps in parts.items():
        put_doc(out, key, join.join(str(ps[i]) for i in sorted(ps)))
    return out


def record_mask(spec, rk):
    """Per byte of the record: the bits covered by decoded fields (sub-records included)."""
    size = spec.recs[rk]['size']
    mask = [0] * size

    def walk(r, base):
        for f in spec.fields[r]:
            if f['type'] == 'record' and f.get('element'):
                esz = spec.recs[f['element']]['size']
                for i in range(f.get('count') or 1):
                    walk(f['element'], base + f['offset'] + i * esz)
            elif f['kind'] == 'decoded':
                if f.get('mask'):
                    mask[base + f['offset']] |= int(f['mask'], 16)
                else:
                    for i in range(f['size']):
                        mask[base + f['offset'] + i] = 0xFF
    walk(rk, 0)
    return mask


def residual(spec, rk, buf):
    m = record_mask(spec, rk)
    return bytes(b & ~m[i] & 0xFF for i, b in enumerate(buf))


def encode_doc(spec, rk, doc, res=None):
    """Document entry -> record bytes (the inverse of decode_doc); `res` ORs the unnamed bits back."""
    size = spec.recs[rk]['size']
    buf = bytearray(size)

    def walk(r, base):
        for f in spec.fields[r]:
            if f['type'] == 'record' and f.get('element'):
                if not f.get('count'):
                    walk(f['element'], base + f['offset'])
            elif f['kind'] == 'decoded' and 'doc_key' in f:
                v = mf.lookup(doc, f['doc_key'])
                if f['type'] == 'utf16be':
                    pad = chr(int(f['padding'][2:], 16))
                    if len(v) > f['chars']:
                        raise GeneratorError('%s: %r is longer than %d characters' % (f['key'], v, f['chars']))
                    o = base + f['offset']
                    buf[o:o + f['size']] = (v + pad * (f['chars'] - len(v))).encode('utf-16-be')
                    continue
                raw_put(f, buf, base, mf.to_raw(spec.dd, f, v))
    walk(rk, 0)
    if res:
        for i, b in enumerate(res):
            buf[i] |= b
    return bytes(buf)


def radio_entry(spec, buf):
    """89-byte image record -> radio entry (dictionary keys) with unknown_hex / record_hex when needed."""
    buf = bytes(buf)
    e = decode_doc(spec, CR, buf)
    res = residual(spec, CR, buf)
    if any(res):
        e['unknown_hex'] = res.hex()
    if encode_doc(spec, CR, e, res) != buf:
        e['record_hex'] = buf.hex()
    return e


def radio_record(spec, entry):
    """Radio entry -> 89 record bytes: record_hex wins while the keys still decode to the same entry."""
    res = bytes.fromhex(entry['unknown_hex']) if entry.get('unknown_hex') else None
    d = {k: v for k, v in entry.items() if k not in ('unknown_hex', 'record_hex') + ENTRY_HEAD + DERIVED_KEYS}
    if entry.get('record_hex'):
        base = bytes.fromhex(entry['record_hex'])
        if {k: v for k, v in decode_doc(spec, CR, base).items()} == d:
            return base
        return encode_doc(spec, CR, d, residual(spec, CR, base))
    return encode_doc(spec, CR, d, res)


# ------------------------------------------------------------------------------------------------ menu codec
class Menu:
    """Storage and value rules of the menu dictionary for the settings copy (storage.rt_copy)."""

    def __init__(self, doc):
        self.items = []
        for arr in ('items', 'function_items'):
            for it in doc.get(arr, []):
                st = it.get('storage') or {}
                if it.get('kind') != 'value' or not st.get('rt_copy') or not it.get('doc_key'):
                    continue
                self.items.append(dict(it=it, key=it['key'], dk=it['doc_key'], function=(arr == 'function_items'),
                                       v=it['value'], enc=st['image']['encoding'], tr=st['image'].get('transform') or {},
                                       rs=st['rt_copy']['cells'], img=st['image']['cells']))
        self.by_key = {m['key']: m for m in self.items}
        self.by_dk = {m['dk']: m for m in self.items}

    @staticmethod
    def gather(cells, read):
        return b''.join(read(c['offset'], c['size']) for c in cells)

    def decode(self, m, raw):
        """Stored bytes -> (shown, document value, legacy raw)."""
        v, enc, tr = m['v'], m['enc'], m['tr']
        if enc == 'text':
            t = raw.rstrip(b'\0')
            if all(32 <= c < 127 for c in t):
                s = t.decode('ascii')
                return True, s, s
            return False, None, {'hex': raw.hex()}
        if enc == 's8':
            x = raw[0] - 256 if raw[0] > 127 else raw[0]
        else:
            x = int.from_bytes(raw, 'big')
        legacy = int.from_bytes(raw, 'big')
        if 'remap' in tr:
            x = tr['remap'].get(str(x), x)
        x = x * tr.get('mul', 1) + tr.get('add', 0)
        t = v['type']
        if t == 'int':
            if isinstance(x, float) and x == int(x):
                x = int(x)
            return (v['min'] <= x <= v['max']), x, legacy
        if t == 'enum':
            for e in v['values']:
                if e['code'] == x:
                    return True, e['value'], legacy
            return False, None, legacy
        if t == 'code':
            return True, x, legacy
        return False, None, legacy

    def encode(self, m, value):
        v, enc, tr = m['v'], m['enc'], m['tr']
        n = sum(c['size'] for c in m['rs'])
        if enc == 'text':
            return text_bytes(value, n)
        if v['type'] == 'enum':
            codes = {e['value']: e['code'] for e in v['values']}
            x = codes[value]
        else:
            x = value
        if 'add' in tr or 'mul' in tr:
            x = (x - tr.get('add', 0)) / tr.get('mul', 1)
            if x != int(x):
                raise GeneratorError('%s: %r does not fit the storage scale' % (m['key'], value))
            x = int(x)
        if 'remap' in tr:
            inv = {v2: int(k) for k, v2 in tr['remap'].items()}
            x = inv.get(x, x)
        if enc == 's8':
            if not -128 <= x <= 127:
                raise GeneratorError('%s: %r out of range' % (m['key'], value))
            return bytes([x & 0xFF])
        if not 0 <= x < 256 ** n:
            raise GeneratorError('%s: %r out of range' % (m['key'], value))
        return x.to_bytes(n, 'big')


# ------------------------------------------------------------------------------------------------ geometry
class Geo:
    """Absolute file offsets for one layout, from the ftx1_rt and ftx1_image regions of the dictionary."""

    def __init__(self, spec, layout):
        self.spec, self.layout = spec, layout
        self.total = TOTAL[layout]
        self.r = {k[len(FORMAT) + 1:]: v for k, v in spec.regions.items() if v['format'] == FORMAT and layout in v['layouts']}
        self.o_rs = self.r['radio_specific']['offset']
        self.o_marker = self.r['image_state_' + layout]['offset']
        self.o_img = self.r['image_' + layout]['offset']
        self.o_extra = self.r['image_extra_' + layout]['offset']
        self.o_tail = self.r['tail_' + layout]['offset']
        self.img_regions = {k[len(IMAGE) + 1:]: v for k, v in spec.regions.items() if v['format'] == IMAGE and layout in v['layouts']}
        self.cats = spec.dd.categories()                 # [(name, image offset, count, first slot)]
        self.rs_size = RS_HEAD + 1 + (INSERTED if layout == 'new' else 0)

    def rs(self, name):
        return self.r['rs_' + name]['offset']

    def img(self, name):
        """Absolute offset of an image region."""
        return self.o_img + self.img_regions[name]['offset']

    def slot_off(self, slot):
        """File offset of the document record of a slot (a document slot, below SLOT_WX)."""
        nmem = self.r['memory']['count']
        if slot < nmem:
            return self.r['memory']['offset'] + slot * DR_SIZE
        if slot < SLOT_5MHZ:
            return self.r['limit']['offset'] + (slot - nmem) * DR_SIZE
        if slot < SLOT_EMG:
            return self.rs('five_mhz') + (slot - SLOT_5MHZ) * DR_SIZE
        return self.rs('emergency')

    def img_slot_off(self, slot):
        for name, off, count, first in self.cats:
            if first <= slot < first + count:
                return self.o_img + off + (slot - first) * CR_SIZE
        raise GeneratorError('image slot %d out of range' % slot)

    def locate(self, fmt):
        """doc_key -> (field, absolute offset of its record) for the 'other' fields of the rs copy or the image."""
        s, g = self.spec, self
        out = {}
        if fmt == 'rs':
            regs = [r for r in s.regions.values() if r['format'] == FORMAT and r.get('parent') == FORMAT + '.radio_specific' and self.layout in r['layouts']]
        else:
            regs = [r for r in s.regions.values() if r['format'] == IMAGE and self.layout in r['layouts']]
        for r in regs:
            rk = r.get('record')
            if not rk or r.get('count') or rk not in s.fields:
                continue
            base = r['offset'] if fmt == 'rs' else g.o_img + r['offset']
            for f in s.fields[rk]:
                dk = f.get('doc_key', '')
                if dk.startswith('other.') and f['kind'] == 'decoded' and f['type'] != 'record':
                    out[dk] = (f, base)
        return out


    @staticmethod
    def category(slot):
        """-> (cat key, index, number label) of an image slot."""
        first = 0
        for cat, n in zip(CATS, CAT_COUNTS):
            if slot < first + n:
                return cat, slot - first, mf.slot_label(cat, slot - first)
            first += n
        raise GeneratorError('slot %d out of range' % slot)


def detect_layout(data):
    """Layout by content: the image-state marker position, never the size. Both positions marked: size decides."""
    hits = [lay for lay in ('old', 'new') if len(data) >= TOTAL[lay] and data[MARKER_AT[lay]:MARKER_AT[lay] + 9].decode('ascii', 'replace') in MARKERS]
    if len(hits) == 2:
        hits = ['old'] if len(data) < TOTAL['new'] else ['new']
    if not hits:
        raise GeneratorError('no image-state marker at either layout position')
    return hits[0]


# ------------------------------------------------------------------------------------------------ conversion
class Ctx:
    """Conversion parameters: the program's RadioCountry (not stored in the file) and the stored band shifts."""

    def __init__(self, shifts, country=FIXTURE_COUNTRY):
        self.shifts, self.country = tuple(shifts), country

    @property
    def doc_shifts(self):
        return cv.clamp_shifts(self.shifts)


class Conv:
    """Document record <-> image record, byte for byte, with field positions from the dictionary."""

    def __init__(self, spec):
        s = spec
        self.spec = s
        self.rpt_code = s.enum_name['ftx1.rpt_dir']
        self.img_mode_name = s.enum_name['ftx1.mode']
        rt_mode = s.enum_val['ftx1_rt.mode']
        # RT mode number -> image mode code (names equal) and back; unmapped RT modes become LSB
        self.rt2img_mode = {v: self.img_mode_name[n] for v, n in rt_mode.items() if n in self.img_mode_name}
        self.img2rt_mode = {v: k for k, v in self.rt2img_mode.items()}
        rt_tone = s.enum_val['ftx1_rt.tone_mode']
        img_tone = s.enum_name['ftx1.sql_type']
        self.rt2img_tone = {v: img_tone[n] for v, n in rt_tone.items() if n in img_tone}
        self.img2rt_tone = {v: k for k, v in self.rt2img_tone.items()}
        mm, tm = _RULES['rt_mode_map'], _RULES['rt_tone_map']
        self.mode_default = (mm['unmapped_to_radio'], mm['unmapped_to_rt'])
        self.tone_default = (tm['unmapped_to_radio'], tm['unmapped_to_rt'])
        self.name_chars = _RULES['rt_name']['radio_chars']
        self.filter_map = _RULES['rt_filter_record']['map']
        self.clar = [(e['rt_field'], e['radio_field']) for e in _RULES['rt_clarifier']['pairs']]
        self.nb = _RULES['rt_noise_blanker_byte']
        self.fd = {n: s.f(DR, n) for n in (f['key'][len(DR) + 1:] for f in s.fields[DR])}
        self.fc = {n: s.f(CR, n) for n in (f['key'][len(CR) + 1:] for f in s.fields[CR]) if '.' not in n}

    # field helpers
    def g(self, rec, n):
        return raw_get(self.fd[n], rec)

    def p(self, rec, n, v):
        raw_put(self.fd[n], rec, 0, v)

    def gi(self, m, n):
        return raw_get(self.fc[n], m)

    def pi(self, m, n, v):
        raw_put(self.fc[n], m, 0, v)

    def rt_to_image(self, rec, df, shifts, country):
        """document record + filter record -> 89-byte image record."""
        m = bytearray(CR_SIZE)
        rx, tx, off = self.g(rec, 'rx'), self.g(rec, 'tx'), self.g(rec, 'offset')
        rpt, split, txword = cv.radio_direction(rx, tx, off, self.g(rec, 'direction'), shifts, country)
        self.pi(m, 'rpt', self.rpt_code[rpt])
        self.pi(m, 'split', int(split))
        self.pi(m, 'freq_tx', txword)
        self.pi(m, 'freq', rx)
        self.pi(m, 'mode', self.rt2img_mode.get(self.g(rec, 'mode'), self.mode_default[0]))
        self.pi(m, 'tone', self.rt2img_tone.get(self.g(rec, 'tone_mode'), self.tone_default[0]))
        for n in ('ipo', 'att', 'sdx', 'digi_nar', 'tuner', 'dnr', 'ssb_nar', 'cw_nar', 'rtty_nar', 'pkt_nar',
                  'dg_id_rx', 'dg_id_tx'):
            self.pi(m, n, self.g(rec, n))
        # the whole noise-blanker byte moves, including its unnamed high nibble
        m[self.fc[self.nb['radio_field']]['offset']] = rec[self.fd[self.nb['rt_field']]['offset']]
        self.pi(m, 'ctcss', self.g(rec, 'ctcss_enc'))
        self.pi(m, 'dcs', self.g(rec, 'dcs_low'))
        # rule rt_clarifier: the two clarifier flags cross through unnamed bits of the image record
        for rt_f, img_f in self.clar:
            self.pi(m, img_f, self.g(rec, rt_f))
        fn = self.fd['name']
        name = bytes(rec[fn['offset']:fn['offset'] + fn['size']]).decode('utf-16-le', 'replace').split('\0')[0]
        io = self.fc['name']['offset']
        m[io:io + self.name_chars * 2] = b''.join(bytes([0, ord(c) & 0xFF]) for c in name[:self.name_chars].ljust(self.name_chars))
        # filter record -> the filter bytes of the image record (rule rt_filter_record)
        for e in self.filter_map:
            chunk = bytearray(df[e['filter_offset']:e['filter_offset'] + e['size']])
            if 'mask' in e:
                chunk = bytearray(b & int(e['mask'], 16) for b in chunk)
            m[e['image_offset']:e['image_offset'] + e['size']] = chunk
        return bytes(m)

    def image_to_rt(self, m, shifts, country, skip, group):
        """89-byte image record -> (document record, filter record), the used flag set."""
        rec = bytearray(DR_SIZE)
        df = bytearray(FR_SIZE)
        rx = self.gi(m, 'freq')
        rpt = {v: k for k, v in self.rpt_code.items()}[self.gi(m, 'rpt')]
        tx, off, rd = cv.derive_tx(rx, rpt, self.gi(m, 'split'), self.gi(m, 'freq_tx'), shifts, country)
        self.p(rec, 'used', 1)
        self.p(rec, 'mgrp', group)
        self.p(rec, 'att', self.gi(m, 'att'))
        self.p(rec, 'rx', rx)
        self.p(rec, 'tx', tx & 0xFFFFFFFF)
        self.p(rec, 'offset', off)
        self.p(rec, 'direction', rd)
        self.p(rec, 'mode', self.img2rt_mode.get(self.gi(m, 'mode'), self.mode_default[1]))
        io = self.fc['name']['offset']
        nm = ''.join(chr(m[io + 2 * i + 1]) for i in range(self.name_chars)).rstrip()
        fn = self.fd['name']
        rec[fn['offset']:fn['offset'] + fn['size']] = nm.encode('utf-16-le').ljust(fn['size'], b'\0')[:fn['size']]
        self.p(rec, 'tone_mode', self.img2rt_tone.get(self.gi(m, 'tone'), self.tone_default[1]))
        self.p(rec, 'ctcss_enc', self.gi(m, 'ctcss'))
        self.p(rec, 'dcs_low', self.gi(m, 'dcs'))
        self.p(rec, 'skip', skip)
        for n in ('ipo', 'tuner', 'sdx', 'dnr', 'digi_nar', 'pkt_nar', 'rtty_nar', 'cw_nar', 'ssb_nar', 'dg_id_rx', 'dg_id_tx'):
            self.p(rec, n, self.gi(m, n))
        for rt_f, img_f in self.clar:
            self.p(rec, rt_f, self.gi(m, img_f))
        # the whole noise-blanker byte moves, including its unnamed high nibble
        rec[self.fd[self.nb['rt_field']]['offset']] = m[self.fc[self.nb['radio_field']]['offset']]
        for e in self.filter_map:
            chunk = bytearray(m[e['image_offset']:e['image_offset'] + e['size']])
            if 'mask' in e:
                chunk = bytearray(b & int(e['mask'], 16) for b in chunk)
            df[e['filter_offset']:e['filter_offset'] + e['size']] = chunk
        return bytes(rec), bytes(df)


# ------------------------------------------------------------------------------------------------ legacy (RT-side) entries
def utf16_text(b):
    return bytes(b).decode('utf-16-le', 'replace').split('\0')[0]


class Reader:
    """Everything that is read from the bytes of one RT file (fixture) in the shape of the radio document."""

    def __init__(self, spec, menu, data, country=FIXTURE_COUNTRY):
        self.spec, self.menu, self.data = spec, menu, bytes(data)
        self.layout = detect_layout(self.data)
        self.g = Geo(spec, self.layout)
        self.conv = Conv(spec)
        self.country = country
        self.usb = spec.enum_name['ftx1_rt.mode'][_FIVE['rt_mode']]
        sh = self.band_shifts()
        self.ctx = Ctx(sh, country)

    # ---- low level
    def rec(self, off):
        return self.data[off:off + DR_SIZE]

    def band_shifts(self):
        """Stored repeater shifts of the settings copy in Hz (28, 50, 144, 430 MHz), without any range check."""
        out = []
        for band in _RULES['rt_band_shifts']['bands']:
            m = self.menu.by_dk[band['doc_key']]
            raw = self.menu.gather(m['rs'], lambda o, n: self.data[self.g.o_rs + o:self.g.o_rs + o + n])
            v = m['v']
            kilohertz = int.from_bytes(raw, 'big') * (m['tr'].get('mul', 1) if 'mul' in m['tr'] else v.get('unit_scale', 1))
            out.append(kilohertz * 1000)
        return out

    # ---- RT entries
    def legacy(self, rec, df=None, record_hex=False):
        """RT-side entry of a 295-byte record (and its 44-byte filter record)."""
        s, c = self.spec, self.conv
        gv = lambda n: c.g(rec, n)
        fe = lambda n, raw: enum_out(s, c.fd[n], raw)
        y = {'used': bool(gv('used')), 'scan_skip': gv('skip') == 1, 'mgrp': bool(gv('mgrp')),
             'name': utf16_text(rec[self.conv.fd['name']['offset']:self.conv.fd['name']['offset'] + self.conv.fd['name']['size']]), 'freq_hz': gv('rx'), 'tx_freq_hz': gv('tx'),
             'mode': fe('mode', gv('mode')), 'ipo': fe('ipo', gv('ipo')), 'att': bool(gv('att')), 'sdx': bool(gv('sdx')),
             'tuner': bool(gv('tuner')), 'rpt': fe('direction', gv('direction')), 'rpt_freq_raw': gv('rpt_freq'),
             'tone': fe('tone_mode', gv('tone_mode')), 'ctcss_hz': fe('ctcss_enc', gv('ctcss_enc')),
             'dcs': s.enum_val['ftx1.dcs'].get(gv('dcs_low') | gv('dcs_high') << 8, gv('dcs_low') | gv('dcs_high') << 8),
             'dg_id_rx': gv('dg_id_rx'), 'dg_id_tx': gv('dg_id_tx'), 'dnr': gv('dnr'), 'nb': gv('nb'),
             'narrow': {'ssb': bool(gv('ssb_nar')), 'cw': bool(gv('cw_nar')), 'rtty': bool(gv('rtty_nar')),
                        'data': bool(gv('pkt_nar')), 'digi': bool(gv('digi_nar'))}}
        rt = {}
        for k in RT_BOOL:
            if gv(k):
                rt[k] = True
        for k in RT_INT:
            if gv(k):
                rt[RT_KEY.get(k, k)] = gv(k)
        if gv('ctcss_dec'):
            rt['ctcss_dec_hz'] = fe('ctcss_dec', gv('ctcss_dec'))
        if gv('skip') > 1:
            rt['skip_raw'] = gv('skip')
        fcm = self.conv.fd['comment']
        comment = utf16_text(rec[fcm['offset']:fcm['offset'] + fcm['size']])
        if comment:
            rt['comment'] = comment
        if rt:
            y['rt'] = rt
        res = residual(s, DR, rec)
        if any(res):
            y['unknown_hex'] = res.hex()
        if record_hex:
            rebuilt = bytearray(rec)
            fn = self.conv.fd['name']
            rebuilt[fn['offset']:fn['offset'] + fn['size']] = y['name'].encode('utf-16-le').ljust(fn['size'], b'\0')
            rebuilt[fcm['offset']:fcm['offset'] + fcm['size']] = comment.encode('utf-16-le').ljust(fcm['size'], b'\0')
            if bytes(rebuilt) != bytes(rec):
                y['record_hex'] = bytes(rec).hex()
        if df is not None:
            d = decode_doc(s, FR, df)
            y['modes'] = d['modes']
            clar = get_doc(d, 'rt.df_clar_raw', 0)
            if clar:
                y.setdefault('rt', {})['df_clar_raw'] = clar
            dres = residual(s, FR, df)[:42]
            if any(dres):
                y['df_unknown_hex'] = dres.hex()
            if encode_doc(s, FR, d, residual(s, FR, df)) != bytes(df):
                y['df_hex'] = bytes(df).hex()
        return y

    # ---- document -> radio
    def to_radio(self, rec, df, slot=None):
        """Radio entry of a document record (conversion document -> radio)."""
        c = self.conv
        rec = bytearray(rec)
        if slot is not None and SLOT_5MHZ <= slot < SLOT_EMG and c.g(rec, 'mode') == self.usb:
            c.p(rec, 'rx', max(0, c.g(rec, 'rx') - _FIVE['adjust_hz']))
        m = c.rt_to_image(bytes(rec), bytes(df) if df is not None else bytes(FR_SIZE), self.ctx.doc_shifts, self.ctx.country)
        e = radio_entry(self.spec, m)
        head = {}
        if slot is not None:
            head = {'slot': slot, 'number': self.g.category(slot)[2], 'used': bool(c.g(rec, 'used')),
                    'scan_skip': c.g(rec, 'skip') == 1, 'mgrp': bool(c.g(rec, 'mgrp'))}
        head.update(e)
        return head

    def to_rt(self, r, slot=None, home=False):
        """Legacy entry that the conversion radio -> document yields for a radio entry."""
        c = self.conv
        m = radio_record(self.spec, r)
        rec, df = c.image_to_rt(m, self.ctx.shifts, self.ctx.country, int(bool(r.get('scan_skip'))), int(bool(r.get('mgrp'))))
        rec = bytearray(rec)
        c.p(rec, 'used', int(bool(r.get('used', True))))
        if slot is not None and SLOT_5MHZ <= slot < SLOT_EMG and c.g(rec, 'mode') == self.usb:
            for n in ('rx', 'tx'):
                c.p(rec, n, (c.g(rec, n) + _FIVE['adjust_hz']) & 0xFFFFFFFF)
        with_df = home or (slot is not None and slot < DF_HOME)
        y = {}
        if home:
            y.update(band=r['band'], index=r['index'])
        else:
            cat, _, label = self.g.category(slot)
            y.update(slot=slot, category=CAT_LABEL[cat], number=label)
        y.update(self.legacy(bytes(rec), df if with_df else None))
        return y

    @staticmethod
    def delta(base, act):
        if isinstance(base, dict) and isinstance(act, dict):
            out = {}
            for k, v in act.items():
                if k not in base:
                    out[k] = v
                elif base[k] != v:
                    out[k] = Reader.delta(base[k], v) if isinstance(v, dict) and isinstance(base[k], dict) else v
            for k in base:
                if k not in act:
                    out[k] = None
            return out
        return act

    @staticmethod
    def digest(r):
        c = {k: v for k, v in r.items() if k not in DERIVED_KEYS}
        return hashlib.sha256(json.dumps(c, sort_keys=True, default=str).encode()).hexdigest()[:16]

    def vendor_entry(self, head, d, r):
        """What a radio entry does not say about the document entry: RT-only values, residual bits, overrides."""
        d = copy.deepcopy(d)
        ov = {}
        res = {k: d.pop(k) for k in RESIDUAL_KEYS if k in d}
        if 'rt' in d and d['rt'] is None:
            d.pop('rt')
            ov['rt'] = None
            rt = {}
        else:
            rt = d.pop('rt', {}) or {}
        if 'offset' in rt:
            ov['rt'] = {'offset': rt.pop('offset')}
        ov.update(d)
        e = dict(head)
        if 'comment' in rt:
            e['comment'] = rt.pop('comment')
        if rt:
            e['rt'] = rt
        if res:
            e['residual'] = res
        if ov:
            e['radio_digest'] = self.digest(r)
            e['overrides'] = ov
        return e

    # ---- sections ------------------------------------------------------------------------------------------
    def runs(self, items):
        """[(index, bytes)] -> runs of consecutive identical records [(first, count, hex)]."""
        out = []
        for i, rec in items:
            if out and out[-1][2] == bytes(rec).hex() and out[-1][0] + out[-1][1] == i:
                out[-1][1] += 1
            else:
                out.append([i, 1, bytes(rec).hex()])
        return out

    def used_slots(self):
        return [s for s in range(NSLOT) if self.rec(self.g.slot_off(s))[0] & 1]

    def df_at(self, idx):
        o = self.g.rs('df') + idx * FR_SIZE
        return self.data[o:o + FR_SIZE]

    def image_info(self):
        """MEM-CH INFO of the image: slot lists of the bitmaps, derived bitmaps, VFO channel numbers."""
        s = self.spec
        o = self.g.img('mem_ch_info')
        info = self.data[o:o + INFO_SIZE]
        bits = {}
        mi = {}
        for f in s.fields['ftx1.mem_ch_info']:
            if f['type'] == 'bitmap':
                raw = info[f['offset']:f['offset'] + f['size']]
                bits[f['doc_key'].rsplit('.', 1)[-1]] = [g for g in range(len(raw) * 8) if (raw[g >> 3] >> (g & 7)) & 1]
            elif f['type'] == 'u16be':
                mi[f['doc_key'].rsplit('.', 1)[-1]] = raw_get(f, info)
        derived = {k: v for k, v in bits.items() if k not in ('used', 'scan_skip', 'mgrp')}
        return bits, derived, mi

    def export(self, lossless=False):
        s, g = self.spec, self.g
        data = self.data
        out = {'radio': 'FTX-1', 'layout': self.layout}
        state = data[g.o_marker:g.o_marker + 9].decode('ascii')
        out['source'] = {'format': FORMAT, 'file': {'size': len(data), 'sha256': sha(data)}, 'image_state': state}
        lists = {k: [] for k in CATS}
        vch = []
        used = self.used_slots()
        for slot in used:
            rec = self.rec(g.slot_off(slot))
            df = self.df_at(slot) if slot < DF_HOME else None
            y = {'slot': slot, 'category': CAT_LABEL[g.category(slot)[0]], 'number': g.category(slot)[2]}
            y.update(self.legacy(rec, df, record_hex=True))
            r = self.to_radio(rec, df, slot)
            inv = self.to_rt(r, slot)
            d = self.delta(inv, y)
            for k in ('slot', 'number', 'category'):
                d.pop(k, None)
            if d:
                vch.append(self.vendor_entry({'slot': slot}, d, r))
            lists[g.category(slot)[0]].append(r)
        # image side
        info, derived, minfo = self.image_info()
        used_set = set(info['used'])
        used_img = [i for i in range(NIMG) if i in used_set]
        img_ch, unused_img = [], []
        for slot in range(NIMG):
            rec = data[g.img_slot_off(slot):g.img_slot_off(slot) + CR_SIZE]
            if slot in used_set:
                cat, idx, label = g.category(slot)
                e = {'slot': slot, 'category': CAT_LABEL[cat], 'number': label, 'used': True,
                     'scan_skip': slot in info['scan_skip'], 'mgrp': slot in info['mgrp']}
                e.update(radio_entry(s, rec))
                if cat == 'wx':
                    lists['wx'].append({k: v for k, v in e.items() if k != 'category'})
                else:
                    img_ch.append(e)
            else:
                unused_img.append((slot, rec))
        out['channels'], out['pms'] = lists['normal'], lists['pms']
        out['special'] = {'five_mhz': lists['five_mhz'], 'emg': lists['emg'], 'wx': lists['wx']}
        home, vhome = [], []
        for i in range(HOME_COUNT):
            rec = self.rec(g.r['home']['offset'] + i * DR_SIZE)
            df = self.df_at(DF_HOME + i)
            y = {'band': HOME_NAMES[i], 'index': i}
            y.update(self.legacy(rec, df, record_hex=True))
            r = self.to_radio(rec, df, None)
            r = dict({'band': HOME_NAMES[i], 'index': i}, **r)
            inv = self.to_rt(r, home=True)
            d = self.delta(inv, y)
            d.pop('band', None)
            d.pop('index', None)
            if d:
                vhome.append(self.vendor_entry({'band': HOME_NAMES[i]}, d, r))
            home.append(r)
        out['home'] = home
        out['memory_info'] = {'vfo_l_ch_no': minfo['vfo_l_ch_no'], 'vfo_r_ch_no': minfo['vfo_r_ch_no']}
        blocks = self.blocks()
        out['band_stack'] = blocks['band_stack']
        out['pmg'] = blocks['pmg']
        out['qmb'] = blocks['qmb']
        out['vfo'] = blocks['vfo']
        settings, vs = self.settings()
        out['settings'] = settings
        other, fimg = self.other()
        other['status_band_memory'] = blocks['status_band_memory']
        out['other'] = other
        # vendor
        v = {'header': self.header(), 'common': self.common(), 'container': self.container(),
             'conversion': {'radio_country': self.ctx.country, 'rpt_shifts_hz': list(self.ctx.shifts)},
             'channels': vch, 'home': vhome}
        v['unused_slot_records'] = [{'first_slot': a, 'count': n, 'record_hex': h}
                                    for a, n, h in self.runs((sl, self.rec(g.slot_off(sl))) for sl in range(NSLOT) if sl not in used)]
        v['vfo'] = []
        unused_vfo = []
        for i in range(VFO_COUNT):
            rec = self.rec(g.r['vfo']['offset'] + i * DR_SIZE)
            if rec[0] & 1:
                y = {'index': i, 'number': '%s-%d' % ('AB'[i // (VFO_COUNT // 2)], i % (VFO_COUNT // 2) + 1)}
                y.update(self.legacy(rec, None, record_hex=True))
                v['vfo'].append(y)
            else:
                unused_vfo.append((i, rec))
        v['unused_vfo_records'] = [{'first_index': a, 'count': n, 'record_hex': h} for a, n, h in self.runs(unused_vfo)]
        listed_df = {sl for sl in used if sl < DF_HOME} | set(range(DF_HOME, DF_HOME + 5))
        v['unused_filter_records'] = [{'first_index': a, 'count': n, 'record_hex': h}
                                      for a, n, h in self.runs((i, self.df_at(i)) for i in range(DF_COUNT) if i not in listed_df)]
        mi = {'derived_bits': derived}
        extra = {}
        for key in ('used', 'scan_skip', 'mgrp'):
            e = [i for i in info[key] if i not in set(used_img) or i >= NIMG]
            if key == 'used':
                e = [i for i in e if i >= NIMG]
            if e:
                extra[key] = e
        if extra:
            mi['extra_bits'] = extra
        v['image'] = {'state': state, 'mem_ch_info': mi, 'channels': img_ch}
        v['image']['home'] = [dict({'band': HOME_NAMES[i], 'index': i}, **radio_entry(s, data[g.img('home') + i * 89:g.img('home') + (i + 1) * 89]))
                              for i in range(5)]
        v['image']['unused_slot_records'] = [{'first_slot': a, 'count': n, 'record_hex': h} for a, n, h in self.runs(unused_img)]
        v['blocks_rs'] = blocks['rs']
        v.update(vs)
        if fimg:
            v['fields_image'] = fimg
        v['unknown_hex'] = self.unknown_hex(used, set(used_img))
        if lossless:
            v['rebuild'] = {'header_b64': base64.b64encode(bytes(data[:HDR_SIZE])).decode('ascii'),
                            'note': 'raw StdHeader; reused verbatim by the builder while the header fields above are unchanged'}
        out['vendor'] = {'rtsystems': v}
        self.add_tx(out)
        return out

    def add_tx(self, out):
        """tx_hz / tx_derived_by on the entries of the lists of rule tx_derivation (the document's recorded shifts and country)."""
        for path in cv.TX_LISTS:
            parent = out
            *head, last = path.split('.')
            for h in head:
                parent = parent[h]
            parent[last] = [cv.add_tx(e, self.ctx.shifts, self.ctx.country) for e in parent[last]]

    def header(self):
        d = decode_doc(self.spec, 'ftx1_rt.header', self.data[0:HDR_SIZE])
        return get_doc(d, 'vendor.rtsystems.header')

    def common(self):
        o = self.g.r['common']['offset']
        d = decode_doc(self.spec, 'ftx1_rt.common', self.data[o:o + COMMON_SIZE])
        return get_doc(d, 'vendor.rtsystems.common')

    def container(self):
        g, data = self.g, self.data
        extra = data[g.o_extra:g.o_extra + EXTRA_SIZE[self.layout]]
        tail = data[g.o_tail:]
        return {'kind': 'RT Systems StdSystemData dump', 'total_size': len(data),
                'image_state': data[g.o_marker:g.o_marker + 9].decode('ascii'), 'rs_size': g.rs_size,
                'image_size': IMAGE_SIZE[self.layout] + EXTRA_SIZE[self.layout],
                'tail': {'offset': g.o_tail, 'length': len(tail), 'all_zero': not any(tail)},
                'image_extra_fill': extra[0] if extra.count(extra[0]) == len(extra) else None}

    # ---- blocks
    def records89(self, off, n):
        return [radio_entry(self.spec, self.data[off + i * CR_SIZE:off + (i + 1) * CR_SIZE]) for i in range(n)]

    def blocks(self):
        s, g = self.spec, self.g

        def field_off(region, field):
            f = s.fkey[field]
            return g.img(region) + f['offset']
        bs = {}
        for key in ('vfo_a', 'vfo_b'):
            off = field_off('band_stack', 'ftx1.band_stack.' + key)
            bs[key] = [dict({'index': i, 'level': i // len(BAND_NAMES), 'band': BAND_NAMES[i % len(BAND_NAMES)]}, **e)
                        for i, e in enumerate(self.records89(off, s.fkey['ftx1.band_stack.' + key]['count']))]
        idx = lambda lst: [dict({'index': i}, **e) for i, e in enumerate(lst)]
        pmg = idx(self.records89(field_off('pmg', 'ftx1.pmg.channels'), PMG_COUNT))
        qmb = idx(self.records89(field_off('qmb', 'ftx1.qmb.channels'), QMB_COUNT))
        vfo = idx(self.records89(field_off('vfo', 'ftx1.vfo.work_channels'), s.fkey['ftx1.vfo.work_channels']['count']))
        status_off = g.img('status_old' if self.layout == 'old' else 'status_head_new') + s.fkey['ftx1.status.band_memory']['offset']
        sbm = idx(self.records89(status_off, s.fkey['ftx1.status.band_memory']['count']))
        # rs copies
        pmg_rs = []
        for i in range(PMG_COUNT):
            rec = self.rec(g.rs('pmg') + i * DR_SIZE)
            y = {'index': i}
            y.update(self.legacy(rec, self.data[g.rs('pmg_df') + i * FR_SIZE:g.rs('pmg_df') + (i + 1) * FR_SIZE], record_hex=True))
            pmg_rs.append(y)
        rs_qmb = idx(self.records89(g.rs('qmb'), QMB_COUNT))
        rs_vfo = idx(self.records89(g.rs('vfo') + s.fkey['ftx1.vfo.work_channels']['offset'], s.fkey['ftx1.vfo.work_channels']['count']))
        rs_sbm = idx(self.records89(g.rs('status') + s.fkey['ftx1.status.band_memory']['offset'], s.fkey['ftx1.status.band_memory']['count']))
        return {'band_stack': bs, 'pmg': pmg, 'qmb': qmb, 'vfo': vfo, 'status_band_memory': sbm,
                'rs': {'pmg': pmg_rs, 'qmb': rs_qmb, 'vfo': rs_vfo, 'status_band_memory': rs_sbm}}

    # ---- settings and other
    def settings(self):
        g, data, m_ = self.g, self.data, self.menu
        nested, sraw, simg, fraw, fimg = {}, {}, {}, {}, {}
        for m in m_.items:
            rs_b = m_.gather(m['rs'], lambda o, n: data[g.o_rs + o:g.o_rs + o + n])
            im_b = m_.gather(m['img'], lambda o, n: data[g.o_img + o:g.o_img + o + n])
            shown, val, legacy = m_.decode(m, rs_b)
            _, _, ilegacy = m_.decode(m, im_b)
            if m['function']:
                if shown:
                    put_doc(nested, m['dk'][len('settings.'):], val)
                else:
                    fraw[m['dk'][len('settings.function.'):]] = legacy
                if ilegacy != legacy:
                    fk = m['img'][0]['field']
                    fimg[self.spec.fkey[fk]['vendor_names']['rtsystems']] = ilegacy
            else:
                if shown:
                    put_doc(nested, m['dk'][len('settings.'):], val)
                else:
                    sraw[m['key']] = legacy
                if ilegacy != legacy:
                    simg[m['key']] = ilegacy
        vs = {}
        if simg:
            vs['settings_image'] = simg
        if sraw:
            vs['settings_raw'] = sraw
        if fraw:
            vs['function_raw'] = fraw
        self._function_fimg = fimg
        return nested, vs

    def other(self):
        s, data = self.spec, self.data
        rs_loc, im_loc = self.g.locate('rs'), self.g.locate('img')
        other, fimg = {}, dict(self._function_fimg)
        for dk, (f, base) in rs_loc.items():
            v = doc_value(s, f, raw_get(f, data, base))
            put_doc(other, dk[len('other.'):], v)
            if dk in im_loc:
                fi, bi = im_loc[dk]
                iv = doc_value(s, fi, raw_get(fi, data, bi))
                if iv != v:
                    fimg[f['vendor_names']['rtsystems']] = iv
            else:
                raise GeneratorError('no image copy for %s' % dk)
        return other, fimg

    # ---- undecoded bytes
    @staticmethod
    def segment(buf, start, end, min_zero=MIN_ZERO_RUN):
        """Split buf[start:end] into (offset, length, is_zero): zero runs of at least min_zero bytes are zero pieces."""
        return mf.segment(buf, start, end, min_zero)

    def block_raw(self, rk, base):
        """Absolute (start, end) runs of the bytes of a block record that no decoded field covers."""
        size = self.spec.recs[rk]['size']
        dec = [False] * size
        for f in self.spec.fields[rk]:
            if f['kind'] == 'decoded':
                for i in range(f['size']):
                    dec[f['offset'] + i] = True
        runs, i = [], 0
        while i < size:
            if not dec[i]:
                j = i
                while j < size and not dec[j]:
                    j += 1
                runs.append((base + i, base + j))
                i = j
            else:
                i += 1
        return runs

    def unknown_hex(self, used, used_img):
        s, g, data = self.spec, self.g, self.data
        spans = []

        def add(name, a, b):
            if b <= a:
                return
            if spans and spans[-1][0] == name and spans[-1][2] == a:
                spans[-1][2] = b
            else:
                spans.append([name, a, b])

        def region(r, base, name):
            rk = r.get('record')
            if r['kind'] in ('unknown', 'zero') and not rk:
                add(name, base + r['offset'] if base is not None else r['offset'], (base + r['offset'] if base is not None else r['offset']) + r['size'])
            elif rk and rk not in ENTRY_RECORDS and not r.get('count'):
                for a, b in self.block_raw(rk, (base + r['offset']) if base is not None else r['offset']):
                    add(name, a, b)

        top = sorted([r for r in g.r.values() if not r.get('parent')], key=lambda r: (r['offset'], r['size']))
        for r in top:
            key = r['key'][len(FORMAT) + 1:]
            if key == 'radio_specific':
                kids = sorted([k for k in s.regions.values() if k['format'] == FORMAT and k.get('parent') == r['key']], key=lambda k: k['offset'])
                for k in kids:
                    region(k, None, k.get('doc_name') or 'rs:' + k.get('vendor_name', k['key']))
            elif key in ('image_old', 'image_new'):
                leaves = sorted([x for x in g.img_regions.values() if not self.has_kids(x)], key=lambda x: x['offset'])
                for x in leaves:
                    top_name = self.image_block_name(x)
                    region(x, g.o_img, 'image:' + top_name)
            elif key.startswith('image_extra'):
                ex = data[g.o_extra:g.o_extra + EXTRA_SIZE[self.layout]]
                if ex.count(ex[0]) != len(ex):
                    add('image:Extra', g.o_extra, g.o_extra + len(ex))
            elif key.startswith('tail'):
                add('tail', g.o_tail, len(data))
            elif r['kind'] in ('unknown', 'zero') and r['size']:
                add(r.get('doc_name') or key, r['offset'], r['offset'] + r['size'])
        out = []
        for name, a, b in spans:
            for off, ln, z in self.segment(data, a, b):
                e = {'name': name, 'offset': off, 'length': ln}
                if z:
                    e['zero'] = True
                    e['sha256'] = sha(bytes(ln))
                else:
                    e['unknown_hex'] = bytes(data[off:off + ln]).hex()
                out.append(e)
        return out

    def has_kids(self, x):
        return any(k.get('parent') == x['key'] for k in self.g.img_regions.values())

    def image_block_name(self, x):
        parents = {k['key']: k for k in self.g.img_regions.values()}
        while x.get('parent'):
            x = parents[x['parent']]
        return x['vendor_name'].replace(' ', '-')


# ================================================================================================ building a file
STAMP = {'year_low': 234, 'month': 10, 'day': 7, 'hour': 12, 'minute': 30, 'version': (6, 1, 70)}   # 2026-11-07 12:30
CHECK_TEXT = mf.check_text


def default_rt(**kw):
    """Fields of an ordinary used channel the way the program writes it (constants of the shared record included)."""
    d = {'used': 1, 'tx_power': 2, 'bank': 255, 'bank_channel_number': 0xFFFFFFFF, 'ctcss_enc': 12}
    d.update(kw)
    return d


def default_modes():
    return copy.deepcopy(mf.default_record()['modes'])


class RtCase:
    """One fixture: what to put where. Values are made up; every dictionary/field name is a name of fields.json."""

    def __init__(self, name, layout='new', state='READIMAGE', tail=0, extra=None):
        self.name, self.layout, self.state, self.tail = name, layout, state, tail
        self.extra = extra                 # bytes behind the image; default: 0xFF fill
        self.slots = {}                    # slot -> {'rt': fields, 'modes': modes or None, 'clar': int, 'df_res': hex or None}
        self.stale = {}                    # slot -> {'rt': fields} (used bit clear, content stays)
        self.home = []                     # 5 x like slots
        self.vfo = {}                      # index -> fields
        self.pmg_rs = {}                   # i -> {'rt': fields, 'modes': ..., 'clar': ..}
        self.settings = {}                 # menu item key -> value, both copies
        self.settings_rs = {}              # rs copy only
        self.settings_img = {}             # image copy only
        self.other = {}                    # doc key of an 'other' field -> value, both copies
        self.other_rs = {}
        self.other_img = {}
        self.patches = []                  # (where, offset, bytes): where 'rs' (from RadioSpecific), 'img' (from the image), 'file'
        self.common = None                 # overrides of the common data (field name -> value)
        self.header = {}                   # overrides of the header (field name -> value)
        self.memory_info = {'vfo_l_ch_no': 0, 'vfo_r_ch_no': 0}
        self.image_ch = {}                 # image slot -> {'scan_skip', 'mgrp', 'rec', 'unknown_hex'}
        self.image_stale = {}              # image slot -> record document (used bit clear)
        self.image_home = [{'rec': mf.apply_overrides(mf.default_record(), {'freq_hz': f, 'mode': m}), 'unknown_hex': None}
                           for f, m in mf.HOME_DEFAULTS]
        self.band_stack = {}               # (key, index) -> record document
        self.pmg_img, self.qmb_img, self.vfo_img, self.status_img = {}, {}, {}, {}
        self.status_rs = {}                # rs copy of the two band memory records of STATUS: index -> record doc
        self.qmb_rs, self.vfo_rs = {}, {}
        self.extra_bits = {}               # 'scan_skip' / 'mgrp' -> extra slot numbers to set in the bitmaps
        self.no_home = False
        self.country = FIXTURE_COUNTRY     # RadioCountry named when the file is converted to the document

    # ---- RT side
    def ch(self, slot, name, rx, mode='FM', tx=None, df=None, clar=0, df_res=None, **rt):
        if slot in self.slots:
            raise GeneratorError('slot %d used twice' % slot)
        fields = default_rt(name=name, rx=rx, tx=rx if tx is None else tx, mode=mode)
        fields.update(rt)
        modes = default_modes()
        for k, v in (df or {}).items():
            cur = modes
            parts = k.split('__')
            for p in parts[:-1]:
                cur = cur[p]
            if parts[-1] not in cur:
                raise GeneratorError('unknown filter key %r' % k)
            cur[parts[-1]] = v
        self.slots[slot] = {'rt': fields, 'modes': modes, 'clar': clar, 'df_res': df_res}
        return fields

    def rpt(self, slot, name, rx, offset, minus=True, **kw):
        """A repeater channel: transmit frequency and direction follow the offset."""
        return self.ch(slot, name, rx, tx=rx - offset if minus else rx + offset, offset=offset,
                       direction=1 if minus else 2, **kw)

    # ---- image side
    def img(self, slot, name, freq, scan_skip=False, mgrp=False, unknown_hex=None, **overrides):
        rec = mf.apply_overrides(mf.default_record(), dict(name=name, freq_hz=freq, **overrides))
        self.image_ch[slot] = {'scan_skip': scan_skip, 'mgrp': mgrp, 'rec': rec, 'unknown_hex': unknown_hex}
        return rec


def encode_rt(spec, fields):
    """Field-name dictionary -> document record bytes (enum names, text and bools allowed)."""
    buf = bytearray(DR_SIZE)
    for n, v in fields.items():
        try:
            f = spec.f(DR, n)
        except KeyError:
            raise GeneratorError('unknown document record field %r' % n)
        if f['type'] == 'utf16le':
            if len(v) > f['chars']:
                raise GeneratorError('%s: %r is longer than %d characters' % (n, v, f['chars']))
            raw = v.encode('utf-16-le').ljust(f['size'], b'\0')
            buf[f['offset']:f['offset'] + f['size']] = raw
            continue
        if f['type'] == 'bytes':
            raw_put(f, buf, 0, bytes.fromhex(v) if isinstance(v, str) else bytes(v))
            continue
        v = enum_in(spec, f, v)
        if isinstance(v, bool):
            v = int(v)
        raw_put(f, buf, 0, v)
    return bytes(buf)


def encode_filter(spec, modes, clar=0, res=None):
    doc = {'modes': modes, 'rt': {'df_clar_raw': clar}}
    return encode_doc(spec, FR, doc, bytes.fromhex(res) if res else None)


def default_filter(spec):
    return encode_filter(spec, default_modes())


def put_other(spec, buf, f, base, value):
    """Document value of an 'other' field -> its bytes."""
    t = f['type']
    if t == 'ascii':
        if f.get('count'):
            es = f['size'] // f['count']
            raw = b''.join(text_bytes(x, es) for x in value)
        else:
            raw = text_bytes(value, f['size'])
        buf[base + f['offset']:base + f['offset'] + f['size']] = raw
    elif t == 'bytes':
        raw_put(f, buf, base, bytes.fromhex(value))
    else:
        raw_put(f, buf, base, value)


def build(case, spec, menu):
    """-> file bytes."""
    g = Geo(spec, case.layout)
    buf = bytearray(g.total + case.tail)
    # header
    hc = _RULES['rt_header']
    rg = lambda k: g.r[k]
    hdr = {'header_size': HDR_SIZE, 'radio_name': hc['radio_name'].encode('ascii').ljust(spec.f('ftx1_rt.header', 'radio_name')['size'], b'\0'),
           'guid': bytes(16), 'file_version': hc['file_version'],
           'radio_number': hc['radio_number'].encode('ascii').ljust(spec.f('ftx1_rt.header', 'radio_number')['size'], b'\0'),
           'radio_specific_offset': g.o_rs}
    for sec, key in (('memory', 'memory'), ('limit', 'limit'), ('home', 'home'), ('vfo', 'vfo')):
        hdr[sec + '_offset'] = rg(key)['offset']
        hdr[sec + '_count'] = rg(key)['count'] // hc['groups'][sec]
        hdr[sec + '_groups'] = hc['groups'][sec]
    hdr['dtmf_offset'] = rg('dtmf')['offset']
    hdr['dtmf_groups'] = hc['groups']['dtmf']
    hdr.update(case.header)
    for n, v in hdr.items():
        raw_put(spec.f('ftx1_rt.header', n), buf, 0, v)
    buf[93] = sum(buf[:93]) & 255
    # common
    cm = {}
    for stamp in ('new', 'read_from', 'save'):
        cm.update({stamp + '_year_low': STAMP['year_low'], stamp + '_month': STAMP['month'], stamp + '_day': STAMP['day'],
                   stamp + '_hour': STAMP['hour'], stamp + '_minute': STAMP['minute'], stamp + '_version_major': 6,
                   stamp + '_version_minor': 1, stamp + '_version_build': 70})
    cm['struct_version'] = 6
    cm.update(case.common or {})
    o = g.r['common']['offset']
    for n, v in cm.items():
        raw_put(spec.f('ftx1_rt.common', n), buf, o, v)
    # document records and their filter records

    def put_slot(slot, entry):
        off = g.slot_off(slot)
        buf[off:off + DR_SIZE] = encode_rt(spec, entry['rt'])
        if slot < DF_HOME:
            o2 = g.rs('df') + slot * FR_SIZE
            buf[o2:o2 + FR_SIZE] = encode_filter(spec, entry['modes'], entry['clar'], entry['df_res']) if entry.get('modes') else bytes(FR_SIZE)
    for slot, entry in case.slots.items():
        put_slot(slot, entry)
    for slot, entry in case.stale.items():
        if slot in case.slots:
            raise GeneratorError('slot %d is both used and stale' % slot)
        off = g.slot_off(slot)
        fields = dict(entry['rt'])
        fields['used'] = 0
        buf[off:off + DR_SIZE] = encode_rt(spec, fields)
    homes = case.home
    for i, entry in enumerate(homes):
        off = g.r['home']['offset'] + i * DR_SIZE
        buf[off:off + DR_SIZE] = encode_rt(spec, entry['rt'])
        o2 = g.rs('df') + (DF_HOME + i) * FR_SIZE
        buf[o2:o2 + FR_SIZE] = encode_filter(spec, entry['modes'], entry['clar'], entry['df_res']) if entry.get('modes') else bytes(FR_SIZE)
    for i, fields in case.vfo.items():
        off = g.r['vfo']['offset'] + i * DR_SIZE
        buf[off:off + DR_SIZE] = encode_rt(spec, fields)
    for i, entry in case.pmg_rs.items():
        off = g.rs('pmg') + i * DR_SIZE
        buf[off:off + DR_SIZE] = encode_rt(spec, entry['rt'])
        o2 = g.rs('pmg_df') + i * FR_SIZE
        buf[o2:o2 + FR_SIZE] = encode_filter(spec, entry['modes'], entry['clar'], entry['df_res'])
    # settings copies
    for copy_name, extra in (('rs', case.settings_rs), ('img', case.settings_img)):
        vals = dict(case.settings)
        vals.update(extra)
        for key, value in vals.items():
            m = menu.by_key.get(key)
            if m is None:
                raise GeneratorError('unknown menu item %r' % key)
            raw = menu.encode(m, value)
            cells = m['rs'] if copy_name == 'rs' else m['img']
            pos = 0
            for cell in cells:
                a = (g.o_rs if copy_name == 'rs' else g.o_img) + cell['offset']
                buf[a:a + cell['size']] = raw[pos:pos + cell['size']]
                pos += cell['size']
    # other fields
    for fmt, extra in (('rs', case.other_rs), ('img', case.other_img)):
        loc = g.locate(fmt)
        vals = dict(case.other)
        vals.update(extra)
        for dk, value in vals.items():
            if dk not in loc:
                raise GeneratorError('unknown other field %r' % dk)
            f, base = loc[dk]
            put_other(spec, buf, f, base, value)
    # image
    image_blocks(case, spec, g, buf)
    # marker, extra
    buf[g.o_marker:g.o_marker + 9] = case.state.encode('ascii')
    n_extra = EXTRA_SIZE[case.layout]
    buf[g.o_extra:g.o_extra + n_extra] = case.extra if case.extra is not None else b'\xff' * n_extra
    for where, off, raw in case.patches:
        base = {'rs': g.o_rs, 'img': g.o_img, 'file': 0}[where]
        buf[base + off:base + off + len(raw)] = raw
    return bytes(buf)


def image_blocks(case, spec, g, buf):
    dd = spec.dd
    # memory channels
    for slot in range(NIMG):
        o = g.img_slot_off(slot)
        if slot in case.image_ch:
            s = case.image_ch[slot]
            res = bytes.fromhex(s['unknown_hex']) if s['unknown_hex'] else None
            buf[o:o + CR_SIZE] = encode_doc(spec, CR, s['rec'], res)
        elif slot in case.image_stale:
            buf[o:o + CR_SIZE] = encode_doc(spec, CR, case.image_stale[slot])
        else:
            buf[o:o + CR_SIZE] = b'\xff' * CR_SIZE
    ho = g.img('home')
    for i, h in enumerate(case.image_home):
        res = bytes.fromhex(h['unknown_hex']) if h['unknown_hex'] else None
        buf[ho + i * CR_SIZE:ho + (i + 1) * CR_SIZE] = encode_doc(spec, CR, h['rec'], res)
    used_freqs = {sl: v['rec']['freq_hz'] for sl, v in case.image_ch.items()}
    info = {'memory_info': case.memory_info, 'used': sorted(list(case.image_ch) + list(case.extra_bits.get('used', []))),
            'scan_skip': sorted([sl for sl, v in case.image_ch.items() if v['scan_skip']] + list(case.extra_bits.get('scan_skip', []))),
            'mgrp': sorted([sl for sl, v in case.image_ch.items() if v['mgrp']] + list(case.extra_bits.get('mgrp', []))),
            'vendor': {'adms19': {'mem_ch_info': {'derived_bits': mf.derived_bits(used_freqs)}}}}
    mi = g.img('mem_ch_info')
    buf[mi:mi + INFO_SIZE] = mf.encode_mem_ch_info(dd, info)

    def put_recs(base, recs):
        for i, rec in recs.items():
            buf[base + i * CR_SIZE:base + (i + 1) * CR_SIZE] = encode_doc(spec, CR, rec)
    for key in ('vfo_a', 'vfo_b'):
        base = g.img('band_stack') + spec.fkey['ftx1.band_stack.' + key]['offset']
        put_recs(base, {i: r for (k, i), r in case.band_stack.items() if k == key})
    put_recs(g.img('pmg') + spec.fkey['ftx1.pmg.channels']['offset'], case.pmg_img)
    put_recs(g.img('qmb') + spec.fkey['ftx1.qmb.channels']['offset'], case.qmb_img)
    put_recs(g.img('vfo') + spec.fkey['ftx1.vfo.work_channels']['offset'], case.vfo_img)
    st = g.img('status_old' if case.layout == 'old' else 'status_head_new') + spec.fkey['ftx1.status.band_memory']['offset']
    put_recs(st, case.status_img)
    # rs copies of the record areas (the program refreshes them only from a radio read)
    put_recs(g.rs('qmb'), case.qmb_rs)
    put_recs(g.rs('vfo') + spec.fkey['ftx1.vfo.work_channels']['offset'], case.vfo_rs)
    put_recs(g.rs('status') + spec.fkey['ftx1.status.band_memory']['offset'], case.status_rs)


# ================================================================================================ the cases
FACTORY_SETTINGS = {'01-03-16': 100, '01-03-17': 500, '01-03-18': 12, '01-03-19': 100}   # repeater shifts: 100 kHz, 500 kHz, 600 kHz, 5 MHz


def home_entries(zero=False):
    out = []
    for f, mode in mf.HOME_DEFAULTS:
        if zero:
            out.append({'rt': {}, 'modes': None, 'clar': 0, 'df_res': None})
        else:
            out.append({'rt': default_rt(name='', rx=f, tx=f, mode=mode), 'modes': default_modes(), 'clar': 0, 'df_res': None})
    return out


def base_case(name, layout, **kw):
    c = RtCase(name, layout, **kw)
    c.home = home_entries()
    c.settings = dict(FACTORY_SETTINGS)
    return c


def case_empty():
    c = RtCase('empty', 'new', state='NEWIMAGE-')
    c.home = home_entries(zero=True)
    return c


def fill_basic(c):
    c.ch(0, 'ALPHA', 145500000, tone_mode='ENC', ctcss_enc=12)
    c.rpt(1, 'BRAVO 2', 145600000, 600000, minus=True, tone_mode='TSQ', ctcss_enc=8)
    c.ch(2, 'ARS ONE', 145700000, tx=145100000, direction='ARS', offset=600000)
    c.ch(3, 'HF', 14200000, mode='USB')
    c.rpt(4, 'UHF OUT', 438675000, 5000000, minus=False)
    c.ch(9, 'COMMENT', 7100000, mode='LSB', comment='made-up comment')
    c.ch(999, 'PMS LOW', 144000000)
    c.ch(1000, 'PMS HIGH', 146000000)
    c.ch(1099, 'FIVE USB', 5332000, mode='USB')
    c.ch(1114, 'EMG', 5167500)
    c.memory_info = {'vfo_l_ch_no': 5, 'vfo_r_ch_no': 9}
    c.img(0, 'IMG ALPHA', 145500000, mgrp=True, tone='ENC', ctcss_hz='100.0')
    c.img(1, 'IMG BRAVO', 433500000, scan_skip=True, rpt='-', tone='TSQ', ctcss_hz='88.5')
    c.img(999, 'IMG PMS', 144000000)
    c.img(1114, 'IMG EMG', 5167500)
    for k in range(3):
        c.img(1115 + k, 'WX %d' % (k + 1), 162400000 + 25000 * k, mode='FM-N')


def case_basic_old():
    c = base_case('basic_old', 'old')
    fill_basic(c)
    return c


def case_basic_new():
    c = base_case('basic_new', 'new')
    fill_basic(c)
    return c


def case_padded_old():
    """An old-layout document that the new program re-saved: 559,460 bytes, the marker still at the old position."""
    c = base_case('padded_old', 'old', tail=TOTAL['new'] - TOTAL['old'])
    fill_basic(c)
    return c


def case_country_us():
    """The same kind of document converted with another RadioCountry (US): ARS tables differ, so the directions do."""
    c = base_case('country_us', 'new')
    c.country = 1
    c.ch(0, 'ARS US', 145300000, tx=144700000, direction='ARS', offset=600000)
    c.ch(1, 'ARS EU ONLY', 145700000, tx=145100000, direction='ARS', offset=600000)
    c.rpt(2, 'RPT PLUS', 146000000, 600000, minus=False)
    c.rpt(3, 'RPT MINUS', 146800000, 600000, minus=True)
    c.rpt(4, 'UK ONLY', 433100000, 1600000, minus=False)
    c.ch(5, 'SIMPLEX', 145500000)
    return c


def case_categories():
    c = base_case('categories', 'new')
    for i, slot in enumerate([0, 998, 999, 1000, 1097, 1098, 1099, 1113, 1114]):
        c.ch(slot, 'CAT %d' % slot, 7000000 + 1000000 * i, mode='LSB' if i % 2 else 'USB')
    for slot in (1, 500, 997, 1050):                       # unused slots that keep stale content
        c.stale[slot] = {'rt': default_rt(name='STALE %d' % slot, rx=7050000 + slot, tx=7050000 + slot, mode='LSB')}
    for i in (0, 44, 45, 89):
        c.vfo[i] = default_rt(name='VFO %s%d' % ('AB'[i // (VFO_COUNT // 2)], i % (VFO_COUNT // 2) + 1), rx=14000000 + 10000 * i, tx=14000000 + 10000 * i, mode='USB')
    c.vfo[3] = default_rt(name='VFO STALE', rx=7000000, tx=7000000, mode='LSB', used=0)
    for i in (0, 4):
        c.pmg_rs[i] = {'rt': default_rt(name='PMG %d' % i, rx=145000000 + i * 25000, tx=145000000 + i * 25000, mode='FM'),
                       'modes': default_modes(), 'clar': 0, 'df_res': None}
    for i, slot in enumerate([0, 998, 999, 1000, 1097, 1098, 1099, 1113, 1114, 1115, 1124]):
        c.img(slot, 'IMG %d' % slot, 7000000 + 1000000 * i)
    return c


def case_values():
    spec = env('new')[0]
    c = base_case('values', 'new')
    slot = [0]

    def add(name, rx, **kw):
        c.ch(slot[0], name, rx, **kw)
        slot[0] += 1
    for v, nm in spec.enum_val['ftx1_rt.mode'].items():
        add('MODE %d' % v, 7000000 + 100000 * v, mode=v)
    add('MODE 40', 7000000, mode=40)
    for v in range(15):
        add('TONE %d' % v, 145000000, tone_mode=v, ctcss_enc=v + 1, dcs_low=v)
    add('TONE 20', 145000000, tone_mode=20)
    add('TONE 31', 145000000, tone_mode=31)
    for ct in (0, 49, 50, 77, 255):
        add('CTCSS %d' % ct, 145100000, tone_mode='TSQ', ctcss_enc=ct)
    for ct in (0, 1, 49, 50, 255):
        add('DEC %d' % ct, 145100000, tone_mode='TSQ', ctcss_dec=ct)
    for dc in (0, 103, 104, 255):
        add('DCS %d' % dc, 145200000, tone_mode='DCS', dcs_low=dc)
    for hi in (1, 2, 3):
        add('DCS HIGH %d' % hi, 145200000, tone_mode='DCS', dcs_low=7, dcs_high=hi, dcs_rx_high=hi, dcs_polarity=hi)
    # directions: simplex, minus/plus with the band shift, with another offset (split), ARS in and out of its table
    add('SIMPLEX', 145500000, direction=0)
    add('MINUS', 145600000, tx=145000000, offset=600000, direction=1)
    add('PLUS', 145600000, tx=146200000, offset=600000, direction=2)
    add('MINUS ODD', 145600000, tx=145100000, offset=500000, direction=1)
    add('PLUS ODD', 145600000, tx=146100000, offset=500000, direction=2)
    add('DUP MINUS', 145600000, tx=145000000, offset=600000, direction=3)
    add('DUP PLUS', 145600000, tx=146200000, offset=600000, direction=4)
    add('SPLIT', 145500000, tx=147500000, direction=5)
    add('ARS IN', 145700000, tx=145100000, offset=600000, direction=6)
    add('ARS UHF', 438800000, tx=431200000, offset=7600000, direction=6)
    add('ARS OUT', 145500000, tx=145500000, offset=0, direction=6)
    add('ARS OUT MINUS', 145500000, tx=145000000, offset=600000, direction=6)
    add('ARS OUT PLUS', 145500000, tx=146000000, offset=600000, direction=6)
    add('NO TX', 145500000, direction=7)
    add('DIR 9', 145500000, direction=9)
    add('REV', 145500000, direction=0, reverse=True)
    add('MINUS 430', 438500000, tx=433500000, offset=5000000, direction=1)
    add('MINUS 50', 51000000, tx=50500000, offset=500000, direction=1)
    add('MINUS 28', 29600000, tx=29500000, offset=100000, direction=1)
    add('PLUS NO BAND', 12000000, tx=12100000, offset=100000, direction=2)
    for v in range(4):
        add('SKIP %d' % v, 145300000, skip=v)
    for v in range(4):
        add('IPO %d' % v, 14000000, ipo=v)
    add('FLAGS', 14100000, att=True, tuner=True, sdx=True, digi_nar=True, pkt_nar=True, rtty_nar=True, cw_nar=True,
        ssb_nar=True, tx_clar=True, rx_clar=True, mgrp=True)
    add('DNR NB', 14150000, dnr=10, nb=10)
    add('DNR NB MAX', 14160000, dnr=15, nb=15)
    add('DGID', 145300000, dg_id_rx=99, dg_id_tx=0)
    add('DGID 2', 145310000, dg_id_rx=0, dg_id_tx=99)
    add('RPT FREQ', 145310000, rpt_freq=12345)
    # names and comments
    add('ABCDEFGHIJKLMNO', 7170000)
    add('ABCDEFGHIJKL', 7171000)
    add('TRAILING   ', 7172000)
    add('ÄÖÜß°', 7173000)
    add('Ω€', 7174000)
    add('', 7175000)
    add('COMMENT 81', 7176000, comment='0123456789' * 8 + 'x')
    add('COMMENT UTF', 7177000, comment='äöü€ – made up')
    # every RT-only value
    add('RT BOOLS', 7180000, show_alpha=True, tx_inhibit=True, offset_reverse=True, clock_shift=True, tx_narrow=True,
        reverse=True, half_deviation=True, pager_enable=True, auto_step=True)
    add('RT INTS', 7181000, offset=12345, dcs_polarity=15, dcs_rx_high=3, packet_speed=7, step=127, ani=255, tx_power=15,
        dtmf=15, pager_type=255, pager_channel=255, pager_code=255, banks=0xFFFFFF, channel_index=65535, bank=0xFFFFFFFF,
        bank_channel_number=0xFFFFFFFF, icon=63, latlng_position=3, tx_step=63)
    add('RT ZERO', 7182000, bank=0, bank_channel_number=0, tx_power=0)
    # filter records: widths, AGC, shifts, contour, clarifier
    add('FILTERS', 7190000, clar=1234, df={'SSB__agc': 'SLOW', 'SSB__width_hz': 4000, 'SSB__shift_hz': -1200, 'SSB__cont': True,
                                           'SSB__cont_hz': 3200, 'CW__apf': True, 'CW__width_hz': 50, 'CW__shift_hz': 1200,
                                           'RTTY__notch': True, 'RTTY__notch_hz': 10, 'DATA__dnf': True, 'AM__agc': 'MID',
                                           'AM__cont_hz': 10, 'FM__agc': 'AUTO', 'FM__bkin': True})
    # USB and FM on a 5 MHz slot and in the memory range
    add('USB MEM', 14300000, mode='USB')
    # 5 MHz channels: the USB shift of 1.5 kHz
    slot[0] = 1099
    add('FIVE FM', 5330500, mode='FM')
    add('FIVE USB', 5332000, mode='USB')
    add('FIVE USB 2', 5346500, mode='USB', direction=0)
    for k in range(3):
        c.img(1115 + k, 'WX %d' % (k + 1), 162400000 + 25000 * k, mode='FM-N')
    return c


_ENV = {}


def env(layout):
    """(Spec, Menu) for a layout, built once."""
    if layout not in _ENV:
        dd = mf.Dictionary(layout=layout)
        menu_doc = json.loads((mf.ROOT / 'spec' / 'dictionary' / 'menu_ftx1.json').read_text(encoding='utf-8'))
        _ENV[layout] = (Spec(dd), Menu(menu_doc))
    return _ENV[layout]


def pick_value(menu, m, flip):
    """A valid non-default value of a menu item (None when the item has no value to pick)."""
    v = m['v']
    t = v['type']
    if m['enc'] == 'text':
        return 'TEXT %d' % (m['it'].get('number', 0) % 10) if v.get('chars', 8) >= 8 else 'AB'[:v.get('chars', 2)]
    if t == 'int':
        cand = [v['max'], v['min'] + (v.get('step', 1) if v['max'] > v['min'] else 0)]
        x = cand[flip % 2]
        return int(x) if x == int(x) else x
    if t == 'enum':
        vals = v['values']
        return vals[-1]['value'] if flip % 2 else vals[min(1, len(vals) - 1)]['value']
    if t == 'code':
        return v['max'] if flip % 2 else v['min'] + 1
    return None


def case_settings():
    c = base_case('settings', 'old')
    c.settings = {}                        # shifts stay at 0: the program replaces them by its factory values on opening
    menu = env('old')[1]
    n = 0
    skipped = []
    for m in menu.items:
        if m['key'] in ('01-03-16', '01-03-17', '01-03-18', '01-03-19'):
            continue
        x = pick_value(menu, m, n)
        n += 1
        if x is None:
            skipped.append(m['key'])
            continue
        try:
            raw = menu.encode(m, x)
        except (GeneratorError, KeyError, ValueError):
            skipped.append(m['key'])
            continue
        shown, val, _ = menu.decode(m, raw)
        if not shown or val != x:
            skipped.append(m['key'])
            continue
        c.settings[m['key']] = x
    c.settings.update({'01-03-16': 300, '01-03-17': 900, '01-03-18': 24, '01-03-19': 200})
    # a few values that the menu cannot show stay raw: out of range, unknown enum code, non-printable text
    spec = env('old')[0]
    bad = {'01-01-01': b'\x7f', '01-01-04': b'\xff', '01-03-26': b'\x63', '02-02-03': b'\xff', 'VG': b'\xfa', 'PL': b'\xc8'}
    for key, raw in bad.items():
        m = menu.by_key.get(key)
        if m is None:
            continue
        c.settings.pop(key, None)
        for cell in m['rs']:
            c.patches.append(('rs', cell['offset'], raw[:cell['size']].ljust(cell['size'], b'\0')))
        for cell in m['img']:
            c.patches.append(('img', cell['offset'], raw[:cell['size']].ljust(cell['size'], b'\0')))
    # image copy differs from the RT copy
    for key in ('01-01-02', '01-01-08', '03-01-03'):
        m = menu.by_key.get(key)
        if m is not None and key in c.settings:
            c.settings_img[key] = pick_value(menu, m, n + 1) if pick_value(menu, m, n + 1) != c.settings[key] else pick_value(menu, m, n)
    c.settings_img['01-01-01'] = -3
    # function settings (their own CAT commands)
    for key in ('DA.lcd_contrast', 'PL', 'KR', 'KS', 'KP', 'SD', 'SS00', 'VX', 'VG'):
        m = menu.by_key.get(key)
        if m is not None and m['dk']:
            x = pick_value(menu, m, 1)
            if x is not None:
                c.settings[key] = x
    if 'KS' in menu.by_key:
        c.settings_img['KS'] = menu.decode(menu.by_key['KS'], menu.encode(menu.by_key['KS'], 10))[1]
    # fields outside the menu, both copies; three differ
    loc = Geo(spec, 'old').locate('rs')
    for dk, (f, base) in loc.items():
        c.other[dk] = other_value(f, 3)
    for dk in ('other.menu_radio.dtmfdelay', 'other.pmg.pmgcount', 'other.text_message.keyertext'):
        f = loc[dk][0]
        c.other_img[dk] = other_value(f, 9)
    fill_basic(c)
    return c


def other_value(f, seed):
    """A made-up value for an 'other' field (document form)."""
    t = f['type']
    cnt = f.get('count')
    if t == 'ascii':
        chars = f['chars']
        word = 'T%d' % seed
        if cnt:
            return [('%s%d' % (word, i))[:chars] for i in range(cnt)]
        return word[:chars]
    if t == 'u32be':
        return [(seed * 1000 + i * 10000) for i in range(cnt)]
    if cnt:
        return [(seed + i) % 256 for i in range(cnt)]
    return seed


def img_rec(name, freq, **kw):
    return mf.apply_overrides(mf.default_record(), dict(name=name, freq_hz=freq, **kw))


def case_image_blocks():
    c = base_case('image_blocks', 'new')
    fill_basic(c)
    for key, i, freq in (('vfo_a', 0, 1830000), ('vfo_a', 14, 433000000), ('vfo_a', 44, 440000000), ('vfo_b', 5, 14000000),
                         ('vfo_b', 44, 438000000)):
        c.band_stack[(key, i)] = img_rec('', freq, mode='USB' if freq < 30000000 else 'FM', rpt='-' if freq > 400000000 else 'SIMP')
    for i in range(5):
        c.pmg_img[i] = img_rec('PMG %d' % i, 145000000 + 25000 * i, tone='ENC', ctcss_hz='88.5')
    for i in (0, 1, 2, 9):
        c.qmb_img[i] = img_rec('QMB %d' % i, 7000000 + 100000 * i, mode='LSB')
    c.vfo_img[0] = img_rec('VFO A', 14250000, mode='USB')
    c.vfo_img[1] = img_rec('VFO B', 145500000, split=True, tx_freq_hz=145600000)
    c.status_img[0] = img_rec('BAND A', 7100000, mode='LSB')
    c.status_img[1] = img_rec('BAND B', 438500000, rpt='-')
    # the RT copies of the record areas differ from the radio's
    c.qmb_rs[0] = img_rec('RS QMB', 7040000, mode='CW-LSB')
    c.qmb_rs[1] = img_rec('RS QMB 2', 7041000, mode='CW-USB')
    c.vfo_rs[0] = img_rec('RS VFO', 3700000, mode='LSB')
    c.status_rs[1] = img_rec('RS BAND', 14100000, mode='USB')
    for i in range(5):
        c.pmg_rs[i] = {'rt': default_rt(name='PMG RS %d' % i, rx=146000000 + 25000 * i, tx=146000000 + 25000 * i, mode='FM'),
                       'modes': default_modes(), 'clar': 0, 'df_res': None}
    c.pmg_rs[2]['rt']['used'] = 0
    c.other['other.pmg.pmgcount'] = 3
    c.other['other.pmg.pmgdata'] = 3
    # image channels: group and skip flags, an unused slot with stale content, extra bits beyond the listed slots
    c.img(2, 'IMG SKIP', 144800000, scan_skip=True, mgrp=True)
    c.image_stale[40] = img_rec('IMG STALE', 145800000)
    c.extra_bits = {'scan_skip': [30], 'mgrp': [31, 1126], 'used': [1126]}
    c.image_home[1]['rec'] = img_rec('HOME 6M', 50500000, mode='USB')
    c.memory_info = {'vfo_l_ch_no': 999, 'vfo_r_ch_no': 65535}
    return c


def case_unknown_bits():
    spec = env('old')[0]
    g = Geo(spec, 'old')
    c = base_case('unknown_bits', 'old', state='OLDIMAGE-')
    all_unk, one_unk = {}, {}
    for f in spec.fields[DR]:
        if f['kind'] not in ('unknown', 'zero'):
            continue
        name = f['key'][len(DR) + 1:]
        if f.get('mask'):
            all_unk[name] = (1 << bin(int(f['mask'], 16)).count('1')) - 1
        else:
            all_unk[name] = bytes([0xA5]) * f['size']
    one_unk['unnamed_76_0x04'] = 1
    c.ch(0, 'UNK ALL', 145500000, **all_unk)
    c.ch(1, 'UNK ONE', 145600000, **one_unk)
    c.ch(2, 'PLAIN', 7100000, mode='LSB')
    fres = residual(spec, FR, b'\xff' * FR_SIZE)[:42]
    lone = bytearray(42)
    last = max(i for i, b in enumerate(fres) if b)
    lone[last] = fres[last] & -fres[last]
    c.ch(3, 'FILTER ALL', 7110000, df_res=fres.hex())
    c.ch(4, 'FILTER ONE', 7111000, df_res=bytes(lone).hex())
    c.ch(5, 'GARBAGE', 7120000)
    c.ch(6, 'SURROGATE', 7130000)
    c.stale[7] = {'rt': default_rt(name='STALE', rx=145600000, tx=145600000, mode='FM')}
    c.header = {'guid': bytes(range(16))}
    c.common = {'send_to_year_low': 233, 'send_to_month': 1, 'frequency_pairs': list(range(20)), 'extra': 1, 'cpu_type': 3,
                'save_use_setting_file': 1, 'send_use_setting_file': 1}
    # names and comments that do not survive a round trip through the document's text: bytes behind a terminator,
    # an unpaired surrogate
    P = c.patches.append
    P(('file', g.slot_off(5) + 15, 'AB\0CD'.encode('utf-16-le')))
    P(('file', g.slot_off(6) + 15, b'\x00\xd8A\x00'))
    P(('file', g.slot_off(6) + 133, b'\x01\xdcZ\x00'))
    # bytes in regions that are zero in every file seen, in the RT copy and in the image
    P(('file', g.r['dtmf']['offset'] + 10, bytes([1, 2, 3])))
    for name in ('unknown_0000', 'unknown_0100', 'unknown_2a7d', 'unknown_2c3d', 'qmb_active', 'unknown_2fb9', 'tuner',
                 'band_select', 'key', 'end_old'):
        key = 'rs_' + name
        r = g.r.get(key) or g.r['rs_end_old']
        P(('file', r['offset'], bytes([0x11])))
    for name in ('mgmt', 'adj', 'tuner', 'band_select', 'key'):
        P(('img', g.img_regions[name]['offset'] + 1, bytes([0x22, 0x33])))
    P(('img', g.img_regions['band_stack']['offset'] + 8010, bytes([7] * 4)))
    P(('img', g.img_regions['mem_ch_info']['offset'] + 427, bytes([0x81, 0x00, 0x01])))
    P(('img', g.img_regions['text']['offset'] + 100, bytes([9] * 3)))
    P(('img', g.img_regions['menu_radio']['offset'] + 266, bytes([5, 6])))
    P(('file', g.o_extra + 100, bytes([1, 2, 3])))
    # a tail that is not zero
    c.tail = 90
    P(('file', TOTAL['old'] + 5, bytes([1, 2, 3, 4])))
    # image side: unnamed bits of the 89-byte record
    um = residual(spec, CR, b'\xff' * CR_SIZE)
    c.img(0, 'IMG UNK ALL', 145500000, unknown_hex=um.hex())
    lone = bytearray(CR_SIZE)
    last = max(i for i, b in enumerate(um) if b)
    lone[last] = um[last] & -um[last]
    c.img(1, 'IMG UNK ONE', 433500000, unknown_hex=bytes(lone).hex())
    c.img(2, 'IMG PLAIN', 7100000, mode='LSB')
    return c


CASES = [case_empty, case_basic_old, case_basic_new, case_padded_old, case_categories, case_values, case_settings,
         case_image_blocks, case_unknown_bits, case_country_us]


# ================================================================================================ corpus output
def check_case_text(c):
    for slot, e in list(c.slots.items()) + list(c.stale.items()):
        for k in ('name', 'comment'):
            if k in e['rt']:
                CHECK_TEXT('%s slot %d %s' % (c.name, slot, k), e['rt'][k])
    for slot, s in c.image_ch.items():
        CHECK_TEXT('%s image slot %d name' % (c.name, slot), s['rec']['name'])


def build_case(c):
    """-> (file bytes, plain document, lossless document, info)."""
    check_case_text(c)
    spec, menu = env(c.layout)
    data = build(c, spec, menu)
    rd = Reader(spec, menu, data, c.country)
    plain = rd.export(lossless=False)
    lossless = rd.export(lossless=True)
    g = rd.g
    used = rd.used_slots()
    info = {'format': FORMAT, 'radio': 'FTX-1', 'layout': c.layout, 'file_size': len(data),
            'image_state': c.state, 'radio_specific_offset': g.o_rs, 'radio_specific_size': g.rs_size,
            'image_offset': g.o_img, 'image_length': IMAGE_SIZE[c.layout], 'tail_length': len(data) - g.o_tail,
            'slots_used': {k: sum(1 for s in used if g.category(s)[0] == k) for k in CATS[:4]},
            'vfo_used': sum(1 for i in range(VFO_COUNT) if data[g.r['vfo']['offset'] + i * DR_SIZE] & 1),
            'home_count': 5, 'image_slots_used': {k: len([1 for s in c.image_ch if g.category(s)[0] == k]) for k in CATS}}
    return data, plain, lossless, info
