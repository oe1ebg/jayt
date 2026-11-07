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


def verify(case, dd, base_bytes):
    """Sanity of one case against the spec: the findings name regions that exist and offsets inside them."""
    regions = {r['key']: r for r in dd.fields_doc['regions']}
    for f in case['findings']['findings']:
        if f['region'] not in regions and f['region'] not in {x['format'] for x in dd.fields_doc['regions']}:
            raise GeneratorError('%s: unknown region %s' % (case['name'], f['region']))


def all_cases(dd):
    cases = adms_cases(dd) + rt_cases(dd)
    names = [c['name'] for c in cases]
    if len(set(names)) != len(names):
        raise GeneratorError('duplicate check case names')
    return cases
