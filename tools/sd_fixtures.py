"""FTX-1 microSD files (MEM LIST and MENU saves): container codec, body assembly, document reader and the fixture cases (SPEC R8).

Called by tools/make_fixtures.py. For every case the generator writes under conformance/files/

    synthetic_ftx1_sd_<kind>_<case>.dat            the bytes
    synthetic_ftx1_sd_<kind>_<case>.json           expected radio document (plain)
    synthetic_ftx1_sd_<kind>_<case>.lossless.json  expected radio document (lossless; equal to the plain one, the document holds everything)
    synthetic_ftx1_sd_<kind>_<case>.info.json      expected `info` facts

Single source of truth: the banner template, the additive key, the checksum definition and the file kinds are the `codec` of the
format ftx1_sd in spec/dictionary/fields.json; the header values and the fill of the bytes that are not image data are its
`assembly`; which body bytes are a copy of which image region is `copy_of` of the regions of ftx1_sd_body. Nothing is
hand-written here except the cases (made-up values only) and the deflate writer of the verbatim byte runs.

Build path (a file from a radio image):  image -> body_from_image -> build_file
Read path   (a file to a document):      parse_file -> image_from_body -> document
Decode -> encode is the identity: build_file(kind, parse_file(data)['body'], version) == data.
"""
import base64
import json
import struct
import zlib

import make_fixtures as mf
import rt_convert as cv
import rt_fixtures as rf
from make_fixtures import GeneratorError

FORMAT = 'ftx1_sd'
BODY = 'ftx1_sd_body'
KINDS = ('memlist', 'menu')
CR = 'ftx1.channel_record'
CR_SIZE = rf.CR_SIZE
FIVE_MHZ_SLOT = 1099                       # first slot whose record is not in a MemList file


class SdError(GeneratorError):
    pass


# ---------------------------------------------------------------------------------------------- byte runs (zlib)

def _fixed_code(sym):
    """(code, nbits) of a literal/length symbol of the fixed Huffman table (RFC 1951 3.2.6)."""
    if sym < 144:
        return 0x30 + sym, 8
    if sym < 256:
        return 0x190 + sym - 144, 9
    if sym < 280:
        return sym - 256, 7
    return 0xC0 + sym - 280, 8


_LEN_BASE = [(257, 0, 3), (258, 0, 4), (259, 0, 5), (260, 0, 6), (261, 0, 7), (262, 0, 8), (263, 0, 9), (264, 0, 10),
             (265, 1, 11), (266, 1, 13), (267, 1, 15), (268, 1, 17), (269, 2, 19), (270, 2, 23), (271, 2, 27), (272, 2, 31),
             (273, 3, 35), (274, 3, 43), (275, 3, 51), (276, 3, 59), (277, 4, 67), (278, 4, 83), (279, 4, 99), (280, 4, 115),
             (281, 5, 131), (282, 5, 163), (283, 5, 195), (284, 5, 227)]


def zlib_runs(data):
    """A valid zlib stream (RFC 1950, one fixed-Huffman block of RFC 1951) for `data` that does not depend on any zlib
    implementation: a run of one repeated byte is a literal followed by distance-1 matches of up to 258 bytes. Same input,
    same bytes on every platform; any zlib decoder reads it."""
    bits, nbits, out = 0, 0, bytearray()

    def put(value, n, msb_first=False):
        nonlocal bits, nbits
        if msb_first:                                  # Huffman codes are packed starting with their most significant bit
            value = int(format(value, '0%db' % n)[::-1], 2)
        bits |= value << nbits
        nbits += n
        while nbits >= 8:
            out.append(bits & 0xFF)
            bits >>= 8
            nbits -= 8

    put(1, 1)                                          # final block
    put(1, 2)                                          # fixed Huffman
    i, n = 0, len(data)
    while i < n:
        b = data[i]
        put(*_fixed_code(b), msb_first=True)
        j = i + 1
        while j < n and data[j] == b:
            j += 1
        run = j - i - 1
        i = j
        while run >= 3:
            length = min(run, 258)
            if length == 258:
                code, extra, base = 285, 0, 258
            else:
                code, extra, base = next(x for x in reversed(_LEN_BASE) if x[2] <= length)
            put(*_fixed_code(code), msb_first=True)
            if extra:
                put(length - base, extra)
            put(0, 5, msb_first=True)                  # distance code 0 = distance 1
            run -= length
        for _ in range(run):
            put(*_fixed_code(b), msb_first=True)
    put(0, 7, msb_first=True)                          # end of block
    if nbits:
        put(0, 8 - nbits)
    return b'\x78\x01' + bytes(out) + struct.pack('>I', zlib.adler32(data) & 0xFFFFFFFF)


def sd_bytes(raw):
    """The document form of a run of bytes the file keeps verbatim (schema sd_bytes)."""
    raw = bytes(raw)
    if not any(raw):
        return {'length': len(raw), 'zero': True}
    return {'length': len(raw), 'sha256': rf.sha(raw), 'b64z': base64.b64encode(zlib_runs(raw)).decode('ascii')}


def bytes_of(doc):
    """The bytes of an sd_bytes document value."""
    if doc.get('zero'):
        return bytes(doc['length'])
    raw = zlib.decompress(base64.b64decode(doc['b64z']))
    if len(raw) != doc['length'] or rf.sha(raw) != doc['sha256']:
        raise SdError('sd_bytes: length or sha256 do not match the bytes')
    return raw


def count_leaves(d):
    return sum(count_leaves(v) if isinstance(v, dict) else 1 for v in d.values())


# ---------------------------------------------------------------------------------------------- the codec (spec data)

def crc_table(poly_normal):
    """Table of the reflected CRC-32 for the (normal form) polynomial of the spec data."""
    poly = int(format(poly_normal, '032b')[::-1], 2)
    table = []
    for n in range(256):
        c = n
        for _ in range(8):
            c = (c >> 1) ^ poly if c & 1 else c >> 1
        table.append(c)
    return table


class Codec:
    """The container rules of the format ftx1_sd, read from the dictionary."""

    def __init__(self, dd):
        fmt = dd.formats[FORMAT]
        c = fmt['codec']
        self.key = bytes.fromhex(c['obfuscation']['key_hex'])
        ck = c['checksum']
        if ck['kind'] != 'crc32' or not ck['reflected']:
            raise SdError('unsupported checksum definition')
        self.table = crc_table(int(ck['polynomial'], 16))
        self.init, self.xorout = int(ck['init'], 16), int(ck['xorout'], 16)
        self.salt = bytes.fromhex(ck['appended_hex'])
        b = c['banner']
        self.lines, self.width, self.blank_lines = b['lines'], b['line_width'], b['blank_lines']
        self.line_end, self.fill = bytes.fromhex(b['line_end_hex']), bytes.fromhex(b['fill_hex'])
        self.template = b['template']
        self.version = c['version']['value']
        self.kinds = {k['layout']: k for k in c['kinds']}
        self.by_name = {k['banner_name']: k['layout'] for k in c['kinds']}
        reg = dd.regions
        self.banner_size = reg['ftx1_sd.banner']['size']
        self.body_size = reg['ftx1_sd.body']['size']
        self.file_size = {lay['name']: lay['size'] for lay in fmt['layouts']}
        if self.banner_size != (self.width + len(self.line_end)) * self.lines:
            raise SdError('banner size does not fit lines x (width + line end)')

    def encrypt(self, plain):
        k, n = self.key, len(self.key)
        return bytes((b + k[i % n]) & 0xFF for i, b in enumerate(plain))

    def decrypt(self, enc):
        k, n = self.key, len(self.key)
        return bytes((b - k[i % n]) & 0xFF for i, b in enumerate(enc))

    def crc(self, enc):
        c = self.init
        for b in bytes(enc) + self.salt:
            c = self.table[(c ^ b) & 0xFF] ^ (c >> 8)
        return (c ^ self.xorout) & 0xFFFFFFFF

    def banner(self, name, version, crc):
        line = self.template.format(name=name, version=version, checksum='%08X' % crc).encode('ascii')
        if len(line) > self.width:
            raise SdError('banner line longer than %d characters' % self.width)
        blank = self.fill * self.width + self.line_end
        return blank * self.blank_lines + line + self.fill * (self.width - len(line)) + self.line_end

    def parse_banner(self, raw):
        """-> (name, version, checksum, canonical). SdError when line 9 does not have the shape of the template."""
        if len(raw) < self.banner_size:
            raise SdError('file shorter than the %d-byte banner' % self.banner_size)
        step = self.width + len(self.line_end)
        line = raw[(self.lines - 1) * step:self.lines * step]
        if line[-len(self.line_end):] != self.line_end:
            raise SdError('banner line 9 does not end with the line end')
        try:
            words = line[:-len(self.line_end)].decode('ascii').split()
        except UnicodeDecodeError:
            raise SdError('banner line 9 is not ASCII')
        if len(words) != 3 or not words[1].isdigit():
            raise SdError('banner line 9 is not "name version checksum"')
        try:
            crc = int(words[2], 16)
        except ValueError:
            raise SdError('banner checksum %r is not hexadecimal' % words[2])
        name, version = words[0], int(words[1])
        canonical = len(words[2]) == 8 and name in self.by_name and raw[:self.banner_size] == self.banner(name, version, crc)
        return name, version, crc, canonical

    def build_file(self, kind, body, version=None):
        """Plain body -> file bytes: the banner with the checksum of the obfuscated body, then the obfuscated body."""
        if len(body) != self.body_size:
            raise SdError('body must be %d bytes, got %d' % (self.body_size, len(body)))
        enc = self.encrypt(body)
        return self.banner(self.kinds[kind]['banner_name'], self.version if version is None else version, self.crc(enc)) + enc

    def parse_file(self, data, check_crc=True):
        """File bytes -> {kind, name, version, crc, body (plain), canonical}. SdError for what the radio refuses before
        it looks at the body: size, banner shape, checksum."""
        data = bytes(data)
        if len(data) != self.banner_size + self.body_size:
            raise SdError('size %d, expected %d' % (len(data), self.banner_size + self.body_size))
        name, version, crc, canonical = self.parse_banner(data)
        if name not in self.by_name:
            raise SdError('banner name %r is not a known kind' % name)
        enc = data[self.banner_size:]
        calc = self.crc(enc)
        if check_crc and calc != crc:
            raise SdError('checksum: banner %08X, computed %08X' % (crc, calc))
        return {'kind': self.by_name[name], 'name': name, 'version': version, 'crc': crc, 'computed': calc,
                'canonical': canonical, 'body': self.decrypt(enc)}


# ---------------------------------------------------------------------------------------------- the writer/reader

class Sd:
    """Everything about the SD files for one dictionary."""

    def __init__(self, dd=None):
        self.dd = dd or mf.Dictionary()
        self.spec, self.menu = rf.env('new')
        self.codec = Codec(self.dd)
        self.region = {r['key']: r for r in self.dd.fields_doc['regions']}
        asm = self.dd.formats[BODY]['assembly']
        self.asm = asm
        self.copies = {}
        for kind in KINDS:
            regs = [r for r in self.dd.fields_doc['regions']
                    if r['format'] == BODY and kind in r['layouts'] and r.get('copy_of')]
            self.copies[kind] = sorted(regs, key=lambda r: r['offset'])
        self.header = self.region[BODY + '.header']
        self.hf = {k: self.spec.fkey['%s.header.%s' % (BODY, k)] for k in ('body_type', 'version', 'reserved')}
        self.image_size = self.dd.image_size()
        self.cats = self.dd.categories()
        self.slots_in_file = sum(c[2] for c in self.cats if c[0] in ('normal', 'pms'))
        self.home_names = rf.HOME_NAMES

    # ---- assembling a body from an image (spec: format ftx1_sd_body, assembly)
    def image_offset(self, region):
        return self.region[region['copy_of']]['offset']

    def model_prefix(self, image):
        """The Menu prefix of an image: its model word, little-endian (file byte 0 = image 0x10A, byte 1 = image 0x109); the
        fallback of the assembly rule when both image bytes are 00 or ff."""
        pr = self.asm['menu']['prefix']
        at = pr['model_word_image_offset']
        hi, lo = image[at], image[at + 1]
        if hi in (0, 0xFF) and lo in (0, 0xFF):
            return bytes.fromhex(pr['fallback_hex'])
        return bytes([lo, hi])

    def body_from_image(self, kind, image, tail='memlist', prefix=None, version=None, reserved=None, notes=None):
        """The plain body the radio saves from `image` (>= the image size). `tail`: 'memlist' (the left-over buffer is the
        MemList body of the same image, the default of the assembly rule), 'zero', or the bytes themselves. `notes` collects
        what a builder reports (the length field the image held when it was not the required value)."""
        if len(image) < self.image_size:
            raise SdError('image must be %d bytes, got %d' % (self.image_size, len(image)))
        a = self.asm
        body = bytearray(self.codec.body_size)
        h = self.header['offset']
        struct.pack_into('<I', body, h + self.hf['body_type']['offset'], self.codec.kinds[kind]['body_type'])
        struct.pack_into('<I', body, h + self.hf['version']['offset'], a['header']['version'] if version is None else version)
        res = bytes.fromhex(a['header']['reserved_hex']) if reserved is None else bytes(reserved)
        body[h + self.hf['reserved']['offset']:h + self.hf['reserved']['offset'] + 8] = res
        for r in self.copies[kind]:
            io = self.image_offset(r)
            body[r['offset']:r['offset'] + r['size']] = image[io:io + r['size']]
        if kind == 'memlist':
            pad = self.region[BODY + '.pad']
            body[pad['offset']:pad['offset'] + pad['size']] = bytes.fromhex(a['memlist']['pad_fill_hex']) * pad['size']
        else:
            p = self.region[BODY + '.prefix']
            pre = self.model_prefix(image) if prefix is None else bytes(prefix)
            if len(pre) != p['size']:
                raise SdError('prefix must be %d bytes' % p['size'])
            body[p['offset']:p['offset'] + p['size']] = pre
            lf = self.region[BODY + '.length_field']
            want = bytes.fromhex(a['menu']['length_field']['value_hex'])
            parent = self.region[lf['parent']]
            src = bytes(image[self.image_offset(parent) + lf['offset'] - parent['offset']:][:lf['size']])
            if src != want and notes is not None:
                notes.append('length field: the image holds %s, written as %s' % (src.hex(), want.hex()))
            body[lf['offset']:lf['offset'] + lf['size']] = want
            t = self.region[BODY + '.tail']
            end = t['offset'] + t['size']
            if tail == 'memlist':
                body[t['offset']:end] = self.body_from_image('memlist', image)[t['offset']:end]
            elif tail != 'zero':
                if len(tail) != t['size']:
                    raise SdError('tail must be %d bytes' % t['size'])
                body[t['offset']:end] = tail
        return bytes(body)

    def image_from_body(self, kind, body):
        """A radio-image-sized buffer with the copies of the body written at their image offsets (the rest is zero)."""
        img = bytearray(self.image_size)
        for r in self.copies[kind]:
            io = self.image_offset(r)
            img[io:io + r['size']] = body[r['offset']:r['offset'] + r['size']]
        return img

    # ---- reading
    def u32(self, body, field):
        return struct.unpack_from('<I', body, self.header['offset'] + self.hf[field]['offset'])[0]

    def slot_offset(self, slot):
        for name, off, count, first in self.cats:
            if first <= slot < first + count:
                return off + (slot - first) * CR_SIZE
        raise SdError('slot %d out of range' % slot)

    def mem_ch_info(self, img):
        """(slot lists of the bitmaps by name, memory_info) of the MEM-CH INFO block of an image."""
        o = self.region['ftx1_image.mem_ch_info']['offset']
        info = bytes(img[o:o + self.dd.records['ftx1.mem_ch_info']['size']])
        bits, mi = {}, {}
        for f in self.spec.fields['ftx1.mem_ch_info']:
            if f['type'] == 'bitmap':
                raw = info[f['offset']:f['offset'] + f['size']]
                bits[f['doc_key'].rsplit('.', 1)[-1]] = [g for g in range(len(raw) * 8) if (raw[g >> 3] >> (g & 7)) & 1]
            elif f['type'] == 'u16be':
                mi[f['doc_key'].rsplit('.', 1)[-1]] = rf.raw_get(f, info)
        return bits, mi

    @staticmethod
    def _cut(a, b, skip):
        """[(a, b)] without the ranges of `skip`."""
        out = [(a, b)]
        for s, e in sorted(skip):
            nxt = []
            for x, y in out:
                if e <= x or s >= y:
                    nxt.append((x, y))
                else:
                    if x < s:
                        nxt.append((x, s))
                    if e < y:
                        nxt.append((e, y))
            out = nxt
        return out

    def other_fields(self, kind):
        """[(field, image offset of its record)] of the `other` fields of the blocks the kind copies, in body order."""
        out = []
        for r in self.copies[kind]:
            rk = r.get('record')
            if not rk or r.get('count') or rk not in self.spec.fields:
                continue
            for f in self.spec.fields[rk]:
                if f.get('doc_key', '').startswith('other.') and f['kind'] == 'decoded' and f['type'] != 'record':
                    out.append((f, self.image_offset(r)))
        return out

    def records(self, img, off, n):
        return [rf.radio_entry(self.spec, img[off + i * CR_SIZE:off + (i + 1) * CR_SIZE]) for i in range(n)]

    def unknown_hex(self, kind, img):
        """Undecoded bytes of the regions the file copies, as image-offset entries named by the doc_name of the region
        (the rule of the RT listing: zero runs of at least `min_zero_run` bytes are zero pieces)."""
        spans = []

        def add(name, a, b):
            if b <= a:
                return
            if spans and spans[-1][0] == name and spans[-1][2] == a:
                spans[-1][2] = b
            else:
                spans.append([name, a, b])

        for r in self.copies[kind]:
            name, io = r.get('doc_name'), self.image_offset(r)
            rk = r.get('record')
            # bytes named by a child region (the Menu length field) are not image data and are not listed
            skip = [(io + c['offset'] - r['offset'], io + c['offset'] - r['offset'] + c['size'])
                    for c in self.region.values() if c.get('parent') == r['key'] and kind in c['layouts']]
            put = lambda nm, a, b, skip=skip: [add(nm, x, y) for x, y in self._cut(a, b, skip)]
            if r['kind'] in ('unknown', 'zero') and not rk:
                put(name, io, io + r['size'])
            elif rk and rk not in rf.ENTRY_RECORDS and not r.get('count'):
                size = self.spec.recs[rk]['size']
                dec = [False] * size
                for f in self.spec.fields[rk]:
                    if f['kind'] == 'decoded':
                        for i in range(f['size']):
                            dec[f['offset'] + i] = True
                i = 0
                while i < size:
                    if not dec[i]:
                        j = i
                        while j < size and not dec[j]:
                            j += 1
                        put(name, io + i, io + j)
                        i = j
                    else:
                        i += 1
        out = []
        for name, a, b in spans:
            for off, ln, z in mf.segment(img, a, b, rf.MIN_ZERO_RUN):
                e = {'name': name, 'offset': off, 'length': ln}
                if z:
                    e['zero'] = True
                    e['sha256'] = rf.sha(bytes(ln))
                else:
                    e['unknown_hex'] = bytes(img[off:off + ln]).hex()
                out.append(e)
        return out

    def document(self, data, country=cv.TX_COUNTRY_WITHOUT_RECORD):
        """File bytes -> the radio document (plain; the lossless document is the same)."""
        f = self.codec.parse_file(data)
        kind, body = f['kind'], f['body']
        if self.u32(body, 'body_type') != self.codec.kinds[kind]['body_type']:
            raise SdError('banner names %s, the body type word says otherwise' % f['name'])
        img = self.image_from_body(kind, body)
        spec = self.spec
        out = {'radio': 'FTX-1', 'layout': 'new', 'source': {'format': FORMAT, 'file': {'size': len(data), 'sha256': rf.sha(data)}}}
        res = self.hf['reserved']['offset'] + self.header['offset']
        container = {'banner_version': f['version'], 'type': self.u32(body, 'body_type'), 'version': self.u32(body, 'version'),
                     'reserved_hex': body[res:res + 8].hex()}
        v = {'container': container}
        other = {}
        for fld, base in self.other_fields(kind):
            rf.put_doc(other, fld['doc_key'][len('other.'):], rf.doc_value(spec, fld, rf.raw_get(fld, img, base)))
        if kind == 'memlist':
            bits, mi = self.mem_ch_info(img)
            used = set(bits['used'])
            listed = [s for s in range(self.slots_in_file) if s in used]
            chans, pms = [], []
            for s in listed:
                cat = 'normal' if s < self.cats[0][2] else 'pms'
                idx = s if cat == 'normal' else s - self.cats[0][2]
                e = {'slot': s, 'number': mf.slot_label(cat, idx), 'used': True, 'scan_skip': s in bits['scan_skip'], 'mgrp': s in bits['mgrp']}
                o = self.slot_offset(s)
                e.update(rf.radio_entry(spec, img[o:o + CR_SIZE]))
                (chans if cat == 'normal' else pms).append(cv.add_tx(e, None, country))
            out['channels'], out['pms'] = chans, pms
            ho = self.region['ftx1_image.home']['offset']
            out['home'] = [cv.add_tx(dict({'band': self.home_names[i], 'index': i}, **rf.radio_entry(spec, img[ho + i * CR_SIZE:ho + (i + 1) * CR_SIZE])), None, country)
                           for i in range(5)]
            out['memory_info'] = {'vfo_l_ch_no': mi['vfo_l_ch_no'], 'vfo_r_ch_no': mi['vfo_r_ch_no']}
            po = self.region['ftx1_image.pmg']['offset'] + spec.fkey['ftx1.pmg.channels']['offset']
            out['pmg'] = [dict({'index': i}, **e) for i, e in enumerate(self.records(img, po, spec.fkey['ftx1.pmg.channels']['count']))]
            out['other'] = other
            derived = {k: x for k, x in bits.items() if k not in ('used', 'scan_skip', 'mgrp')}
            extra = {}
            for key in ('used', 'scan_skip', 'mgrp'):
                e = [s for s in bits[key] if s not in set(listed)]
                if e:
                    extra[key] = e
            mci = {'derived_bits': derived}
            if extra:
                mci['extra_bits'] = extra
            v['mem_ch_info'] = mci
            runs = []
            for s in range(self.slots_in_file):
                if s in used:
                    continue
                o = self.slot_offset(s)
                rec = bytes(img[o:o + CR_SIZE]).hex()
                if runs and runs[-1]['first_slot'] + runs[-1]['count'] == s and runs[-1]['record_hex'] == rec:
                    runs[-1]['count'] += 1
                else:
                    runs.append({'first_slot': s, 'count': 1, 'record_hex': rec})
            v['unused_slot_records'] = runs
            pad = self.region[BODY + '.pad']
            v['pad'] = sd_bytes(body[pad['offset']:pad['offset'] + pad['size']])
            out['vendor'] = {'sd_memlist': v}
        else:
            nested, sraw, fraw = {}, {}, {}
            for m in self.menu.items:
                raw = self.menu.gather(m['img'], lambda o, n: bytes(img[o:o + n]))
                shown, val, legacy = self.menu.decode(m, raw)
                if m['function']:
                    if shown:
                        rf.put_doc(nested, m['dk'][len('settings.'):], val)
                    else:
                        fraw[m['dk'][len('settings.function.'):]] = legacy
                elif shown:
                    rf.put_doc(nested, m['dk'][len('settings.'):], val)
                else:
                    sraw[m['key']] = legacy
            out['settings'] = nested
            qo = self.region['ftx1_image.qmb']['offset'] + spec.fkey['ftx1.qmb.channels']['offset']
            out['qmb'] = [dict({'index': i}, **e) for i, e in enumerate(self.records(img, qo, spec.fkey['ftx1.qmb.channels']['count']))]
            out['other'] = other
            p = self.region[BODY + '.prefix']
            v['prefix_hex'] = body[p['offset']:p['offset'] + p['size']].hex()
            lf = self.region[BODY + '.length_field']
            v['length_field_hex'] = body[lf['offset']:lf['offset'] + lf['size']].hex()
            if sraw:
                v['settings_raw'] = sraw
            if fraw:
                v['function_raw'] = fraw
            t = self.region[BODY + '.tail']
            v['tail'] = sd_bytes(body[t['offset']:t['offset'] + t['size']])
            out['vendor'] = {'sd_menu': v}
        out['unknown_hex'] = self.unknown_hex(kind, img)
        return out

    def info(self, data, doc):
        f = self.codec.parse_file(data)
        kind = f['kind']
        h = self.header
        info = {'format': FORMAT, 'radio': 'FTX-1', 'kind': kind, 'file_size': len(data),
                'banner': {'name': f['name'], 'version': f['version'], 'checksum': '%08X' % f['crc']},
                'body': {'offset': self.codec.banner_size, 'length': len(f['body']), 'type': self.u32(f['body'], 'body_type'),
                         'version': self.u32(f['body'], 'version')}}
        if kind == 'memlist':
            used = (doc['vendor']['sd_memlist']['mem_ch_info'].get('extra_bits') or {}).get('used', [])
            info['slots_used'] = {'normal': len(doc['channels']), 'pms': len(doc['pms'])}
            info['used_bits_without_record'] = len(used)
            info['pad_zero'] = bool(doc['vendor']['sd_memlist']['pad'].get('zero'))
        else:
            v = doc['vendor']['sd_menu']
            info['items_shown'] = count_leaves(doc['settings'])
            info['items_raw'] = len(v.get('settings_raw', {})) + len(v.get('function_raw', {}))
            info['tail_zero'] = bool(v['tail'].get('zero'))
        return info

    # ---- the cases' image side
    def locate_other(self):
        """doc_key -> (field, image offset of its record) for the `other` fields of every image block."""
        out = {}
        for r in self.region.values():
            if r['format'] != 'ftx1_image' or 'new' not in r['layouts']:
                continue
            rk = r.get('record')
            if not rk or r.get('count') or rk not in self.spec.fields:
                continue
            for f in self.spec.fields[rk]:
                dk = f.get('doc_key', '')
                if dk.startswith('other.') and f['kind'] == 'decoded' and f['type'] != 'record':
                    out[dk] = (f, r['offset'])
        return out

    def build_image(self, case):
        """The synthetic radio image of a case: channels (as the ADMS-19 cases), then the menu, text and record blocks."""
        image, _, _, _ = mf.build_image(self.dd, case.mf)
        image = bytearray(image)
        for key, value in case.settings.items():
            m = self.menu.by_key.get(key)
            if m is None:
                raise SdError('unknown menu item %r' % key)
            raw = self.menu.encode(m, value)
            pos = 0
            for cell in m['img']:
                image[cell['offset']:cell['offset'] + cell['size']] = raw[pos:pos + cell['size']]
                pos += cell['size']
        for key, raw in case.settings_raw.items():
            m = self.menu.by_key[key]
            pos = 0
            for cell in m['img']:
                image[cell['offset']:cell['offset'] + cell['size']] = raw[pos:pos + cell['size']].ljust(cell['size'], b'\0')
                pos += cell['size']
        loc = self.locate_other()
        for dk, value in case.other.items():
            if dk not in loc:
                raise SdError('unknown other field %r' % dk)
            f, base = loc[dk]
            rf.put_other(self.spec, image, f, base, value)
        for block, recs in (('pmg', case.pmg), ('qmb', case.qmb)):
            base = self.region['ftx1_image.' + block]['offset'] + self.spec.fkey['ftx1.%s.channels' % block]['offset']
            for i, rec in recs.items():
                rec, res = rec if isinstance(rec, tuple) else (rec, None)
                image[base + i * CR_SIZE:base + (i + 1) * CR_SIZE] = rf.encode_doc(self.spec, CR, rec, bytes.fromhex(res) if res else None)
        for off, raw in case.patches:
            image[off:off + len(raw)] = raw
        return bytes(image)

    def build_case(self, case):
        """-> (file bytes, plain document, lossless document, info)."""
        for slot, s in case.mf.slots.items():
            mf.check_text('slot %d name' % slot, s['rec']['name'])
        for blk in (case.pmg, case.qmb):
            for i, rec in blk.items():
                mf.check_text('record %d name' % i, (rec[0] if isinstance(rec, tuple) else rec)['name'])
        image = self.build_image(case)
        case.notes = []
        body = bytearray(self.body_from_image(case.kind, image, tail=case.tail, prefix=case.prefix, notes=case.notes))
        for off, raw in case.body_patches:
            body[off:off + len(raw)] = raw
        data = self.codec.build_file(case.kind, bytes(body), case.banner_version)
        doc = self.document(data)
        info = self.info(data, doc)
        return data, doc, json.loads(json.dumps(doc)), info


# ---------------------------------------------------------------------------------------------- the cases

class SdCase:
    def __init__(self, kind, name, mfcase=None):
        self.kind, self.name = kind, name
        self.mf = mfcase or mf.Case(name)
        self.settings = {}           # menu item key -> value (menu units)
        self.settings_raw = {}       # menu item key -> stored bytes the menu cannot show
        self.other = {}              # doc_key -> value of a field outside the menu
        self.pmg = {}                # index -> record document
        self.qmb = {}
        self.patches = []            # (image offset, bytes) written last into the image
        self.body_patches = []       # (body offset, bytes) written into the finished body
        self.tail = 'memlist'
        self.prefix = None
        self.banner_version = None
        self.notes = []              # what the builder reported while assembling (set by Sd.build_case)


def _ml(name, mfcase):
    return SdCase('memlist', name, mfcase)


def case_memlist_empty():
    return _ml('memlist_empty', mf.case_empty())


def case_memlist_basic():
    c = mf.Case('memlist_basic')
    c.ch(0, 'ALPHA', 145500000, mgrp=True, tone='ENC', ctcss_hz='100.0')
    c.ch(1, 'BRAVO 2', 433500000, scan_skip=True, rpt='-', tone='TSQ', ctcss_hz='88.5')
    c.ch(9, 'TEST', 7100000, mode='LSB')
    c.ch(999, 'PMS LOW', 144000000)
    c.ch(1000, 'PMS HIGH', 146000000)
    c.memory_info = {'vfo_l_ch_no': 5, 'vfo_r_ch_no': 9}
    return _ml('memlist_basic', c)


def case_memlist_categories():
    """Slots at every border of the categories. The 5 MHz, emergency and weather slots are used in the image but the file has no
    record for them: only their bits in the bitmaps are there (extra_bits)."""
    c = mf.Case('memlist_categories')
    for i, slot in enumerate([0, 998, 999, 1098, 1099, 1113, 1114, 1115, 1124]):
        c.ch(slot, 'CAT %d' % slot, 7000000 + 1000000 * i, scan_skip=slot in (998, 1099), mgrp=slot in (1098, 1124))
    c.stale[7] = mf.apply_overrides(mf.default_record(), {'name': 'STALE', 'freq_hz': 145600000})
    c.extra_bits = {'used': [1125, 1127], 'scan_skip': [30, 1126], 'mgrp': [31]}
    return _ml('memlist_categories', c)


def case_memlist_values():
    c = mf.case_values()
    c.name = 'memlist_values'
    return _ml('memlist_values', c)


def case_memlist_blocks():
    """HOME, PMG and the channel numbers carry non-default values."""
    c = mf.Case('memlist_blocks')
    c.ch(2, 'GROUP A', 145300000, mgrp=True)
    c.ch(3, 'SKIP B', 145350000, scan_skip=True, mgrp=True)
    c.ch(1050, 'PMS NOTE', 433000000)
    c.home[1] = {'rec': mf.apply_overrides(mf.default_record(), {'name': 'HOME 6M', 'freq_hz': 50500000, 'mode': 'USB'}), 'unknown_hex': None}
    c.home[3]['rec']['name'] = 'HOME 2M'
    c.memory_info = {'vfo_l_ch_no': 999, 'vfo_r_ch_no': 65535}
    sc = _ml('memlist_blocks', c)
    for i in range(5):
        sc.pmg[i] = mf.apply_overrides(mf.default_record(), {'name': 'PMG %d' % i, 'freq_hz': 145000000 + 25000 * i, 'tone': 'ENC', 'ctcss_hz': '88.5'})
    sc.other = {'other.pmg.pmgcount': 3, 'other.pmg.pmgdata': 3}
    return sc


def case_memlist_unknown_bits():
    dd = mf.Dictionary()
    c = mf.Case('memlist_unknown_bits')
    um = dd.unknown_mask('ftx1.channel_record')
    lone = bytearray(len(um))
    last = max(i for i, m in enumerate(um) if m)
    lone[last] = um[last] & -um[last]
    c.ch(0, 'UNK ALL', 145500000, unknown_hex=bytes(um).hex())
    c.ch(1, 'UNK ONE', 433500000, unknown_hex=bytes(lone).hex())
    c.ch(2, 'PLAIN', 7100000, mode='LSB')
    c.stale[7] = mf.apply_overrides(mf.default_record(), {'name': 'STALE', 'freq_hz': 145600000})
    sc = _ml('memlist_unknown_bits', c)
    sd = Sd(dd)
    pad = sd.region[BODY + '.pad']
    hdr = sd.header['offset'] + sd.hf['reserved']['offset']
    sc.body_patches = [(pad['offset'] + 5, bytes([0xA5, 0x5A, 0x01])), (hdr, bytes([1, 2, 3, 4, 5, 6, 7, 8]))]
    # non-zero bytes in zero ranges of the image blocks (the PMG header byte) and in the bitmaps' padding
    sc.patches = [(sd.region['ftx1_image.pmg']['offset'], bytes([0x11]))]
    return sc


def _menu(name, mfcase=None):
    return SdCase('menu', name, mfcase)


def case_menu_empty():
    c = _menu('menu_empty', mf.case_empty())
    c.tail = 'zero'
    return c


def case_menu_settings():
    """Every menu item with a value (alternating non-default values), a few the menu cannot show, and the left-over buffer
    holds the MemList body of the same image."""
    base = mf.Case('menu_settings')
    base.ch(0, 'ALPHA', 145500000, mgrp=True)
    base.ch(1, 'BRAVO 2', 433500000, scan_skip=True, rpt='-')
    base.ch(999, 'PMS LOW', 144000000)
    sc = _menu('menu_settings', base)
    sd = Sd()
    menu = sd.menu
    n = 0
    for m in menu.items:
        x = rf.pick_value(menu, m, n)
        n += 1
        if x is None:
            continue
        try:
            raw = menu.encode(m, x)
        except (GeneratorError, KeyError, ValueError):
            continue
        shown, val, _ = menu.decode(m, raw)
        if shown and val == x:
            sc.settings[m['key']] = x
    bad = {'01-01-01': b'\x7f', '01-01-04': b'\xff', '01-03-26': b'\x63', '02-02-03': b'\xff', 'VG': b'\xfa', 'PL': b'\xc8'}
    for key, raw in bad.items():
        if key in menu.by_key:
            sc.settings.pop(key, None)
            sc.settings_raw[key] = raw
    return sc


def case_menu_blocks():
    """QMB records, the text, preset and counter fields outside the menu, the tuner and band select blocks."""
    base = mf.Case('menu_blocks')
    base.ch(5, 'CHANNEL 6', 14250000, mode='USB')
    sc = _menu('menu_blocks', base)
    sd = Sd()
    for i in (0, 1, 2, 9):
        sc.qmb[i] = mf.apply_overrides(mf.default_record(), {'name': 'QMB %d' % i, 'freq_hz': 7000000 + 100000 * i, 'mode': 'LSB'})
    for f, _ in sd.other_fields('menu'):
        sc.other[f['doc_key']] = rf.other_value(f, 3)
    sc.settings = {'01-01-01': -3, 'DA.lcd_contrast': 12}
    sc.patches = [(sd.region['ftx1_image.band_select']['offset'], bytes([1, 0, 2]))]
    return sc


def case_menu_firmware():
    """A source image like a radio read of an older firmware: the model word is set (the prefix follows it), the length field
    position of the previous firmware generation holds 00 00 10 63 and the current position holds other bytes. The builder
    writes the required field at the current position whatever the image holds, and reports it."""
    base = mf.Case('menu_firmware')
    base.ch(0, 'ALPHA', 145500000)
    sc = _menu('menu_firmware', base)
    sd = Sd()
    lf = sd.region[BODY + '.length_field']
    cur = sd.image_offset(sd.region[lf['parent']]) + lf['offset'] - sd.region[lf['parent']]['offset']
    older = sd.asm['menu']['length_field']['positions'][2]['image_offset']
    sc.patches = [(sd.asm['menu']['prefix']['model_word_image_offset'], bytes([0x5A, 0x6B])),
                  (older, bytes.fromhex(sd.asm['menu']['length_field']['value_hex'])),
                  (cur, bytes([0x12, 0x34, 0x56, 0x78]))]
    sc.settings = {'01-01-01': 5}
    return sc


def case_menu_unknown_bits():
    """Unnamed bits of the records, non-zero bytes in the zero ranges, another prefix, and an arbitrary left-over buffer."""
    dd = mf.Dictionary()
    sd = Sd(dd)
    base = mf.Case('menu_unknown_bits')
    base.ch(0, 'ONE', 145500000)
    sc = _menu('menu_unknown_bits', base)
    um = dd.unknown_mask('ftx1.channel_record')
    sc.qmb[0] = (mf.apply_overrides(mf.default_record(), {'name': 'QMB UNK', 'freq_hz': 7100000}), bytes(um).hex())
    sc.qmb[1] = mf.apply_overrides(mf.default_record(), {'name': 'QMB ONE', 'freq_hz': 7110000})
    sc.prefix = bytes([0x12, 0x34])
    sc.tail = bytes((i * 7 + 3) & 0xFF if i % 5 == 0 else 0 for i in range(sd.region[BODY + '.tail']['size']))
    img = sd.region
    qmb = img['ftx1_image.qmb']['offset']
    sc.patches = [(qmb, bytes([0, 1])),                                                      # the QMB header bytes
                  (img['ftx1_image.tuner']['offset'] + 3, bytes([0x22])),                       # zero range
                  (img['ftx1_image.band_select']['offset'] + 2, bytes([0x33, 0x44])),
                  (img['ftx1_image.text']['offset'] + 100, bytes([9, 9, 9])),                   # zero bytes of the text block
                  (img['ftx1_image.menu_radio']['offset'] + 266, bytes([5, 6]))]                # unnamed menu bytes
    return sc


CASES = [case_memlist_empty, case_memlist_basic, case_memlist_categories, case_memlist_values, case_memlist_blocks,
         case_memlist_unknown_bits, case_menu_empty, case_menu_settings, case_menu_blocks, case_menu_firmware, case_menu_unknown_bits]
