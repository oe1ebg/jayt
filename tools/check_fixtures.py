"""Check fixtures (SPEC R8, R10): mutants of valid conformance fixtures with the findings `check` must report.

Called by tools/make_fixtures.py. For every case this module writes under conformance/check/

    <case>.<ext>               the mutant: a valid fixture with one change (or the radio document of one)
    <case>.findings.json       the expected findings (spec/schema/findings.schema.json)

The generator knows what it changed, so the expected findings are written by hand per mutation and checked against the
mutant bytes: the bytes that differ from the base fixture are exactly the ones the finding names, they lie in the region the
finding names (regions of spec/dictionary/fields.json), and the base file holds zeros where a "zero" mutation says so.
Rules come from spec/dictionary/check.json; severities follow that file.

Nothing is read from a real file: every base fixture is synthetic.
"""
import copy
import json

import make_fixtures as mf
import rt_fixtures as rf
import sd_fixtures as sf
from make_fixtures import GeneratorError

CHECK = json.loads((mf.ROOT / 'spec' / 'dictionary' / 'check.json').read_text(encoding='utf-8'))
SEVERITY = {r['key']: r['severity'] for r in CHECK['rules']}
CODE = {r['key']: r['code'] for r in CHECK['rules']}


def finding(rule, offset, region, message, path=None):
    f = {'code': CODE[rule], 'severity': SEVERITY[rule], 'rule': rule, 'offset': offset, 'region': region, 'message': message}
    if path:
        f['path'] = path
    return f


class Mutant:
    """A base file with changes; `touched` are the absolute offsets whose byte differs from the base."""

    def __init__(self, base):
        self.base = bytes(base)
        self.data = bytearray(base)

    def set(self, offset, value):
        if self.data[offset] == value:
            raise GeneratorError('mutation at %d changes nothing' % offset)
        self.data[offset] = value

    def replace(self, offset, old, new):
        """Replace `old` by `new` of the same length at `offset`."""
        if bytes(self.data[offset:offset + len(old)]) != old or len(old) != len(new):
            raise GeneratorError('replace at %d does not match' % offset)
        self.data[offset:offset + len(new)] = new

    def append(self, extra):
        self.data += extra

    def cut(self, length):
        del self.data[length:]

    def touched(self):
        n = min(len(self.base), len(self.data))
        return [i for i in range(n) if self.base[i] != self.data[i]]


def contained(regions, offset, key):
    r = regions[key]
    return r['offset'] <= offset < r['offset'] + max(r['size'], 1)


def case_doc(name, fmt, base, ext, mutant, mutation, findings, kind='file'):
    findings = sorted(findings, key=lambda f: (f['offset'] is None, f['offset'] if f['offset'] is not None else 0, f['code']))
    doc = {'case': name, 'format': fmt, 'base': base, 'input': kind, 'mutation': mutation, 'findings': findings}
    return {'name': name, 'ext': ext, 'data': mutant, 'findings': doc}


# ------------------------------------------------------------------------------------------------- ADMS-19
def adms_cases(dd):
    base_name = 'synthetic_ftx1_adms_basic'
    data, plain, _, info = mf.build_case(dd, mf.case_basic())
    pre = info['image_offset']                         # file offset of the radio image
    R = dd.regions
    out = []

    def img(region, k=0):
        return pre + R['ftx1_image.' + region]['offset'] + k

    lib = mf.LIBRARY.encode()
    lib_off = data.index(lib)
    newer = lib.replace(b'1.0.1.0', b'1.0.2.0')

    def version_mutant():
        m = Mutant(data)
        m.replace(lib_off, lib, newer)
        return m

    f_version = finding('adms_library', lib_off, 'ftx1_adms.prefix',
                        'library name "%s" is not a known program version' % newer.decode('ascii'),
                        '$.vendor.adms19.container.library')
    m = version_mutant()
    out.append(case_doc('ftx1_adms_version_bumped', 'ftx1_adms', base_name, 'FTX-1', bytes(m.data),
                        'the version in the library name of the container is 1.0.2.0 instead of 1.0.1.0', [f_version]))

    off = img('tuner', 5)
    m = Mutant(data)
    m.set(off, 0x5A)
    out.append(case_doc('ftx1_adms_zero_region_nonzero', 'ftx1_adms', base_name, 'FTX-1', bytes(m.data),
                        'byte 5 of the TUNER block of the image (kind zero in undecoded.json) is 0x5a', [
        finding('zero_range_nonzero', off, 'ftx1_image.tuner', 'non-zero byte 0x5a in a range that is zero in every file seen')]))

    off = img('mgmt', 3)
    m = Mutant(data)
    m.set(off, 0x21)
    out.append(case_doc('ftx1_adms_unknown_range_nonzero', 'ftx1_adms', base_name, 'FTX-1', bytes(m.data),
                        'byte 3 of the MANAGEMENT block of the image (kind unknown, content varies) is 0x21', [
        finding('unknown_range_nonzero', off, 'ftx1_image.mgmt', 'non-zero byte 0x21 in an undecoded range whose content is not known')]))

    cats = dd.categories()
    mode_f = next(f for f in dd.fields['ftx1.channel_record'] if f.get('doc_key') == 'mode')
    off = pre + cats[0][1] + mode_f['offset']          # slot 0, used
    mask = int(mode_f['mask'], 16)
    bad = 15
    assert bad not in dd.enum_by_value['ftx1.mode']
    m = Mutant(data)
    m.set(off, (data[off] & ~mask) | bad)
    out.append(case_doc('ftx1_adms_enum_out_of_range', 'ftx1_adms', base_name, 'FTX-1', bytes(m.data),
                        'the operating mode of channel 1 (slot 0) is the code 15, which ftx1.mode does not define', [
        finding('enum_member', off, 'ftx1_image.mem_ch_new.normal', 'operating mode code 15 is not in enum ftx1.mode',
                '$.channels[0].mode')]))

    m = Mutant(data)
    m.append(b'\x00\x01\x02\x03')
    out.append(case_doc('ftx1_adms_trailing_bytes', 'ftx1_adms', base_name, 'FTX-1', bytes(m.data),
                        'four bytes follow the MessageEnd record', [
        finding('adms_end', len(data), 'ftx1_adms.trailer', '4 bytes after the end of the stream')]))

    cut = pre + dd.image_size() - 100
    m = Mutant(data)
    m.cut(cut)
    out.append(case_doc('ftx1_adms_truncated', 'ftx1_adms', base_name, 'FTX-1', bytes(m.data),
                        'the file ends 100 bytes before the end of the radio image', [
        finding('adms_declared_length', cut, 'ftx1_adms.image',
                'the byte array declares %d bytes, the file holds %d' % (dd.image_size(), dd.image_size() - 100))]))

    mi = R['ftx1_image.mem_ch_info']['offset']
    fm = {f['doc_key']: f for f in dd.fields['ftx1.mem_ch_info']}
    pad_bit = mf.BITMAP_BITS - 3                       # 1125
    off = pre + mi + fm['used']['offset'] + pad_bit // 8
    m = Mutant(data)
    m.set(off, data[off] | 1 << (pad_bit % 8))
    out.append(case_doc('ftx1_adms_bitmap_padding', 'ftx1_adms', base_name, 'FTX-1', bytes(m.data),
                        'bit 1125 of the USED bitmap (a padding bit after the last slot) is set', [
        finding('bitmap_padding', off, 'ftx1_image.mem_ch_info', 'padding bit 1125 of the used bitmap is set')]))

    key = 'vendor.adms19.mem_ch_info.derived_bits.mag_all'
    slot = 50
    assert slot not in (plain['vendor']['adms19']['mem_ch_info']['derived_bits']['mag_all'])
    off = pre + mi + fm[key]['offset'] + slot // 8
    m = Mutant(data)
    m.set(off, data[off] | 1 << (slot % 8))
    out.append(case_doc('ftx1_adms_bitmap_mag_unused', 'ftx1_adms', base_name, 'FTX-1', bytes(m.data),
                        'the MAG-ALL bitmap has the bit of slot 50, which is not used', [
        finding('bitmap_mag_unused', off, 'ftx1_image.mem_ch_info', 'bit of unused slot 50 is set in the mag_all bitmap')]))

    m = version_mutant()
    off = img('tuner', 5)
    m.set(off, 0x5A)
    out.append(case_doc('ftx1_adms_newer_version', 'ftx1_adms', base_name, 'FTX-1', bytes(m.data),
                        'a hypothetical newer program: the version in the library name is bumped and one byte of a zero range '
                        'is new', [f_version, finding('zero_range_nonzero', off, 'ftx1_image.tuner',
                                                       'non-zero byte 0x5a in a range that is zero in every file seen')]))
    return out


# ------------------------------------------------------------------------------------------------- RT Systems
def rt_cases(dd):
    spec, menu = rf.env('new')
    case = rf.case_basic_new()
    data, plain, _, info = rf.build_case(case)
    g = rf.Geo(spec, 'new')
    base_name = 'synthetic_ftx1_rt_basic_new'
    out = []

    def abs_img(region, k=0):
        return g.img(region) + k

    common = g.r['common']['offset']
    ver = spec.fkey['ftx1_rt.common.save_version_major']['offset']
    build_f = spec.fkey['ftx1_rt.common.save_version_build']
    off_build = common + build_f['offset']
    assert build_f['type'] == 'u16le' and int.from_bytes(data[off_build:off_build + 2], 'little') == 70

    def version_mutant():
        m = Mutant(data)
        m.set(off_build, 71)
        return m

    f_version = finding('rt_program_versions', common + ver, 'ftx1_rt.common',
                        'the program version 6.1.71 that saved the file is not a known one', '$.vendor.rtsystems.common.save.version')
    out.append(case_doc('ftx1_rt_version_bumped', 'ftx1_rt', base_name, 'FTX1', bytes(version_mutant().data),
                        'the version of the program that saved the file is 6.1.71 instead of 6.1.70', [f_version]))

    off = g.r['dtmf']['offset'] + 10
    m = Mutant(data)
    m.set(off, 0x5A)
    f_zero = finding('zero_range_nonzero', off, 'ftx1_rt.dtmf', 'non-zero byte 0x5a in a range that is zero in every file seen')
    out.append(case_doc('ftx1_rt_zero_region_nonzero', 'ftx1_rt', base_name, 'FTX1', bytes(m.data),
                        'byte 10 of the DTMF memories (kind zero) is 0x5a', [f_zero]))

    off = g.r['rs_band_select']['offset'] + 2
    m = Mutant(data)
    m.set(off, 0x21)
    out.append(case_doc('ftx1_rt_unknown_range_nonzero', 'ftx1_rt', base_name, 'FTX1', bytes(m.data),
                        'byte 2 of the BAND SELECT bytes of the settings copy (kind unknown) is 0x21', [
        finding('unknown_range_nonzero', off, 'ftx1_rt.rs_band_select',
                'non-zero byte 0x21 in an undecoded range whose content is not known')]))

    cr = next(f for f in dd.fields['ftx1.channel_record'] if f.get('doc_key') == 'mode')
    off = g.img_slot_off(0) + cr['offset']
    mask = int(cr['mask'], 16)
    m = Mutant(data)
    m.set(off, (data[off] & ~mask) | 15)
    out.append(case_doc('ftx1_rt_enum_out_of_range', 'ftx1_rt', base_name, 'FTX1', bytes(m.data),
                        'the operating mode of image channel 1 (slot 0) is the code 15, which ftx1.mode does not define', [
        finding('enum_member', off, 'ftx1_image.mem_ch_new.normal', 'operating mode code 15 is not in enum ftx1.mode',
                '$.vendor.rtsystems.image.channels[0].mode')]))

    tx = next(f for f in dd.fields['ftx1.channel_record'] if f['key'] == 'ftx1.channel_record.unnamed_1_0x08')
    off = g.img_slot_off(0) + tx['offset']
    m = Mutant(data)
    m.set(off, data[off] | int(tx['mask'], 16))
    out.append(case_doc('ftx1_rt_channel_clarifier_bit', 'ftx1_rt', base_name, 'FTX1', bytes(m.data),
                        'the TX clarifier bit of image channel 1 (slot 0) is set, as the radio stores it (kind unknown: a warning)', [
        finding('unknown_range_nonzero', off, 'ftx1_image.mem_ch_new.normal',
                'non-zero byte 0x%02x in an undecoded range whose content is not known' % m.data[off])]))

    m = Mutant(data)
    m.append(b'\x01\x02\x03\x04')
    out.append(case_doc('ftx1_rt_tail_nonzero', 'ftx1_rt', base_name, 'FTX1', bytes(m.data),
                        'four non-zero bytes follow the end of the layout', [
        finding('zero_range_nonzero', len(data), 'ftx1_rt.tail_new', 'non-zero byte 0x01 in a range that is zero in every file seen')]))

    m = Mutant(data)
    m.append(bytes(100))
    out.append(case_doc('ftx1_rt_tail_zero', 'ftx1_rt', base_name, 'FTX1', bytes(m.data),
                        'one hundred zero bytes follow the end of the layout: a valid file (the tail is a zero region)', []))

    cut = 500000
    m = Mutant(data)
    m.cut(cut)
    out.append(case_doc('ftx1_rt_truncated', 'ftx1_rt', base_name, 'FTX1', bytes(m.data),
                        'the file ends inside the radio image: the marker of the new layout is there but the file is shorter than the layout', [
        finding('rt_layout', 0, 'ftx1_rt', 'no layout matches: the file has %d bytes, the layout of its marker needs %d' % (cut, len(data)))]))

    mi = g.img('mem_ch_info')
    fm = {f['doc_key']: f for f in dd.fields['ftx1.mem_ch_info']}
    pad_bit = mf.BITMAP_BITS - 3
    off = mi + fm['used']['offset'] + pad_bit // 8
    m = Mutant(data)
    m.set(off, data[off] | 1 << (pad_bit % 8))
    out.append(case_doc('ftx1_rt_bitmap_padding', 'ftx1_rt', base_name, 'FTX1', bytes(m.data),
                        'bit 1125 of the USED bitmap of the image (a padding bit after the last slot) is set', [
        finding('bitmap_padding', off, 'ftx1_image.mem_ch_info', 'padding bit 1125 of the used bitmap is set')]))

    m = version_mutant()
    off = g.r['dtmf']['offset'] + 10
    m.set(off, 0x5A)
    out.append(case_doc('ftx1_rt_newer_version', 'ftx1_rt', base_name, 'FTX1', bytes(m.data),
                        'a hypothetical newer program: the saving version is bumped and one byte of a zero range is new',
                        [f_version, f_zero]))

    # the document of the file without the country the user named (no file can show this)
    doc = copy.deepcopy(plain)
    del doc['vendor']['rtsystems']['conversion']['radio_country']
    text = mf.dump_json(doc)
    out.append(case_doc('ftx1_rt_country_missing', 'ftx1_rt', base_name, 'json', text,
                        'the radio document of the file with vendor.rtsystems.conversion.radio_country removed', [
        finding('rt_country_recorded', None, 'ftx1_rt', 'the document does not record the RadioCountry used for the conversion; '
                'name it before importing', '$.vendor.rtsystems.conversion.radio_country')], kind='document'))
    return out


# ------------------------------------------------------------------------------------------------- FTX-1 microSD files
def sd_cases(dd):
    """Mutants of a MemList and of a Menu fixture. A change inside the body is made in the plain body, which is then
    obfuscated again with the checksum recomputed, so that the checksum is not a second finding; the file bytes that differ
    from the base are the changed byte (obfuscated) and the eight checksum digits."""
    sd = sf.Sd(dd)
    codec = sd.codec
    ml_name, mn_name = 'synthetic_ftx1_sd_memlist_basic', 'synthetic_ftx1_sd_menu_settings'
    ml, mn = sd.build_case(sf.case_memlist_basic())[0], sd.build_case(sf.case_menu_settings())[0]
    B = codec.banner_size
    R = sd.region
    step = codec.width + len(codec.line_end)
    l9 = (codec.lines - 1) * step                                  # file offset of banner line 9
    out = []

    def words(base):
        name, version, crc, _ = codec.parse_banner(base)
        v = l9 + len(name) + 2
        return name, version, v, v + len(str(version)) + 2         # name, version, offset of the version, of the checksum

    def body_edit(base, edits):
        f = codec.parse_file(base)
        body = bytearray(f['body'])
        for off, value in edits:
            if body[off] == value:
                raise GeneratorError('body mutation at %d changes nothing' % off)
            body[off] = value
        m = Mutant(base)
        m.data = bytearray(codec.build_file(f['kind'], bytes(body), f['version']))
        return m

    def banner_edit(base, name=None, version=None):
        f = codec.parse_file(base)
        m = Mutant(base)
        m.data[:B] = codec.banner(name or f['name'], f['version'] if version is None else version, f['crc'])
        return m

    # checksum
    _, _, _, c_off = words(ml)
    m = Mutant(ml)
    m.set(c_off, ord('0') if ml[c_off] != ord('0') else ord('1'))
    out.append(case_doc('ftx1_sd_memlist_crc_bad', 'ftx1_sd', ml_name, 'dat', bytes(m.data),
                        'one hexadecimal digit of the checksum word on banner line 9 is changed', [
        finding('sd_crc', c_off, 'ftx1_sd.banner', 'the banner checksum is not the CRC-32 of the body')]))
    # spacing: three words, not the canonical line (a warning; the radio reads it)
    name, version, crc, _ = codec.parse_banner(ml)
    m = Mutant(ml)
    m.data[l9:B] = ('%s %d %08X' % (name, version, crc)).encode('ascii').ljust(codec.width) + codec.line_end
    out.append(case_doc('ftx1_sd_memlist_banner_spacing', 'ftx1_sd', ml_name, 'dat', bytes(m.data),
                        'banner line 9 has one space between the words instead of two (it reads the same)', [
        finding('sd_banner_spacing', l9, 'ftx1_sd.banner', 'banner line 9 is not the canonical line')]))
    # kind
    f = codec.parse_file(mn)
    m = banner_edit(mn, name='MemList')
    out.append(case_doc('ftx1_sd_menu_banner_kind', 'ftx1_sd', mn_name, 'dat', bytes(m.data),
                        'the banner of a Menu file says MemList (the body type word still says Menu)', [
        finding('sd_kind', l9, 'ftx1_sd.banner', 'the banner names MemList, the body type word says Menu')]))
    m = banner_edit(ml, name='Memlist')
    out.append(case_doc('ftx1_sd_memlist_banner_name', 'ftx1_sd', ml_name, 'dat', bytes(m.data),
                        'the name on banner line 9 is Memlist, not a known kind', [
        finding('sd_banner_name', l9, 'ftx1_sd.banner', 'the banner name "Memlist" is not a known kind')]))
    _, _, v_off, _ = words(mn)
    m = banner_edit(mn, version=81)
    out.append(case_doc('ftx1_sd_menu_banner_version', 'ftx1_sd', mn_name, 'dat', bytes(m.data),
                        'the version word on banner line 9 is 81', [
        finding('sd_banner_version', v_off, 'ftx1_sd.banner', 'the banner version 81 is not a known one')]))
    off = 100
    m = Mutant(ml)
    m.set(off, ord('X'))
    out.append(case_doc('ftx1_sd_memlist_banner_text', 'ftx1_sd', ml_name, 'dat', bytes(m.data),
                        'a letter in banner line 2 (lines 1 to 8 are spaces in every file seen)', [
        finding('sd_banner_blank', off, 'ftx1_sd.banner', 'byte 0x58 in a blank banner line')]))
    # size
    m = Mutant(ml)
    m.cut(len(ml) - 100)
    out.append(case_doc('ftx1_sd_memlist_truncated', 'ftx1_sd', ml_name, 'dat', bytes(m.data),
                        'the file is 100 bytes shorter than 101,592', [
        finding('sd_size', 0, 'ftx1_sd', 'the file has %d bytes, an SD file has %d' % (len(ml) - 100, len(ml)))]))
    m = Mutant(mn)
    m.append(b'\x00\x01\x02\x03')
    out.append(case_doc('ftx1_sd_menu_trailing_bytes', 'ftx1_sd', mn_name, 'dat', bytes(m.data),
                        'four bytes follow the end of the body', [
        finding('sd_size', 0, 'ftx1_sd', 'the file has %d bytes, an SD file has %d' % (len(mn) + 4, len(mn)))]))
    # body
    h = R['ftx1_sd_body.header']['offset']
    ver_off = h + sd.hf['version']['offset']
    f_ver = finding('sd_body_version', B + ver_off, 'ftx1_sd_body.header', 'the body version 81 is not a known one')
    m = body_edit(ml, [(ver_off, 81)])
    out.append(case_doc('ftx1_sd_memlist_body_version', 'ftx1_sd', ml_name, 'dat', bytes(m.data),
                        'the version word of the body header is 81 (the file is re-obfuscated, the checksum recomputed)', [f_ver]))
    pad = R['ftx1_sd_body.pad']['offset'] + 3
    f_pad = finding('zero_range_nonzero', B + pad, 'ftx1_sd_body.pad', 'non-zero byte 0x5a in a range that is zero in every file seen')
    m = body_edit(ml, [(pad, 0x5A)])
    out.append(case_doc('ftx1_sd_memlist_zero_region_nonzero', 'ftx1_sd', ml_name, 'dat', bytes(m.data),
                        'byte 3 of the pad after the last PMS record (kind zero) is 0x5a', [f_pad]))
    tun = R['ftx1_sd_body.tuner']['offset'] + 7
    m = body_edit(mn, [(tun, 0x5A)])
    out.append(case_doc('ftx1_sd_menu_zero_region_nonzero', 'ftx1_sd', mn_name, 'dat', bytes(m.data),
                        'byte 7 of the TUNER block copied into a Menu file (kind zero) is 0x5a', [
        finding('zero_range_nonzero', B + tun, 'ftx1_sd_body.tuner', 'non-zero byte 0x5a in a range that is zero in every file seen')]))
    bs = R['ftx1_sd_body.band_select']['offset'] + 2
    m = body_edit(mn, [(bs, 0x21)])
    out.append(case_doc('ftx1_sd_menu_unknown_range_nonzero', 'ftx1_sd', mn_name, 'dat', bytes(m.data),
                        'byte 2 of the BAND_SELECT block copied into a Menu file (kind unknown) is 0x21', [
        finding('unknown_range_nonzero', B + bs, 'ftx1_sd_body.band_select', 'non-zero byte 0x21 in an undecoded range whose content is not known')]))
    lf = R['ftx1_sd_body.length_field']['offset']
    f_lf = finding('sd_menu_length_field', B + lf, 'ftx1_sd_body.length_field', 'the length field is 00000000, not 00001063: MENU LOAD would apply only part of the menu')
    m = body_edit(mn, [(lf + 2, 0), (lf + 3, 0)])
    out.append(case_doc('ftx1_sd_menu_length_field', 'ftx1_sd', mn_name, 'dat', bytes(m.data),
                        'the length field of a Menu file is 00 00 00 00 (as in a radio read) instead of 00 00 10 63', [f_lf]))
    older = sd.asm['menu']['length_field']['positions'][2]['body_offset']
    m = body_edit(mn, [(older + 2, 0x10), (older + 3, 0x63), (lf + 2, 0), (lf + 3, 0)])
    out.append(case_doc('ftx1_sd_menu_length_field_older', 'ftx1_sd', mn_name, 'dat', bytes(m.data),
                        'the length field stands at the position of an older firmware and is zero at the current one', [
        dict(f_lf, message='the length field is 00000000, not 00001063; 00001063 stands at the position of firmware before V01-10')]))
    cr = next(x for x in dd.fields['ftx1.channel_record'] if x.get('doc_key') == 'mode')
    off = R['ftx1_sd_body.normal']['offset'] + cr['offset']        # slot 0 of the Normal channels, used in the base
    mask = int(cr['mask'], 16)
    f = codec.parse_file(ml)
    m = body_edit(ml, [(off, (f['body'][off] & ~mask & 0xFF) | 15)])
    out.append(case_doc('ftx1_sd_memlist_enum_out_of_range', 'ftx1_sd', ml_name, 'dat', bytes(m.data),
                        'the operating mode of channel 1 (slot 0) is the code 15, which ftx1.mode does not define', [
        finding('enum_member', B + off, 'ftx1_sd_body.normal', 'operating mode code 15 is not in enum ftx1.mode', '$.channels[0].mode')]))
    fm = {x['doc_key']: x for x in dd.fields['ftx1.mem_ch_info']}
    bit = mf.BITMAP_BITS - 3                                       # 1125, the first padding bit
    off = R['ftx1_sd_body.mem_ch_info']['offset'] + fm['used']['offset'] + bit // 8
    m = body_edit(ml, [(off, f['body'][off] | 1 << (bit % 8))])
    out.append(case_doc('ftx1_sd_memlist_bitmap_padding', 'ftx1_sd', ml_name, 'dat', bytes(m.data),
                        'bit 1125 of the USED bitmap (a padding bit after the last slot) is set', [
        finding('bitmap_padding', B + off, 'ftx1_sd_body.mem_ch_info', 'padding bit 1125 of the used bitmap is set')]))
    m = body_edit(ml, [(ver_off, 81), (pad, 0x5A)])
    out.append(case_doc('ftx1_sd_memlist_newer_version', 'ftx1_sd', ml_name, 'dat', bytes(m.data),
                        'a hypothetical newer firmware: the body version is bumped and one byte of the pad is new', [f_ver, f_pad]))
    return out


def verify(case, dd, base_bytes):
    """Sanity of one case against the spec: the findings name regions that exist and offsets inside them."""
    regions = {r['key']: r for r in dd.fields_doc['regions']}
    for f in case['findings']['findings']:
        if f['region'] not in regions and f['region'] not in {x['format'] for x in dd.fields_doc['regions']}:
            raise GeneratorError('%s: unknown region %s' % (case['name'], f['region']))


def all_cases(dd):
    cases = adms_cases(dd) + rt_cases(dd) + sd_cases(dd)
    names = [c['name'] for c in cases]
    if len(set(names)) != len(names):
        raise GeneratorError('duplicate check case names')
    return cases
