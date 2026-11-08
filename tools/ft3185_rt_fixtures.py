"""RT Systems `.FT3185` documents for the FT-3185 conformance corpus (SPEC R8). Part of tools/ft3185_fixtures.py.

The file bytes are built from made-up document records (295 bytes each, the fields of ft3185_rt.document_record), the
RadioSpecific block, the DTMF memories and an embedded radio image. The expected radio document is the document run through
the vendor program's conversion into the radio's encoding (rules ft3185_rt_* of spec/dictionary/normalisation.json): each
document record becomes a 16-byte channel record plus name and flags, and that is decoded like an image. What the radio
entry does not say stays under vendor.rtsystems (RT-only values, residual bits, overrides against the inverse conversion).
"""
import base64
import copy
import hashlib
import json

import ft3185_fixtures as F
import make_fixtures as mf
from ft3185_fixtures import (CR, CR_SIZE, FBY, FIELDS, GeneratorError, ITEMS, MENU, REG, RULES, bcd_put, enum_out, get_doc, img_off, put_doc,
                             raw_get, raw_put, sha, slot_label, NMEM, NSLOT)

DR = 'ft3185_rt.document_record'
DR_SIZE = F.REC[DR]['size']
RS0 = REG['ft3185_rt.radio_specific']['offset']
TOTAL = 74113
O = {k.split('.', 1)[1]: v['offset'] for k, v in REG.items() if k.startswith('ft3185_rt.')}
O_IMG = O['image']
RS_PMG, RS_FLAGS, RS_SET, RS_PMGIMG, RS_WX = (O[k] for k in ('rs_pmg', 'rs_flags', 'rs_set_mode', 'rs_pmg_image', 'rs_wx_names'))
HDR = RULES['ft3185_rt_header']
CH = RULES['ft3185_rt_channel_fields']
DIRR, POWR, STEPR, TONER, MODER, DCSR = (RULES[k] for k in ('ft3185_rt_direction_offset', 'ft3185_rt_power', 'ft3185_rt_step', 'ft3185_rt_tone',
                                                              'ft3185_rt_mode', 'ft3185_rt_dcs'))
VK = RULES['ft3185_rt_vendor_only_keys']
RT_BOOL, RT_INT, RT_KEY = tuple(VK['flags']), tuple(VK['ints']), dict(VK['document_key'])
RESIDUAL_KEYS = ('unknown_hex', 'record_hex')
DERIVED = ('tx_hz', 'tx_derived_by')
DFLD = {f['key'][len(DR) + 1:]: f for f in FIELDS[DR]}
MARKERS = tuple(RULES['ft3185_rt_layout_detection']['markers'])
STEP_KHZ = {'5k': 5000, '6.25k': 6250, '9k': 9000, '10k': 10000, '12.5k': 12500, '15k': 15000, '20k': 20000, '25k': 25000, '30k': 30000,
            '50k': 50000, '100k': 100000}
MULTIPLE_OK = ('5k', '10k', '12.5k', '15k', '20k', '25k', '50k', '100k')       # step sizes the step-change test knows (rule channel_fields)


def g(rec, n):
    f = DFLD[n]
    return raw_get(f, rec)


def p(rec, n, v):
    raw_put(DFLD[n], rec, 0, v)


def utf16(rec, n):
    f = DFLD[n]
    return bytes(rec[f['offset']:f['offset'] + f['size']]).decode('utf-16-le', 'replace').split('\0')[0]


def put_utf16(rec, n, text):
    f = DFLD[n]
    b = text.encode('utf-16-le')
    if len(b) > f['size']:
        raise GeneratorError('%s: text too long' % n)
    rec[f['offset']:f['offset'] + f['size']] = b.ljust(f['size'], b'\0')


def new_record(**kw):
    rec = bytearray(DR_SIZE)
    for k, v in kw.items():
        if k in ('name', 'comment'):
            put_utf16(rec, k, v)
        else:
            p(rec, k, int(v) if isinstance(v, bool) else v)
    return rec


# ------------------------------------------------------------------------------------------------ conversion
def std_offset(rx):
    for r in DIRR['standard_offsets']:
        if r['low_hz'] <= rx <= r['high_hz']:
            return r['offset_hz']
    return 0


def rt_to_image(rec, home=False, substitute=True):
    """Document record -> (16 record bytes, 8 name bytes, flag dict) by the rules ft3185_rt_*."""
    m = bytearray(CR_SIZE)
    rx, off, direction = g(rec, 'rx'), g(rec, 'offset'), g(rec, 'direction')
    dmap = DIRR['to_image']['direction']
    d_img = dmap.get(str(direction), dmap['other'])
    word = g(rec, 'tx') if direction == DIRR['rt_numbers']['split'] else (off or (std_offset(rx) if substitute and rx else 0))
    step_name = F.ENUM_VAL['ft3185_rt.step'].get(g(rec, 'step'))
    size = STEP_KHZ[step_name] if step_name in MULTIPLE_OK else 5000
    step_change = int(rx % size != 0)
    narrow = MODER['to_image'].get(str(g(rec, 'mode')), MODER['to_image_default'])
    s_img = STEPR['to_image'].get(str(g(rec, 'step')), STEPR['to_image_default'])
    t_img = TONER['to_image'].get(str(g(rec, 'tone_mode')), TONER['to_image_default'])
    w_img = POWR['to_image'].get(str(g(rec, 'tx_power')), POWR['to_image_default'])
    m[0] = step_change << 1 | narrow << 2 | g(rec, 'clock_shift') << 3 | (0 if home else 1) << 5
    m[1] = DCSR['to_image'].get(str(g(rec, 'dcs_polarity')), DCSR['to_image_default'])
    m[2] = s_img | d_img << 4
    m[3] = t_img | w_img << 4
    m[4:8] = bcd_put(rx - rx % 10, 10, 4)
    m[8:12] = bcd_put(word - word % 10, 10, 4)
    m[12], m[13], m[14], m[15] = g(rec, 'ctcss_dec'), g(rec, 'ctcss_enc'), g(rec, 'rx_dcs_code'), g(rec, 'dcs_low')
    name = utf16(rec, 'name')
    if name:
        nb = bytearray(b'      ')
        i = 0
        for ch in name[:6]:
            if ord(ch) & 0xFF:
                nb[i] = ord(ch) & 0xFF
            i += 1
        name_b = bytes(nb) + b'\xff\xff'
    else:
        name_b = b'\xff' * 8
    flags = {'used': True, 'show_name': bool(g(rec, 'show_alpha')), 'scan_skip': bool(g(rec, 'skip') & 1), 'priority': False}
    return bytes(m), name_b, flags


def image_to_rt(m, name_b, used=True, skip=False, show=False):
    """Inverse conversion (radio -> document record) of the rules, used to find what the radio entry does not say."""
    rec = bytearray(DR_SIZE)
    m = bytes(m)
    rx = F.bcd_get(m[4:8], 10)
    word = F.bcd_get(m[8:12], 10)
    d_img = m[2] >> 4
    p(rec, 'used', int(used))
    p(rec, 'rx', rx)
    p(rec, 'offset', word)
    if d_img == 0:
        direction, tx = 0, rx
    elif d_img == 1:
        direction, tx = 1, rx - word
    elif d_img == 2:
        direction, tx = 2, rx + word
    elif d_img == 3:
        direction, tx = DIRR['rt_numbers']['split'], word
    else:
        direction, tx = 0, rx
    p(rec, 'direction', direction)
    p(rec, 'tx', tx & 0xFFFFFFFF)
    p(rec, 'mode', MODER['to_document'].get(str((m[0] >> 2) & 1), MODER['to_document_default']))
    p(rec, 'step', STEPR['to_document'].get(str(m[2] & 15), STEPR['to_document_default']))
    p(rec, 'tone_mode', TONER['to_document'].get(str(m[3] & 15), TONER['to_document_default']))
    p(rec, 'tx_power', POWR['to_document'].get(str(m[3] >> 4), POWR['to_document_default']))
    p(rec, 'clock_shift', (m[0] >> 3) & 1)
    p(rec, 'dcs_polarity', DCSR['to_document'].get(str(m[1] & 1), 0))
    p(rec, 'ctcss_dec', m[12])
    p(rec, 'ctcss_enc', m[13])
    p(rec, 'rx_dcs_code', m[14])
    p(rec, 'dcs_low', m[15])
    p(rec, 'show_alpha', int(show))
    p(rec, 'skip', int(skip))
    name_b = bytes(name_b)
    nm = '' if name_b[0] == 0xFF else ''.join('\0' if c == 0xFF else chr(c) for c in name_b[:6]).rstrip(' ')
    put_utf16(rec, 'name', nm)
    return rec


# ------------------------------------------------------------------------------------------------ legacy (RT-side) entries
def record_mask():
    size = DR_SIZE
    mask = [0] * size
    for f in FIELDS[DR]:
        if f['kind'] == 'decoded':
            if f.get('mask'):
                mask[f['offset']] |= int(f['mask'], 16)
            else:
                for i in range(f['size']):
                    mask[f['offset'] + i] = 0xFF
    return mask


MASK = record_mask()


def enum_name(key, raw):
    return F.ENUM_VAL[key].get(raw, raw)


def radio_name(rt_enum, radio_enum, raw):
    """The radio's name of a document value when the radio has that value, else the document's raw number."""
    n = F.ENUM_VAL[rt_enum].get(raw)
    if radio_enum == 'ft3185.tone_mode':             # the document tone numbers 0-11 and 14 have a name (rule ft3185_rt_tone)
        return n if raw in TONER['document_names'] else raw
    return n if n in F.ENUM_NAME[radio_enum] and n != 'SPLIT' else raw


def legacy(rec):
    """RT-side entry of a 295-byte document record."""
    gv = lambda n: g(rec, n)
    y = {'used': bool(gv('used')), 'scan_skip': gv('skip') == 1, 'name': utf16(rec, 'name'), 'freq_hz': gv('rx'), 'tx_freq_hz': gv('tx'),
         'mode': radio_name('ftx1_rt.mode', 'ft3185.mode', gv('mode')), 'rpt': radio_name('ftx1_rt.direction', 'ft3185.offset_dir', gv('direction')),
         'tone': radio_name('ftx1_rt.tone_mode', 'ft3185.tone_mode', gv('tone_mode')), 'ctcss_hz': enum_name('ftx1.ctcss', gv('ctcss_enc')),
         'ctcss_dec_hz': enum_name('ftx1.ctcss', gv('ctcss_dec')), 'dcs': enum_name('ftx1.dcs', gv('dcs_low')),
         'dcs_dec': enum_name('ftx1.dcs', gv('rx_dcs_code'))}
    rt = {}
    for k in RT_BOOL:
        if gv(k):
            rt[k] = True
    for k in RT_INT:
        if gv(k):
            rt[RT_KEY.get(k, k)] = gv(k)
    rf = gv('rpt_freq')                       # rule ft3185_rt_vendor_only_keys.pmg_source_row
    if rf:
        if not rf & 0xFFFF:
            rt['pmg_source_row'] = (rf >> 16 & 255) << 8 | rf >> 24
        else:
            rt['rpt_freq'] = rf
    if gv('skip') > 1:
        rt['skip_raw'] = gv('skip')
    comment = utf16(rec, 'comment')
    if comment:
        rt['comment'] = comment
    if rt:
        y['rt'] = rt
    res = bytes(b & ~MASK[i] & 0xFF for i, b in enumerate(rec))
    if any(res):
        y['unknown_hex'] = res.hex()
    rebuilt = bytearray(rec)
    put_utf16(rebuilt, 'name', y['name'])
    put_utf16(rebuilt, 'comment', comment)
    if bytes(rebuilt) != bytes(rec):
        y['record_hex'] = bytes(rec).hex()
    return y


def delta(base, act):
    if isinstance(base, dict) and isinstance(act, dict):
        out = {}
        for k, v in act.items():
            if k not in base:
                out[k] = v
            elif base[k] != v:
                out[k] = delta(base[k], v) if isinstance(v, dict) and isinstance(base[k], dict) else v
        for k in base:
            if k not in act:
                out[k] = None
        return out
    return act


def digest(r):
    c = {k: v for k, v in r.items() if k not in DERIVED}
    return hashlib.sha256(json.dumps(c, sort_keys=True, default=str).encode()).hexdigest()[:16]


def vendor_entry(head, d, r):
    d = copy.deepcopy(d)
    ov = {}
    res = {k: d.pop(k) for k in RESIDUAL_KEYS if k in d}
    if 'rt' in d and d['rt'] is None:
        d.pop('rt')
        ov['rt'] = None
        rt = {}
    else:
        rt = d.pop('rt', {}) or {}
    moved = {k: rt.pop(k) for k in ('offset', 'step', 'tx_power', 'dcs_polarity') if k in rt}
    if 'step' in moved and moved['step'] is not None:
        moved['step'] = F.ENUM_VAL['ft3185_rt.step'].get(moved['step'], moved['step'])
    if moved:
        ov['rt'] = moved
    ov.update(d)
    e = dict(head)
    if 'comment' in rt:
        e['comment'] = rt.pop('comment')
    if rt:
        e['rt'] = rt
    if res:
        e['residual'] = res
    if ov:
        e['radio_digest'] = digest(r)
        e['overrides'] = ov
    return e


def radio_entry_of(rec, head, kind):
    """Radio entry (document form) of a document record, and the vendor entry of what it does not say."""
    home = kind == 'home'
    m, nb, flags = rt_to_image(rec, home=home, substitute=True)
    with_name = kind in ('mem', 'home')
    r = dict(head)
    if kind in ('mem', 'home'):
        r.update(flags if kind == 'mem' else {'used': False, 'scan_skip': flags['scan_skip'], 'show_name': flags['show_name'], 'priority': False})
        if kind == 'mem':
            r = {**head, 'used': True, 'scan_skip': flags['scan_skip'], 'show_name': flags['show_name'], 'priority': False}
        r['name'] = F.name_doc(nb)
        if kind == 'home':
            r = {k: r[k] for k in ('index', 'used', 'scan_skip', 'show_name', 'priority', 'name')}
    r.update(F.ordered({}, F.with_tx(F.record_values(m))))
    # inverse
    used_inv = r.get('used', True)
    inv = image_to_rt(m, nb if with_name else b'\xff' * 8, used=used_inv, skip=r.get('scan_skip', False), show=r.get('show_name', False))
    d = delta(legacy(inv), legacy(rec))
    return r, d


# ------------------------------------------------------------------------------------------------ case model
class RtCase(F.Case):
    def __init__(self, name, state='READIMAGE'):
        super().__init__(name, 'rt')
        self.state = state
        self.mem = {}                          # slot -> record
        self.vfo = new_record()
        self.home = new_record()
        self.pmg = [new_record() for _ in range(5)]
        self.dtmf = [''] * 10
        self.arts = 0
        self.bclo = 0
        self.rs_img = F.base_image()
        self.pmg_image = bytearray(83)
        self.wx = [b'\xff' * 8] * 10
        self.stale = {}                        # absolute file offset -> bytes (unused-record content, reserved ranges)
        # every saved document, NEWIMAGE- included, carries the new, read-from and save steps; send_to stays zero
        self.common = {'new': (234, 10, 7, 12, 30, (6, 1, 19)),
                       'read_from': (234, 10, 7, 12, 31, (6, 1, 19)),
                       'save': (234, 10, 7, 12, 32, (6, 1, 19))}
        self.extra = {}

    def rec(self, slot, **kw):
        self.mem[slot] = new_record(used=True, **kw)

    def rs_setting(self, key, value):
        F.put_setting(ITEMS[key], self.rs_img, value)


def build_bytes(c):
    out = bytearray(TOTAL)
    # header
    h = out
    for f in FIELDS['ft3185_rt.header']:
        k = f['key'].split('.', 2)[2]
        if f['type'] == 'ascii':
            val = {'radio_name': HDR['radio_name'], 'radio_number': HDR['radio_number']}[k].encode('ascii')
            h[f['offset']:f['offset'] + f['size']] = val.ljust(f['size'], b'\0')
    vals = {'header_size': 94, 'file_version': HDR['file_version'], 'memory_offset': HDR['offsets']['memory'], 'memory_count': HDR['counts']['memory'],
            'memory_groups': HDR['groups']['memory'], 'limit_offset': HDR['offsets']['limit'], 'limit_count': HDR['counts']['limit'],
            'limit_groups': HDR['groups']['limit'], 'home_offset': HDR['offsets']['home'], 'home_count': HDR['counts']['home'],
            'home_groups': HDR['groups']['home'], 'vfo_offset': HDR['offsets']['vfo'], 'vfo_count': HDR['counts']['vfo'],
            'vfo_groups': HDR['groups']['vfo'], 'dtmf_offset': HDR['offsets']['dtmf'], 'dtmf_groups': HDR['groups']['dtmf'],
            'radio_specific_offset': HDR['offsets']['radio_specific']}
    for k, v in vals.items():
        raw_put(FBY['ft3185_rt.header.' + k], out, 0, v)
    out[93] = sum(out[:93]) & 255
    for slot in range(NSLOT):
        rec = c.mem.get(slot)
        base = O['memory'] + slot * DR_SIZE if slot < NMEM else O['limit'] + (slot - NMEM) * DR_SIZE
        if rec is not None:
            out[base:base + DR_SIZE] = rec
        elif slot in c.stale:
            out[base:base + DR_SIZE] = c.stale[slot]
    out[O['vfo']:O['vfo'] + DR_SIZE] = c.vfo
    out[O['home']:O['home'] + DR_SIZE] = c.home
    # common
    for step, at in (('new', 0), ('read_from', 9), ('save', 18)):
        if step in c.common:
            ny, nm, nd, nh, nmin, ver = c.common[step]
            b = O['common'] + at
            out[b:b + 5] = bytes([ny, nm, nd, nh, nmin])
            out[b + 5:b + 9] = bytes([ver[0], ver[1]]) + ver[2].to_bytes(2, 'little')
    b = O['common']
    out[b + 78 + 3] = 6                                    # StructVersion
    for i, t in enumerate(c.dtmf):
        d = O['dtmf'] + 33 * i
        out[d:d + len(t)] = t.encode('ascii')
    for i, r in enumerate(c.pmg):
        out[RS_PMG + i * DR_SIZE:RS_PMG + (i + 1) * DR_SIZE] = r
    out[RS_FLAGS], out[RS_FLAGS + 1] = c.arts, c.bclo
    base_set = F.BASES['image_set_mode']
    out[RS_SET:RS_SET + 112] = c.rs_img[base_set['offset']:base_set['offset'] + 112]
    out[RS_PMGIMG:RS_PMGIMG + 83] = c.pmg_image
    for i, w in enumerate(c.wx):
        out[RS_WX + 8 * i:RS_WX + 8 * i + 8] = w
    out[O['image_state']:O['image_state'] + 9] = c.state.encode('ascii')
    out[O_IMG:O_IMG + F.IMAGE_SIZE] = c.img
    for off, data in c.extra.items():
        out[off:off + len(data)] = data
    return bytes(out)


# ------------------------------------------------------------------------------------------------ the document
def decode_fields(data, rec, prefix):
    """Fields of a structure record by their doc_key below `prefix` (version parts joined)."""
    out = {}
    parts = {}
    base = {'ft3185_rt.header': O['header'], 'ft3185_rt.common': O['common']}[rec]
    for f in FIELDS[rec]:
        k = f.get('doc_key')
        if not k or not k.startswith(prefix):
            continue
        k = k[len(prefix):]
        if f['type'] == 'ascii':
            v = bytes(data[base + f['offset']:base + f['offset'] + f['size']]).rstrip(b'\0').decode('ascii')
        elif f['type'] == 'bytes':
            v = bytes(data[base + f['offset']:base + f['offset'] + f['size']]).hex()
        elif f.get('count'):
            v = [int.from_bytes(data[base + f['offset'] + 2 * i:base + f['offset'] + 2 * i + 2], 'little') for i in range(f['count'])]
        else:
            v = raw_get(f, data, base)
        if 'doc_part' in f:
            parts.setdefault((k, f['doc_join']), {})[f['doc_part']] = v
        else:
            put_doc(out, k, v)
    for (k, join), ps in parts.items():
        put_doc(out, k, join.join(str(ps[i]) for i in sorted(ps)))
    return out


def vendor_set_mode(settings):
    r = RULES['ft3185_rt_image_set_mode']
    t = r['texts']
    out = {}
    for item in r['order']:
        if item == 'prg_keys':
            out[r['mic_keys']['name']] = [settings[k] for k in r['mic_keys']['items']]
            continue
        if item == 'function_list':
            label = {it['key']: it['name'] for it in MENU['items']}
            out['function_list'] = {k: label.get(v, v) for k, v in settings['function_list'].items()}
            continue
        v = settings['other'][item] if item in settings['other'] else settings[item]
        if item in r['booleans'] and v in ('OFF', 'ON'):
            v = v == 'ON'
        elif item in ('pag_cdr', 'pag_cdt') and isinstance(v, str):
            v = [int(x) for x in v.split('.')]
        elif isinstance(v, str):
            v = t['overrides'].get(item, {}).get(v) or vendor_text(v, t)
        out[r['names'][item]] = v
    return out


def vendor_text(v, t):
    import re
    if v in t['keep']:
        return v
    m = re.match(t['unit_spacing']['pattern'], v)
    if m:
        return '%s %s' % (m.group(1), t['unit_spacing']['units'][m.group(2)])
    return v.title() if t['title_case'] else v


def strip_split(v):
    return {k: x for k, x in v.items() if k not in ('split', 'tx_hz', 'tx_derived_by')}


def image_section(img, state):
    """vendor.rtsystems.image: the embedded image as far as it is not in the radio sections."""
    s = F.settings_doc(img)
    out = {'state': state, 'header': {'radio_id': bytes(img[:6]).decode('ascii'), 'region': img[6]},
           'set_mode': vendor_set_mode(s)}
    b59 = img[img_off('backup_arts')]
    out['arts_mode'] = bool(b59 & 2)
    out['backup_59_other'] = b59 & 0xFD
    out['dtmf'] = s['dt_mem']
    out['vfo'] = strip_split(F.record_values(img[img_off('vfo'):img_off('vfo') + CR_SIZE]))
    out['home'] = strip_split(F.record_values(img[img_off('home'):img_off('home') + CR_SIZE]))
    out['extra_info'] = F.extra_info(img)
    ch = []
    for slot in range(NSLOT):
        if img[F.info_off(slot)] & 1:
            e = F.slot_entry(img, slot, raw_name=True)
            e = {k: v for k, v in e.items() if k not in ('split', 'tx_hz', 'tx_derived_by')}
            items = list(e.items())
            items.insert(1, ('category', 'Normal' if slot < NMEM else 'PMS'))
            ch.append(dict(items))
    out['channels'] = ch
    out['unused_slot_records'] = F.unused_runs(img)
    pm = img_off('pmg')
    out['pmg_chan'] = [strip_split(F.record_values(img[pm + i * CR_SIZE:pm + (i + 1) * CR_SIZE])) for i in range(5)]
    d = F.pmg_doc(img)
    out['pmg_auto_scan'], out['pmg_count'], out['pmg_current'] = d['auto_scan'], d['count'], d['current']
    out['home_name'] = F.fixed_text(img[img_off('home_name'):img_off('home_name') + F.NAME_SIZE])
    hv = F.flag_values(img[img_off('home_info')])
    out['home_info'] = {'used': hv['used'], 'show_name': hv['show_name'], 'priority': hv['priority'], 'scan_skip': hv['scan_skip']}
    return out


def flag_int(v):
    return bool(v) if v in (0, 1) else v


def unknown_ranges(data):
    regs = []
    # the RadioSpecific copy of the set-mode block: the reserved ranges of the image block, shifted
    sm = F.BASES['image_set_mode']['offset']
    for name, a, b in F.undecoded_regions(prefix_names=True):
        if sm <= a < sm + 112:
            regs.append((name.replace('image:', 'rs:'), RS_SET + a - sm, RS_SET + b - sm))
    regs += [(n, a, b) for n, a, b in F.undecoded_regions(prefix_names=True, base=O_IMG)]
    regs.sort(key=lambda r: r[1])
    return F.unknown_list(data, regs)


def build_rt_case(c):
    data = build_bytes(c)
    img = data[O_IMG:O_IMG + F.IMAGE_SIZE]
    state = data[O['image_state']:O['image_state'] + 9].decode('ascii')
    doc = {'radio': F.RADIO, 'source': {'format': F.RT_FORMAT, 'file': {'size': len(data), 'sha256': sha(data)}, 'image_state': state}}
    channels, pms, vch = [], [], []
    used = []
    for slot in range(NSLOT):
        off = O['memory'] + slot * DR_SIZE if slot < NMEM else O['limit'] + (slot - NMEM) * DR_SIZE
        rec = bytes(data[off:off + DR_SIZE])
        if rec[0] & 1:
            used.append(slot)
            r, d = radio_entry_of(rec, {'slot': slot, 'number': slot_label(slot)}, 'mem')
            (channels if slot < NMEM else pms).append(r)
            if d:
                vch.append(vendor_entry({'slot': slot}, d, r))
    doc['channels'], doc['pms'] = channels, pms
    wx = F.wx_doc(img)
    doc['special'] = {'wx': wx}
    hrec = bytes(data[O['home']:O['home'] + DR_SIZE])
    hr, hd = radio_entry_of(hrec, {'index': 0}, 'home')
    doc['home'] = [hr]
    vrec = bytes(data[O['vfo']:O['vfo'] + DR_SIZE])
    vr, vd = radio_entry_of(vrec, {'index': 0}, 'vfo')
    doc['vfo'] = [vr]
    pm_ent, special = [], []
    for i in range(5):
        rec = bytes(data[RS_PMG + i * DR_SIZE:RS_PMG + (i + 1) * DR_SIZE])
        r, d = radio_entry_of(rec, {'index': i}, 'pmg')
        pm_ent.append(r)
        if d:
            special.append(vendor_entry({'index': i}, d, r))
    pi = data[RS_PMGIMG:RS_PMGIMG + 83]
    f = {x['key']: x for x in FIELDS['ft3185.pmg']}
    doc['pmg'] = {'auto_scan': enum_out(f['ft3185.pmg.auto_scan'], pi[80]), 'count': pi[81], 'current': pi[82], 'channels': pm_ent}
    # settings: the program's copy of the set-mode block, the document's DTMF memories, the ARTS byte
    tmp = bytearray(F.IMAGE_SIZE)
    sm = F.BASES['image_set_mode']
    tmp[sm['offset']:sm['offset'] + 112] = data[RS_SET:RS_SET + 112]
    for i in range(10):
        t = bytes(data[O['dtmf'] + 33 * i:O['dtmf'] + 33 * i + 33]).split(b'\0')[0].decode('ascii', 'replace')
        tmp[img_off('dtmf') + 16 * i:img_off('dtmf') + 16 * i + 16] = F.dtmf_bytes(t)
    settings = F.settings_doc(tmp)
    settings['other']['arts_enable'] = {0: 'OFF', 1: 'ON'}.get(data[RS_FLAGS], data[RS_FLAGS])
    doc['settings'] = settings
    # vendor section
    v = {'header': decode_fields(data, 'ft3185_rt.header', 'vendor.rtsystems.header.')['header'] if False else decode_fields(data, 'ft3185_rt.header', 'vendor.rtsystems.header.'),
         'common': decode_fields(data, 'ft3185_rt.common', 'vendor.rtsystems.common.'),
         'container': {'kind': 'RT Systems StdSystemData dump', 'total_size': len(data), 'image_state': state},
         'channels': vch, 'home': [], 'vfo': [], 'special_memories': special}
    if hd:
        v['home'].append(vendor_entry({'index': 0}, hd, hr))
    if vd:
        v['vfo'].append(vendor_entry({'index': 0}, vd, vr))
    items = []
    for slot in range(NSLOT):
        if slot not in used:
            off = O['memory'] + slot * DR_SIZE if slot < NMEM else O['limit'] + (slot - NMEM) * DR_SIZE
            items.append((slot, bytes(data[off:off + DR_SIZE]).hex()))
    v['unused_slot_records'] = [{'first_slot': a, 'count': n, 'record_hex': h} for a, n, h in F.runs(items)]
    rs_pmg = [strip_split(F.record_values(pi[i * CR_SIZE:(i + 1) * CR_SIZE])) for i in range(5)]
    v['rs'] = {'busy_carrier_lockout': flag_int(data[RS_FLAGS + 1]), 'pmg_chan': rs_pmg,
               'wx_names': [F.fixed_text(data[RS_WX + 8 * i:RS_WX + 8 * i + 8]) for i in range(10)]}
    v['image'] = image_section(img, state)
    v['unknown_hex'] = unknown_ranges(data)
    doc['vendor'] = {'rtsystems': v}
    lossless = copy.deepcopy(doc)
    lossless['vendor']['rtsystems']['rebuild'] = {
        'header_b64': base64.b64encode(bytes(data[:94])).decode('ascii'),
        'note': 'raw StdHeader; reused verbatim by the builder while the header fields above are unchanged'}
    info = {'format': F.RT_FORMAT, 'radio': F.RADIO, 'file_size': len(data), 'image_state': state, 'model_code': bytes(img[:6]).decode('ascii'),
            'slots_used': {'channels': len(channels), 'pms': len(pms)}, 'pmg_count': pi[81], 'vendor_entries': len(vch)}
    return data, doc, lossless, info


# ------------------------------------------------------------------------------------------------ cases
def pw(name):
    return {'Low': 0, 'Medium': 1, 'High': 2, 'Turbo': 7}[name]


def fm_rec(name, rx, tx=None, direction=0, offset=0, tone=0, ctcss=12, ctcss_dec=12, power=1, step=4, comment='', **kw):
    return new_record(used=True, name=name, rx=rx, tx=rx if tx is None else tx, direction=direction, offset=offset, mode=0, tone_mode=tone,
                      ctcss_enc=ctcss, ctcss_dec=ctcss_dec, tx_power=power, step=step, bank=255, comment=comment, **kw)


def base_rt(name, state):
    c = RtCase(name, state)
    c.img = F.base_image()
    return c


def fill_basic(c):
    c.mem[0] = fm_rec('CALL1', 145500000, comment='c0', show_alpha=True)
    c.mem[1] = fm_rec('RPT A', 145625000, tx=145025000, direction=1, offset=600000, tone=2, ctcss=17, ctcss_dec=17, power=2, comment='c1')
    c.mem[2] = fm_rec('RPT B', 145175000, tx=145775000, direction=2, offset=600000, power=0, skip=1)
    c.mem[3] = fm_rec('SPLIT', 145500000, tx=147500000, direction=5, power=7, step=3)
    c.mem[NMEM] = fm_rec('L0', 144000000)
    c.home = new_record(used=True, name='HOME', rx=145500000, tx=145500000, offset=600000, mode=0, tx_power=2, step=4, show_alpha=True, bank=255)
    c.dtmf[0] = '123A*#'
    c.arts = 1


def case_rt_basic():
    c = base_rt('basic', 'READIMAGE')
    fill_basic(c)
    c.img[F.rec_off(0):F.rec_off(0) + CR_SIZE] = F.encode_record({'freq_hz': 145500000, 'offset_hz': 600000, 'rpt': 'SIMP', 'step': '12.5k', 'tx_power': 'LOW2',
                                                                  'reference': 3})
    c.img[F.name_off(0):F.name_off(0) + 8] = F.name_bytes('CALL1')
    c.img[F.info_off(0)] = 7
    return c


def case_rt_new():
    c = base_rt('new', 'NEWIMAGE-')
    fill_basic(c)
    c.vfo = new_record(rx=145000000, tx=145000000, mode=0, bank=255)
    return c


def case_rt_values():
    c = base_rt('values', 'READIMAGE')
    k = 0
    for pwr in (0, 1, 2, 7, 3, 15):
        c.mem[k] = fm_rec('PWR%d' % pwr, 145000000 + 25000 * k, power=pwr)
        k += 1
    for st in (0, 1, 2, 8, 11, 5, 10):
        c.mem[k] = fm_rec('STP%d' % st, 145000000 + 6250 * k, step=st)
        k += 1
    for tm in (0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 14, 12):
        c.mem[k] = fm_rec('TON%d' % tm, 145000000 + 12500 * k, tone=tm, ctcss=3, ctcss_dec=40, dcs_low=7, rx_dcs_code=9)
        k += 1
    for pol in range(4):
        c.mem[k] = fm_rec('POL%d' % pol, 144000000 + 25000 * k, tone=3, dcs_polarity=pol, dcs_low=20, rx_dcs_code=21)
        k += 1
    for d, off in ((0, 0), (0, 600000), (1, 0), (1, 1600000), (2, 0), (3, 600000), (4, 0), (5, 0), (6, 600000), (7, 0)):
        c.mem[k] = fm_rec('DIR%d' % d, 145300000 + 25000 * k, direction=d, offset=off, tx=145300000 + 25000 * k + 7000 * (d == 5))
        k += 1
    c.mem[k] = fm_rec('LONG NAME 12345', 145100000, comment='a comment'); k += 1
    c.mem[k] = fm_rec('', 145100000); k += 1
    c.mem[k] = fm_rec('ÜBER', 145100000); k += 1
    c.mem[k] = fm_rec('lower', 145100000); k += 1
    r = fm_rec('NARROW', 145100000); p(r, 'mode', 3); c.mem[k] = r; k += 1
    r = fm_rec('AMODE', 145100000); p(r, 'mode', 1); c.mem[k] = r; k += 1
    c.mem[k] = fm_rec('SKIP2', 145100000, skip=2); k += 1
    c.mem[k] = fm_rec('FLAGS', 145100000, tx_inhibit=True, offset_reverse=True, tx_narrow=True, reverse=True, half_deviation=True,
                      pager_enable=True, auto_step=True, tx_clar=True, rx_clar=True, clock_shift=True, tx_step=4, banks=5, channel_index=3, ani=2,
                      icon=1, dtmf=3, pager_type=1, pager_channel=2, pager_code=3, bank_channel_number=7, packet_speed=2, dcs_rx_high=1,
                      latlng_position=2); k += 1
    r = fm_rec('UNKBITS', 145100000)
    r[70], r[73], r[76] = 1, 2, r[76] | 0x04
    r[109:113] = b'\x00\x00\x40\x42'
    c.mem[k] = r; k += 1
    c.mem[NMEM + 1] = fm_rec('U0', 146000000)
    c.stale[5 if 5 not in c.mem else 199] = bytes(DR_SIZE)
    sr = bytearray(DR_SIZE); sr[200] = 0x5A
    c.stale[199] = bytes(sr)
    c.vfo = new_record(rx=145000000, tx=145000000, bank=255)
    c.vfo[160] = 0x33                                            # stale non-zero byte in an unused record
    c.home = new_record(used=True, name='H', rx=145000000, tx=145000000, tx_power=1, step=3, direction=1, offset=0)
    c.pmg[0] = fm_rec('P1', 144500000, rpt_freq=10 << 24)                 # source row 10
    c.pmg[1] = fm_rec('P2', 144600000, direction=5, tx=146000000, power=7, step=9, rpt_freq=0x2C010000)   # source row 300
    c.pmg[3] = fm_rec('P4', 144800000, rpt_freq=0x12345678)               # the four bytes are not a row
    c.pmg[2] = new_record(rx=144700000, tx=144700000)
    return c


def case_rt_settings():
    c = base_rt('settings', 'READIMAGE')
    c.mem[0] = fm_rec('MENU', 145500000)
    for kk, vv in (('apo', '5.0H'), ('beep', 'HIGH'), ('ar_int', '1 MIN'), ('dtmf', 'AUTO'), ('dt_dly', '450MS'), ('mcgain', 'LOW'), ('prg_p1', 'HOME'),
                   ('prg_p4', 'WX-CH'), ('rpt_ars', 'ON'), ('scn_rsm', '10SEC'), ('tot', '5MIN'), ('wx_vol', 'MAX.VOL'), ('pag_cdr', '07.12'),
                   ('dtmf_selection', 2), ('memory_mode_list', 3), ('bclo', 'ON')):
        c.rs_setting(kk, vv)
    c.rs_setting('function_list', {'F1': 'home', 'F2': 'rpt_rev', 'F9': 'tx_pwr'})
    c.dtmf[0] = '0123456789ABCD*#'
    c.dtmf[1] = '12'
    c.dtmf[9] = '9'
    c.arts = 2
    c.bclo = 1
    c.pmg_image = bytearray(83)
    c.pmg_image[0:16] = F.encode_record({'freq_hz': 144800000, 'offset_hz': 600000, 'rpt': 'SIMP', 'tx_power': 'HIGH'})
    c.pmg_image[80:83] = bytes([1, 3, 1])
    c.wx = [b'\xff' * 8, bytes.fromhex('5758203120202020'), b'\xff' * 8, b'ABCDEF\xff\xff'] + [b'\xff' * 8] * 6
    c.img = F.base_image()
    c.img[img_off('reserved_1124')] = 0
    return c


CASES = [case_rt_basic, case_rt_new, case_rt_values, case_rt_settings]
