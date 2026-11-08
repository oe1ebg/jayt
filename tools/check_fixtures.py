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

import ft3185_fixtures as ff
import ft3185_rt_fixtures as fr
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


def case_doc(name, fmt, base, ext, mutant, mutation, findings, kind='file', touched=None):
    """`touched` (not written to the corpus; the unit tests use it): the offsets that differ from the base in a mutant of the
    same length."""
    findings = sorted(findings, key=lambda f: (f['offset'] is None, f['offset'] if f['offset'] is not None else 0, f['code']))
    doc = {'case': name, 'format': fmt, 'base': base, 'input': kind, 'mutation': mutation, 'findings': findings}
    return {'name': name, 'ext': ext, 'data': mutant, 'findings': doc, 'touched': touched}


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

    # placeholder records (check.json, rule zero_range_nonzero, params.placeholder_records): no record rule applies
    freq_f = next(f for f in dd.fields['ftx1.channel_record'] if f['key'] == 'ftx1.channel_record.freq')
    off_freq = pre + cats[0][1] + freq_f['offset']
    m = Mutant(data)
    m.replace(off_freq, bytes(data[off_freq:off_freq + 4]), b'\xff\xff\xff\xff')
    m.set(off, (data[off] & ~mask) | bad)
    out.append(case_doc('ftx1_adms_placeholder_frequency_unset', 'ftx1_adms', base_name, 'FTX-1', bytes(m.data),
                        'the frequency word of channel 1 (slot 0, used) is ffffffff and its operating mode is the code 15: a '
                        'placeholder record, kept verbatim and not checked', []))
    default_block = bytes.fromhex(next(p for p in next(r for r in CHECK['rules'] if r['key'] == 'zero_range_nonzero')['params']
                                       ['placeholder_records'] if p['name'] == 'ADMS-19 default record')['hex'])
    off_blk = pre + cats[0][1] + 1
    m = Mutant(data)
    m.replace(off_blk, bytes(data[off_blk:off_blk + len(default_block)]), default_block)
    out.append(case_doc('ftx1_adms_placeholder_default_block', 'ftx1_adms', base_name, 'FTX-1', bytes(m.data),
                        'bytes 1 to 46 of channel 1 (slot 0) are the default block that ADMS-19 stores into a slot that was blank '
                        '(unnamed bits set, contour frequency 0xffff): not checked', []))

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

    m = Mutant(data)
    for step in ('new', 'read_from', 'save'):
        for part, size in (('major', 1), ('minor', 1), ('build', 2)):
            at = common + spec.fkey['ftx1_rt.common.%s_version_%s' % (step, part)]['offset']
            for k in range(size):
                if m.data[at + k]:
                    m.set(at + k, 0)
    out.append(case_doc('ftx1_rt_version_zero_all_steps', 'ftx1_rt', base_name, 'FTX1', bytes(m.data),
                        'the versions of the steps new, read_from and save are 0.0.0, as in a document the program wrote without '
                        'authorisation (zero_allowed): a valid file', []))
    m = Mutant(data)
    m.set(off_build, 69)
    out.append(case_doc('ftx1_rt_version_previous', 'ftx1_rt', base_name, 'FTX1', bytes(m.data),
                        'the version of the program that saved the file is 6.1.69, a known one: a valid file', []))

    o5 = g.rs('five_mhz')
    dr_ctcss = spec.fkey['ftx1_rt.document_record.ctcss_enc']['offset']
    assert data[o5] & 1 and 255 not in dd.enum_by_value['ftx1.ctcss']
    m = Mutant(data)
    m.set(o5 + dr_ctcss, 255)
    out.append(case_doc('ftx1_rt_five_mhz_enum_out_of_range', 'ftx1_rt', base_name, 'FTX1', bytes(m.data),
                        'the 5 MHz document record 1 (used) has the encode tone is the code 255, which ftx1.ctcss does not define', [
        finding('enum_member', o5 + dr_ctcss, 'ftx1_rt.rs_five_mhz', 'encode tone code 255 is not in enum ftx1.ctcss')]))
    m = Mutant(data)
    m.replace(o5 + 1, bytes(data[o5 + 1:o5 + 5]), b'\xff\xff\xff\xff')
    m.set(o5 + dr_ctcss, 255)
    out.append(case_doc('ftx1_rt_placeholder_document_record', 'ftx1_rt', base_name, 'FTX1', bytes(m.data),
                        'the 5 MHz document record 1 (used) has the receive frequency is ffffffff and its encode tone is the code 255: '
                        'a placeholder record, not checked', []))
    odf = g.r['rs_df']['offset'] + 1099 * rf.FR_SIZE
    m = Mutant(data)
    m.replace(odf, bytes(data[odf:odf + 5]), b'\xff\xff\xff\xff\xff')
    out.append(case_doc('ftx1_rt_placeholder_filter_record', 'ftx1_rt', base_name, 'FTX1', bytes(m.data),
                        'the filter record of the 5 MHz slot 1 starts with five 0xff bytes (agc code 7 is not in ftx1.agc): a '
                        'placeholder record, not checked', []))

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


# ------------------------------------------------------------------------------------------------- FT-3185
_UND = json.loads((mf.ROOT / 'spec' / 'dictionary' / 'undecoded.json').read_text(encoding='utf-8'))['ranges']
IMG_RANGES = [r for r in _UND if r['format'] == 'ft3185_image' and r.get('regions')]       # the ranges with an absolute place
IMG_FIELD_RANGES = [r for r in _UND if r['format'] == 'ft3185_image' and not r.get('regions')]
RT_FIELD_RANGES = [r for r in _UND if r['format'] == 'ft3185_rt' and not r.get('regions')]
IMG_SIZE = ff.IMAGE_SIZE
ALL_FIELDS = {f['key']: f for f in json.loads((mf.ROOT / 'spec' / 'dictionary' / 'fields.json').read_text(encoding='utf-8'))['fields']}
IMG_ADDR = {k: ff.img_off(k) for k in ('mem_chan', 'pmg', 'backup_b', 'reserved_1085', 'header', 'vfo', 'home', 'limit_chan')}
RT_PRE = fr.O_IMG
RT_OFF = fr.O
HDR = fr.HDR
NEVER = (16, 48)                                       # image bytes the radio never sends
UNKNOWN_MSG = 'non-zero byte 0x%02x in an undecoded range whose content is not known'
ZERO_MSG = 'non-zero byte 0x%02x in a range that is zero in every file seen'


def bitfield_clear(data, base, size, mask):
    return all(data[base + i] & (mask if i == 0 else 0xFF) == 0 for i in range(size))


def assert_field_ranges_clear(img, pre=0, rt_records=None):
    """The base fixtures hold nothing in the field-placed undecoded ranges (the unnamed bits of the records): the expected findings of a
    base come from the absolute ranges alone. A fixture that sets such a bit would need its own expected finding."""
    if img is not None:
        recs = [ff.img_off('mem_chan') + 16 * i for i in range(200)] + [ff.img_off('limit_chan') + 16 * i for i in range(20)]
        recs += [ff.img_off('vfo'), ff.img_off('home')] + [ff.img_off('pmg') + 16 * i for i in range(5)]
        infos = list(range(ff.img_off('mem_info'), ff.img_off('mem_info') + 220)) + [ff.img_off('home_info')] + \
            list(range(ff.img_off('extra_info'), ff.img_off('extra_info') + 9))
        for r in IMG_FIELD_RANGES:
            f = ALL_FIELDS[r['field']]
            mask = int(f.get('mask', '0xFF'), 16)
            if r['field'].startswith('ft3185.channel_record'):
                places = [pre + o + f['offset'] for o in recs]
            elif r['field'].startswith('ft3185.mem_info'):
                places = [pre + o + f['offset'] for o in infos]
            else:                                       # ft3185.backup_byte_59
                places = [pre + ff.img_off('backup_arts')]
            for at in places:
                if img[at] & mask:
                    raise GeneratorError('base fixture has a bit in the undecoded range %s at %d' % (r['key'], at))
    if rt_records is not None:
        data, starts = rt_records
        for r in RT_FIELD_RANGES:
            f = ALL_FIELDS[r['field']]
            mask = int(f['mask'], 16) if f.get('mask') else 0xFF
            for st in starts:
                if any(data[st + f['offset'] + i] & (mask if i == 0 else 0xFF) for i in range(f.get('size', 1))):
                    raise GeneratorError('base fixture has content in the undecoded range %s at %d' % (r['key'], st))


def image_range_findings(img, to_file):
    """The findings of the absolute undecoded ranges of an image: a non-zero byte in a `zero` range is an error, in an `unknown` range
    a warning, once per range at its first non-zero byte. `to_file` maps an image offset to the offset in the file."""
    out = []
    for r in IMG_RANGES:
        seg = img[r['offset']:r['offset'] + r['size']]
        if bytes(seg).hex() in r.get('values_seen', ()):
            continue
        nz = next((i for i, b in enumerate(seg) if b), None)
        if nz is None:
            continue
        off, rule, msg = to_file(r['offset'] + nz), ('unknown_range_nonzero', UNKNOWN_MSG) if r['kind'] == 'unknown' else ('zero_range_nonzero', ZERO_MSG), None
        out.append(finding(rule[0], off, r['regions'][0], rule[1] % seg[nz]))
    return out


def base_findings(img, to_file):
    """What a valid base fixture reports: nothing for the constant unknown ranges (their content is in values_seen); a base that
    still has warnings or breaks a zero range is a fixture error is not assumed: warnings stay in the expected list."""
    got = image_range_findings(img, to_file)
    bad = [f for f in got if f['severity'] == 'error']
    if bad:
        raise GeneratorError('base fixture breaks a zero range: %s' % bad[0])
    return got


def drop(findings, region):
    return [f for f in findings if f['region'] != region]


def wire_frames(data):
    """[(offset of the frame, address, data length)] of the data frames of a stream the generator made."""
    out, pos = [], 4
    while pos < len(data) and data[pos] == 0x54:
        n = data[pos + 1] - 3
        out.append((pos, data[pos + 2] << 8 | data[pos + 3], n))
        pos += n + 5
    return out


def frame_bytes(addr, payload):
    f = bytes([0x54, len(payload) + 3, addr >> 8, addr & 255]) + bytes(payload)
    return f + bytes([sum(f) & 255])


def make_wire(img, plan):
    out = bytearray(bytes.fromhex('53030056'))
    for a, n in plan:
        out += frame_bytes(a, img[a:a + n])
    return bytes(out + bytes.fromhex('450146'))


def mixed_plan():
    """A different valid frame plan: one 16-byte frame at 0, then frames of 32, 16, 5, 7 and 24 data bytes in turn."""
    plan, a, i, sizes = [(0, 16)], 48, 0, [32, 16, 5, 7, 24, 32]
    while a < IMG_SIZE:
        n = min(sizes[i % len(sizes)], IMG_SIZE - a)
        plan.append((a, n))
        a += n
        i += 1
    return plan


class Wire:
    """A clone stream and the map from image offsets to file offsets; a changed image byte is made through `set_image` (the
    checksum of its frame is recomputed, so that the checksum is not a second finding)."""

    def __init__(self, data):
        self.base = bytes(data)
        self.frames = wire_frames(self.base)

    def file_offset(self, addr):
        for pos, a, n in self.frames:
            if a <= addr < a + n:
                return pos + 4 + addr - a
        raise GeneratorError('image offset %d is not in any frame' % addr)

    def to_file(self, addr):
        return self.file_offset(addr)

    def frame_of(self, addr):
        return next(f for f in self.frames if f[1] <= addr < f[1] + f[2])

    def set_image(self, addr, value):
        m = Mutant(self.base)
        m.set(self.file_offset(addr), value)
        pos, _, n = self.frame_of(addr)
        m.data[pos + n + 4] = sum(m.data[pos:pos + n + 4]) & 255
        return m, [self.file_offset(addr), pos + n + 4]


def ft3185_cases(dd):
    out = []
    # ---- the bare image
    image_name = 'synthetic_ft3185_image_basic'
    img, _, _, _ = ff.build_case(ff.case_image_basic())
    assert_field_ranges_clear(img)
    ident = lambda a: a
    base_i = base_findings(img, ident)
    H = 'ft3185_image.header'
    off_tone = ff.img_off('mem_chan') + ff.FBY['ft3185.channel_record.tone_mode']['offset']
    assert 15 not in ff.ENUM_VAL['ft3185.tone_mode']
    off_count = ff.img_off('pmg') + ff.FBY['ft3185.pmg.count']['offset']
    z_off, u_off = ff.img_off('reserved_1085') + 5, ff.img_off('backup_b') + 3
    assert img[z_off] == 0 and img[u_off] == 0 and img[off_count] == 0

    def i_case(name, mutant, text, extra, touched=None, fatal=False):
        out.append(case_doc(name, 'ft3185_image', image_name, 'bin', bytes(mutant.data), text, extra if fatal else extra + base_i, touched=touched))

    m = Mutant(img)
    m.cut(len(img) - 100)
    i_case('ft3185_image_truncated', m, 'the file is 100 bytes shorter than 6,356', [
        finding('ft3185_image_size', 0, 'ft3185_image', 'the file has %d bytes, an image has %d' % (len(img) - 100, len(img)))], fatal=True)
    m = Mutant(img)
    m.append(b'\x00\x01\x02\x03')
    i_case('ft3185_image_trailing_bytes', m, 'four bytes follow the image', [
        finding('ft3185_image_size', 0, 'ft3185_image', 'the file has %d bytes, an image has %d' % (len(img) + 4, len(img)))], fatal=True)
    m = Mutant(img)
    m.set(3, ord('9'))
    i_case('ft3185_image_model_code', m, 'the model code is AH097N instead of AH087N', [
        finding('ft3185_image_model_code', 0, H, 'model code "AH097N" is not AH087N')], touched=[3])
    m = Mutant(img)
    m.set(z_off, 0x5A)
    i_case('ft3185_image_zero_region_nonzero', m, 'byte 5 of the reserved range at 0x1085 (kind zero) is 0x5a', [
        finding('zero_range_nonzero', z_off, 'ft3185_image.reserved_1085', ZERO_MSG % 0x5A)], touched=[z_off])
    m = Mutant(img)
    m.set(u_off, 0x21)
    i_case('ft3185_image_unknown_range_nonzero', m, 'byte 3 of the BackupData block 60..175 (kind unknown, working state) is 0x21', [
        finding('unknown_range_nonzero', u_off, 'ft3185_image.backup_b', UNKNOWN_MSG % 0x21)], touched=[u_off])
    m = Mutant(img)
    m.set(off_tone, (img[off_tone] & 0xF0) | 15)
    i_case('ft3185_image_enum_out_of_range', m, 'the tone mode of channel 1 (slot 0) is the code 15, which ft3185.tone_mode does not define', [
        finding('enum_member', off_tone, 'ft3185_image.mem_chan', 'tone mode code 15 is not in enum ft3185.tone_mode', '$.channels[0].tone')],
           touched=[off_tone])
    off_pwr = ff.img_off('mem_chan') + ff.FBY['ft3185.channel_record.tx_power']['offset']
    assert img[off_pwr] & 0xF0
    m = Mutant(img)
    m.set(off_pwr, img[off_pwr] & 0x0F)
    i_case('ft3185_image_tx_power_raw_zero', m, 'the power nibble of channel 1 (slot 0) is 0, which radio-written channels carry '
           '(raw_values of ft3185.tx_power): a valid image', [], touched=[off_pwr])
    m = Mutant(img)
    m.set(off_count, 6)
    i_case('ft3185_image_field_range', m, 'the PMG count is 6 (0 to 5)', [
        finding('field_range', off_count, 'ft3185_image.pmg', 'PMG count 6 is outside 0 to 5', '$.pmg.count')], touched=[off_count])
    for key, at, val in (('header_reserved', 1, ord('X')), ('reserved_1124', 3, 0x00), ('reserved_180c', 0, 0xFE), ('reserved_1874', 12, 0x00)):
        off = ff.img_off(key) + at
        m = Mutant(img)
        m.set(off, val)
        got = image_range_findings(bytes(m.data), ident)
        assert len(got) == 1 and got[0]['region'] == 'ft3185_image.' + key
        i_case('ft3185_image_%s_other_content' % key, m, 'byte %d of the range %s is 0x%02x, a content no file has shown' % (at, key, val), got, touched=[off])
    m = Mutant(img)
    m.set(6, 0x10)
    i_case('ft3185_image_region_template', m, 'the region byte is 0x10 as in the factory template: a valid image', [], touched=[6])

    # ---- the RT document
    rt_name = 'synthetic_ft3185_rt_basic'
    rt, _, _, _ = fr.build_rt_case(fr.case_rt_basic())
    assert len(rt) == fr.TOTAL
    rt_img = rt[RT_PRE:]
    assert_field_ranges_clear(rt_img, 0, (rt, [RT_OFF['memory'] + 295 * i for i in range(200)] + [RT_OFF['limit'] + 295 * i for i in range(20)] +
                                               [RT_OFF['vfo'], RT_OFF['home']] + [fr.RS_PMG + 295 * i for i in range(5)]))
    to_rt = lambda a: RT_PRE + a
    base_r = base_findings(rt_img, to_rt)
    common, hdr = RT_OFF['common'], RT_OFF['header']
    state = RT_OFF['image_state']
    assert rt[state:state + 9] == b'READIMAGE' and rt[common + 25:common + 27] == (19).to_bytes(2, 'little')

    def r_case(name, mutant, text, extra, touched=None, fatal=False):
        out.append(case_doc(name, 'ft3185_rt', rt_name, 'FT3185', bytes(mutant.data), text, extra if fatal else extra + base_r, touched=touched))

    m = Mutant(rt)
    m.cut(70000)
    r_case('ft3185_rt_truncated', m, 'the file ends inside the RadioSpecific structure', [
        finding('ft3185_rt_layout', 0, 'ft3185_rt', 'the file has 70000 bytes, an RT document has 74113')], fatal=True)
    m = Mutant(rt)
    m.append(b'\x00\x01\x02\x03')
    r_case('ft3185_rt_trailing_bytes', m, 'four bytes follow the embedded image', [
        finding('ft3185_rt_layout', 0, 'ft3185_rt', 'the file has 74117 bytes, an RT document has 74113')], fatal=True)
    m = Mutant(rt)
    m.set(93, rt[93] ^ 1)
    r_case('ft3185_rt_header_checksum', m, 'the header checksum byte is wrong', [
        finding('ft3185_rt_header_checksum', 93, 'ft3185_rt.header', 'the header checksum is not the sum of bytes 0 to 92')], touched=[93])
    rn = ff.FBY['ft3185_rt.header.radio_number']['offset'] + 5
    m = Mutant(rt)
    m.set(rn, ord('M'))
    m.data[93] = sum(m.data[:93]) & 255
    r_case('ft3185_rt_header_constants', m, 'the radio number in the header is AH087M (the checksum is recomputed)', [
        finding('ft3185_rt_header_constants', ff.FBY['ft3185_rt.header.radio_number']['offset'], 'ft3185_rt.header',
                'radio number "AH087M" is not AH087N')], touched=[rn, 93])
    sv = common + ff.FBY['ft3185_rt.common.save_version_build']['offset']
    f_ver = finding('ft3185_rt_program_versions', common + ff.FBY['ft3185_rt.common.save_version_major']['offset'], 'ft3185_rt.common',
                    'the program version 6.1.20 that saved the file is not a known one', '$.vendor.rtsystems.common.save.version')
    m_ver = Mutant(rt)
    m_ver.set(sv, 20)
    r_case('ft3185_rt_version_bumped', m_ver, 'the version of the program that saved the file is 6.1.20 instead of 6.1.19', [f_ver], touched=[sv])
    st = common + ff.FBY['ft3185_rt.common.struct_version']['offset']
    m = Mutant(rt)
    m.set(st, 7)
    r_case('ft3185_rt_struct_version', m, 'the structure version of the common data is 7 instead of 6', [
        finding('ft3185_rt_struct_version', st, 'ft3185_rt.common', 'structure version 7 is not a known one', '$.vendor.rtsystems.common.struct_version')],
           touched=[st])
    m = Mutant(rt)
    m.replace(state, b'READIMAGE', b'WRITIMAGE')
    r_case('ft3185_rt_image_marker', m, 'the image-state marker is WRITIMAGE', [
        finding('ft3185_rt_image_marker', state, 'ft3185_rt.image_state', 'image-state marker "WRITIMAGE" is not a known one')],
           touched=[state, state + 1, state + 2, state + 3])
    for tag, marker in (('newimage', b'NEWIMAGE-'), ('oldimage', b'OLDIMAGE-')):
        m = Mutant(rt)
        m.replace(state, b'READIMAGE', marker)
        r_case('ft3185_rt_marker_' + tag, m, 'the image-state marker is %s: a valid document' % marker.decode('ascii'), [],
               touched=[i for i in range(state, state + 9) if rt[i] != marker[i - state]])
    m = Mutant(rt)
    m.set(RT_PRE + 3, ord('9'))
    r_case('ft3185_rt_image_model_code', m, 'the model code of the embedded image is AH097N', [
        finding('ft3185_image_model_code', RT_PRE, H, 'model code "AH097N" is not AH087N')], touched=[RT_PRE + 3])
    off = RT_PRE + z_off
    m = Mutant(rt)
    m.set(off, 0x5A)
    f_zero = finding('zero_range_nonzero', off, 'ft3185_image.reserved_1085', ZERO_MSG % 0x5A)
    r_case('ft3185_rt_zero_region_nonzero', m, 'byte 5 of the reserved range at 0x1085 of the embedded image (kind zero) is 0x5a', [f_zero], touched=[off])
    off = RT_PRE + u_off
    m = Mutant(rt)
    m.set(off, 0x21)
    r_case('ft3185_rt_unknown_range_nonzero', m, 'byte 3 of the BackupData block 60..175 of the embedded image (kind unknown) is 0x21', [
        finding('unknown_range_nonzero', off, 'ft3185_image.backup_b', UNKNOWN_MSG % 0x21)], touched=[off])
    off = RT_PRE + off_tone
    m = Mutant(rt)
    m.set(off, (rt[off] & 0xF0) | 15)
    r_case('ft3185_rt_enum_out_of_range', m, 'the tone mode of channel 1 (slot 0) of the embedded image is the code 15, which ft3185.tone_mode does not define', [
        finding('enum_member', off, 'ft3185_image.mem_chan', 'tone mode code 15 is not in enum ft3185.tone_mode',
                '$.vendor.rtsystems.image.channels[0].tone')], touched=[off])
    off = RT_PRE + ff.img_off('header_reserved') + 1
    m = Mutant(rt)
    m.set(off, ord('X'))
    r_case('ft3185_rt_header_reserved_other_content', m, 'byte 1 of the image header bytes 7 to 15 is X, a content no file has shown',
           image_range_findings(bytes(m.data[RT_PRE:]), to_rt), touched=[off])
    m = Mutant(m_ver.data)
    m.set(RT_PRE + z_off, 0x5A)
    r_case('ft3185_rt_newer_version', m, 'a hypothetical newer program: the saving version is bumped and one byte of a zero range is new',
           [f_ver, f_zero], touched=[sv, RT_PRE + z_off])

    # ---- the clone stream
    wire_name = 'synthetic_ft3185_wire_basic'
    wdata, _, _, _ = ff.build_case(ff.case_wire_basic())
    w = Wire(wdata)
    wimg, _ = ff.stream_image(wdata)
    assert_field_ranges_clear(wimg)
    base_w = base_findings(wimg, w.to_file)
    F = 'ft3185_wire.frames'
    end_pos = len(wdata) - 3
    assert wdata[end_pos:] == bytes.fromhex('450146') and len(w.frames) == len(ff.frame_plan())

    def w_case(name, mutant, text, extra, touched=None, fatal=False, base=None):
        out.append(case_doc(name, 'ft3185_wire', wire_name, 'bin', bytes(mutant.data if hasattr(mutant, 'data') else mutant), text,
                            extra if fatal else extra + (base_w if base is None else base), touched=touched))

    m = Mutant(wdata)
    m.set(0, 0x52)
    w_case('ft3185_wire_start_bad', m, 'the first byte of the start frame is 0x52 instead of 0x53', [
        finding('ft3185_wire_start', 0, 'ft3185_wire.start', 'the stream does not begin with the start frame 53 03 00 56')], touched=[0], fatal=True)
    m = Mutant(wdata)
    m.set(len(wdata) - 1, 0x47)
    w_case('ft3185_wire_end_bad', m, 'the last byte of the end frame is 0x47 instead of 0x46', [
        finding('ft3185_wire_end', end_pos, F, 'the end frame is 45 01 47, not 45 01 46')], touched=[len(wdata) - 1])
    m = Mutant(wdata)
    m.cut(len(wdata) - 3)
    w_case('ft3185_wire_no_end', m, 'the stream stops after the last data frame, without the end frame', [
        finding('ft3185_wire_end', end_pos, F, 'the stream has no end frame')])
    m = Mutant(wdata)
    m.append(b'\x00\x01\x02\x03')
    w_case('ft3185_wire_trailing_bytes', m, 'four bytes follow the end frame', [
        finding('ft3185_wire_trailing', len(wdata), F, '4 bytes after the end frame')])
    pos, a, n = w.frames[10]
    m = Mutant(wdata)
    m.set(pos + n + 4, wdata[pos + n + 4] ^ 1)
    w_case('ft3185_wire_checksum_bad', m, 'the checksum byte of the 11th data frame is wrong', [
        finding('ft3185_wire_frame_checksum', pos + n + 4, F, 'the frame checksum is not the sum of the earlier bytes')], touched=[pos + n + 4])
    ins = lambda frame: bytes(wdata[:end_pos]) + frame + bytes(wdata[end_pos:])
    lpos, la, ln = w.frames[-1]
    assert la + ln == IMG_SIZE
    beyond = bytes(wdata[:lpos]) + frame_bytes(la, bytes(wimg[la:la + ln]) + b'\x00') + bytes(wdata[end_pos:])
    w_case('ft3185_wire_frame_beyond_image', beyond,
           'the last data frame (4 bytes at address 6352) carries one data byte more, so that it reaches one byte beyond the image '
           '(the frame is not placed, so its bytes are missing)', [
        finding('ft3185_wire_frame_range', lpos, F, 'the frame at address %d reaches beyond the image (%d > 6356)' % (la, la + ln + 1)),
        finding('ft3185_wire_coverage', len(beyond) - 3, F, 'image bytes %d to %d were not received' % (la, la + ln - 1))])
    pos5, a5, n5 = w.frames[5]
    w_case('ft3185_wire_overlap', ins(bytes(wdata[pos5:pos5 + n5 + 5])),
           'a copy of the 6th data frame (same address, same data) is added before the end frame', [
        finding('ft3185_wire_overlap', end_pos, F, 'the frame at address %d repeats image bytes already received' % a5)])
    w_case('ft3185_wire_never_sent', ins(frame_bytes(16, bytes(32))),
           'a frame with 32 zero bytes at address 0x10 (never sent by the radio) is added before the end frame', [
        finding('ft3185_wire_never_sent', end_pos, F, 'the frame at address 16 covers image bytes 0x10-0x2F that the radio never sends')])
    pos10, a10, n10 = w.frames[10]
    cut = bytes(wdata[:pos10]) + bytes(wdata[pos10 + n10 + 5:])
    w_case('ft3185_wire_coverage', cut, 'the 11th data frame is missing', [
        finding('ft3185_wire_coverage', len(cut) - 3, F, 'image bytes %d to %d were not received' % (a10, a10 + n10 - 1))], base=drop_range(base_w, w, cut, a10, n10))
    bad_kind = Mutant(wdata)
    pos20 = w.frames[20][0]
    bad_kind.set(pos20, 0x55)
    w_case('ft3185_wire_parse_kind', bad_kind, 'the first byte of the 21st frame is 0x55, no frame kind', [
        finding('ft3185_wire_parse', pos20, F, 'byte 0x55 is not a frame kind')], touched=[pos20], fatal=True)
    pos100 = w.frames[100][0]
    m = Mutant(wdata)
    m.cut(pos100 + 20)
    w_case('ft3185_wire_truncated', m, 'the stream ends in the middle of the 101st data frame', [
        finding('ft3185_wire_parse', pos100, F, 'the frame at %d runs beyond the end of the file' % pos100)], fatal=True)
    # the generic rules inside the frames (the checksum of the frame is recomputed)
    mc, t = w.set_image(3, ord('9'))
    w_case('ft3185_wire_model_code', mc, 'the model code in the first data frame is AH097N (checksum recomputed)', [
        finding('ft3185_image_model_code', w.file_offset(0), H, 'model code "AH097N" is not AH087N')], touched=t)
    mz, t = w.set_image(z_off, 0x5A)
    w_case('ft3185_wire_zero_region_nonzero', mz, 'byte 5 of the reserved range at 0x1085 (kind zero) is 0x5a (checksum recomputed)', [
        finding('zero_range_nonzero', w.file_offset(z_off), 'ft3185_image.reserved_1085', ZERO_MSG % 0x5A)], touched=t)
    mu, t = w.set_image(u_off, 0x21)
    w_case('ft3185_wire_unknown_range_nonzero', mu, 'byte 3 of the BackupData block 60..175 (kind unknown) is 0x21 (checksum recomputed)', [
        finding('unknown_range_nonzero', w.file_offset(u_off), 'ft3185_image.backup_b', UNKNOWN_MSG % 0x21)], touched=t)
    me, t = w.set_image(off_tone, (img_byte(wimg, off_tone) & 0xF0) | 15)
    w_case('ft3185_wire_enum_out_of_range', me, 'the tone mode of channel 1 (slot 0) is the code 15 (checksum recomputed)', [
        finding('enum_member', w.file_offset(off_tone), 'ft3185_image.mem_chan', 'tone mode code 15 is not in enum ft3185.tone_mode', '$.channels[0].tone')],
           touched=t)
    mh, t = w.set_image(ff.img_off('header_reserved') + 1, ord('X'))
    w_case('ft3185_wire_header_reserved_other_content', mh, 'byte 1 of the image header bytes 7 to 15 is X (checksum recomputed)', [
        finding('unknown_range_nonzero', w.file_offset(ff.img_off('header_reserved')), 'ft3185_image.header_reserved', UNKNOWN_MSG % ord('F'))],
           touched=t)
    plan = mixed_plan()
    wm = Wire(make_wire(wimg, plan))
    w_case('ft3185_wire_plan_mixed', wm.base, 'the same image sent with frames of 32, 16, 5, 7 and 24 data bytes in turn: a valid stream', [],
           base=base_findings(wimg, wm.to_file))
    return out


def img_byte(img, off):
    return img[off]


def drop_range(findings, w, cut, a, n):
    """The base warnings of a stream with one frame missing: file offsets after the missing frame move up by its size."""
    frame_size = n + 5
    pos = w.frame_of(a)[0]
    out = []
    for f in findings:
        g = dict(f)
        if g['offset'] >= pos + frame_size:
            g['offset'] -= frame_size
        out.append(g)
    return out


def verify(case, dd, base_bytes):
    """Sanity of one case against the spec: the findings name regions that exist and offsets inside them."""
    regions = {r['key']: r for r in dd.fields_doc['regions']}
    for f in case['findings']['findings']:
        if f['region'] not in regions and f['region'] not in {x['format'] for x in dd.fields_doc['regions']}:
            raise GeneratorError('%s: unknown region %s' % (case['name'], f['region']))


def all_cases(dd):
    cases = adms_cases(dd) + rt_cases(dd) + sd_cases(dd) + ft3185_cases(dd)
    names = [c['name'] for c in cases]
    if len(set(names)) != len(names):
        raise GeneratorError('duplicate check case names')
    return cases
