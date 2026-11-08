"""Unit tier for tools/check_fixtures.py: the mutants differ from their base exactly where the findings say."""
import json
import pathlib
import sys

import pytest
from jsonschema import Draft202012Validator

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import check_fixtures as cf  # noqa: E402
import ft3185_fixtures as ff  # noqa: E402
import ft3185_rt_fixtures as fr  # noqa: E402
import make_fixtures as mf  # noqa: E402
import rt_fixtures as rf  # noqa: E402
import sd_fixtures as sf  # noqa: E402

REAL = pathlib.Path(__file__).resolve().parents[2]
CHECK = json.loads((REAL / 'spec' / 'dictionary' / 'check.json').read_text(encoding='utf-8'))
RULES = {r['key']: r for r in CHECK['rules']}
CODES = {c['key']: c for c in CHECK['codes']}
FINDINGS_SCHEMA = json.loads((REAL / 'spec' / 'schema' / 'findings.schema.json').read_text(encoding='utf-8'))


@pytest.fixture(scope='module')
def env():
    dd = mf.Dictionary()
    cases = cf.all_cases(dd)
    adms = mf.build_case(dd, mf.case_basic())[0]
    rt = rf.build_case(rf.case_basic_new())[0]
    sd = sf.Sd(dd)
    bases = {'synthetic_ftx1_adms_basic': adms, 'synthetic_ftx1_rt_basic_new': rt,
             'synthetic_ftx1_sd_memlist_basic': sd.build_case(sf.case_memlist_basic())[0],
             'synthetic_ftx1_sd_menu_settings': sd.build_case(sf.case_menu_settings())[0],
             'synthetic_ft3185_image_basic': ff.build_case(ff.case_image_basic())[0],
             'synthetic_ft3185_rt_basic': ff.build_case(fr.case_rt_basic())[0],
             'synthetic_ft3185_wire_basic': ff.build_case(ff.case_wire_basic())[0]}
    return dd, {c['name']: c for c in cases}, bases


def test_case_list(env):
    _, cases, _ = env
    assert len(cases) == 27 + 17 + 45
    assert {c['findings']['format'] for c in cases.values()} == {'ftx1_adms', 'ftx1_rt', 'ftx1_sd', 'ft3185_image', 'ft3185_rt', 'ft3185_wire'}
    assert sum(1 for c in cases.values() if c['findings']['format'] == 'ftx1_sd') == 17
    assert [sum(1 for c in cases.values() if c['findings']['format'] == f) for f in ('ft3185_image', 'ft3185_rt', 'ft3185_wire')] == [13, 15, 17]
    assert sum(1 for c in cases.values() if c['ext'] == 'json') == 1


def test_findings_validate_and_agree_with_check_json(env):
    _, cases, _ = env
    v = Draft202012Validator(FINDINGS_SCHEMA)
    for name, c in cases.items():
        doc = c['findings']
        assert not list(v.iter_errors(doc)), name
        assert doc['case'] == name
        for f in doc['findings']:
            r = RULES[f['rule']]
            assert (f['code'], f['severity']) == (r['code'], r['severity'])
            assert f['severity'] in CODES[f['code']]['severities']
            assert doc['format'] in r['formats'] or {'ftx1_image', 'ft3185_image'} & set(r['formats'])
        keys = [(f['offset'] is None, f['offset'] or 0, f['code']) for f in doc['findings']]
        assert keys == sorted(keys)


def test_mutants_differ_from_the_base_exactly_at_the_findings(env):
    dd, cases, bases = env
    for name, c in cases.items():
        doc = c['findings']
        if doc['input'] != 'file' or doc['format'].startswith('ft3185'):
            continue                                                  # the FT-3185 mutants have their own tests below
        base, data = bases[doc['base']], c['data']
        offsets = {f['offset'] for f in doc['findings']}
        if doc['format'] == 'ftx1_sd':
            check_sd_mutant(name, base, data, offsets)
            continue
        if name.endswith('truncated'):
            assert data == base[:len(data)] and len(data) < len(base)
            assert offsets == ({len(data)} if doc['format'] == 'ftx1_adms' else {0})
            continue
        if name.endswith(('trailing_bytes', 'tail_nonzero', 'tail_zero')):
            assert data[:len(base)] == base and len(data) > len(base)
            assert all(o == len(base) for o in offsets)
            continue
        diff = {i for i in range(len(base)) if base[i] != data[i]}
        assert len(data) == len(base) and diff, name
        if name.endswith('version_bumped'):
            # the finding is at the start of the version string/number; the changed byte lies inside it
            assert len(diff) == 1 and min(offsets) <= min(diff) <= min(offsets) + 60
        elif name.endswith('newer_version'):
            assert len(offsets) == 2 and max(offsets) in diff
        elif not offsets:
            assert name.startswith(('ftx1_adms_placeholder', 'ftx1_rt_placeholder', 'ftx1_rt_version_')), name   # valid files that differ from the base
        else:
            assert diff == offsets, name


def check_sd_mutant(name, base, data, offsets):
    """A mutant of an SD file differs from its base only where the finding says, plus the eight checksum digits when the
    change is inside the body (the body is obfuscated again and the checksum recomputed, so that it is not a second finding)."""
    banner, line9 = sf.Sd().codec.banner_size, 512
    if name.endswith('truncated'):
        assert data == base[:len(data)] and len(data) < len(base) and offsets == {0}
        return
    if name.endswith('trailing_bytes'):
        assert data[:len(base)] == base and len(data) > len(base) and offsets == {0}
        return
    assert len(data) == len(base)
    diff = {i for i in range(len(base)) if base[i] != data[i]}
    if name.endswith(('banner_kind', 'banner_name', 'banner_version', 'banner_spacing')):
        assert diff and max(diff) < banner and min(offsets) <= min(diff)             # banner only; the body and its checksum stay
    elif name.endswith(('crc_bad', 'banner_text')):
        assert diff == offsets and len(diff) == 1
    elif 'length_field' in name:
        body_diff = {i for i in diff if i >= banner}
        assert len(offsets) == 1 and body_diff <= set(range(banner + 4084, banner + 4098)) and min(offsets) not in body_diff
        assert 1 <= len(diff - body_diff) <= 8
    else:
        body_diff = {i for i in diff if i >= banner}
        assert body_diff == offsets, name                                           # one obfuscated byte per changed body byte
        assert 1 <= len(diff - body_diff) <= 8 and all(line9 <= i < line9 + 62 for i in diff - body_diff)


def test_findings_lie_in_the_regions_they_name(env):
    dd, cases, _ = env
    regions = {r['key']: r for r in dd.fields_doc['regions']}
    for name, c in cases.items():
        doc = c['findings']
        pre = 541 if doc['format'] == 'ftx1_adms' else 430436           # where the radio image starts in the file
        for f in doc['findings']:
            if f['offset'] is None or f['region'] == doc['format']:       # a finding about the whole file or document
                continue
            r = regions[f['region']]
            if doc['format'].startswith('ft3185'):
                if doc['format'] == 'ft3185_wire' and r['format'] == 'ft3185_image':
                    addr = next(a + f['offset'] - pos - 4 for pos, a, n in cf.wire_frames(c['data']) if pos + 4 <= f['offset'] < pos + 4 + n)
                    assert r['offset'] <= addr < r['offset'] + r['size'], (name, f)
                    continue
                lo = r['offset'] + (fr.O_IMG if doc['format'] == 'ft3185_rt' and r['format'] == 'ft3185_image' else 0)
                end = lo + r['size'] if r['size'] else 10 ** 9
                assert lo <= f['offset'] < end or f['offset'] == len(c['data']), (name, f)
                continue
            lo = r['offset'] + (pre if r['format'] == 'ftx1_image' else 576 if r['format'] == 'ftx1_sd_body' else 0)
            end = lo + r['size'] if r['size'] else 10 ** 9              # variable region: open ended
            assert lo <= f['offset'] < end, (name, f)


def test_zero_mutations_start_from_zero_and_unknown_ones_from_the_listed_range(env):
    dd, cases, bases = env
    undecoded = {r['key']: r for r in json.load(open(REAL / 'spec' / 'dictionary' / 'undecoded.json', encoding='utf-8'))['ranges']}
    for name in ('ftx1_adms_zero_region_nonzero', 'ftx1_rt_zero_region_nonzero', 'ftx1_adms_unknown_range_nonzero',
                 'ftx1_rt_unknown_range_nonzero', 'ftx1_sd_memlist_zero_region_nonzero', 'ftx1_sd_menu_zero_region_nonzero',
                 'ftx1_sd_menu_unknown_range_nonzero'):
        c = cases[name]
        f = c['findings']['findings'][0]
        base = bases[c['findings']['base']]
        if c['findings']['format'] == 'ftx1_sd':                  # the base byte is the plain body byte
            fc = sf.Sd().codec
            base, mut = fc.parse_file(base)['body'], fc.parse_file(c['data'])['body']
            off = f['offset'] - fc.banner_size
            assert base[off] == 0 and mut[off] != 0
            assert undecoded[f['region']]['kind'] == ('zero' if 'zero_region' in name else 'unknown')
            continue
        assert base[f['offset']] == 0 and c['data'][f['offset']] != 0
        want = 'zero' if 'zero_region' in name else 'unknown'
        assert undecoded[f['region']]['kind'] == want
        assert f['code'] == ('unknown-bytes' if want == 'zero' else 'known-undecoded')


def test_channel_clarifier_bit_is_a_warning(env):
    _, cases, bases = env
    undecoded = {r['key']: r for r in json.load(open(REAL / 'spec' / 'dictionary' / 'undecoded.json', encoding='utf-8'))['ranges']}
    for bit in ('0x08', '0x10'):
        assert undecoded['ftx1_image.channel_record_unnamed_1_' + bit]['kind'] == 'unknown'
    c = cases['ftx1_rt_channel_clarifier_bit']
    f = c['findings']['findings']
    assert [(x['code'], x['severity']) for x in f] == [('known-undecoded', 'warning')]
    base = bases[c['findings']['base']]
    off = f[0]['offset']
    assert base[off] ^ c['data'][off] == 0x08


def test_valid_extensions_have_no_findings(env):
    _, cases, _ = env
    assert cases['ftx1_rt_tail_zero']['findings']['findings'] == []


def test_newer_version_names_both_findings(env):
    _, cases, _ = env
    for name in ('ftx1_adms_newer_version', 'ftx1_rt_newer_version', 'ftx1_sd_memlist_newer_version'):
        codes = [f['code'] for f in cases[name]['findings']['findings']]
        assert sorted(codes) == ['unknown-bytes', 'unknown-version']


def test_country_missing_document(env):
    _, cases, _ = env
    c = cases['ftx1_rt_country_missing']
    doc = json.loads(c['data'])
    assert 'radio_country' not in doc['vendor']['rtsystems']['conversion']
    base = json.load(open(REAL / 'conformance' / 'files' / 'synthetic_ftx1_rt_basic_new.json', encoding='utf-8'))
    del base['vendor']['rtsystems']['conversion']['radio_country']
    assert doc == base
    f = c['findings']['findings'][0]
    assert (f['code'], f['severity'], f['offset'], f['path']) == (
        'missing-country', 'warning', None, '$.vendor.rtsystems.conversion.radio_country')


def test_corpus_files_equal_the_generator_output(env):
    _, cases, _ = env
    for name, c in cases.items():
        p = REAL / 'conformance' / 'check' / ('%s.%s' % (name, c['ext']))
        assert p.read_bytes() == c['data'], name
        assert json.loads((REAL / 'conformance' / 'check' / (name + '.findings.json')).read_text(encoding='utf-8')) == c['findings']


def test_mutant_refuses_a_change_that_changes_nothing():
    m = cf.Mutant(b'\x00\x01')
    with pytest.raises(mf.GeneratorError):
        m.set(1, 1)
    with pytest.raises(mf.GeneratorError):
        m.replace(0, b'\x05', b'\x06')


def test_banner_spacing_is_a_warning_the_file_still_reads(env):
    _, cases, bases = env
    c = cases['ftx1_sd_memlist_banner_spacing']
    f = c['findings']['findings']
    assert [(x['code'], x['severity'], x['rule']) for x in f] == [('value', 'warning', 'sd_banner_spacing')]
    codec = sf.Sd().codec
    parsed = codec.parse_file(c['data'])
    assert parsed['canonical'] is False and parsed['body'] == codec.parse_file(bases['synthetic_ftx1_sd_memlist_basic'])['body']
    assert codec.build_file(parsed['kind'], parsed['body'], parsed['version']) == bases['synthetic_ftx1_sd_memlist_basic']


# ------------------------------------------------------------------------------------------------- FT-3185
FT_NAMES = lambda cases: [n for n in cases if n.startswith('ft3185_')]
WIRE_RULES = ('ft3185_wire_start', 'ft3185_wire_parse', 'ft3185_wire_end', 'ft3185_wire_trailing', 'ft3185_wire_frame_checksum',
              'ft3185_wire_frame_range', 'ft3185_wire_overlap', 'ft3185_wire_never_sent', 'ft3185_wire_coverage')
RT_RULES = ('ft3185_rt_layout', 'ft3185_rt_header_checksum', 'ft3185_rt_header_constants', 'ft3185_rt_program_versions',
            'ft3185_rt_struct_version', 'ft3185_rt_image_marker')


def ref_wire(data):
    """The wire rules evaluated a second time, from check.json and the frame description alone: [(rule, offset)]."""
    if data[:4] != bytes.fromhex('53030056'):
        return [('ft3185_wire_start', 0)]
    size, out, pos = 6356, [], 4
    got = [False] * size
    while True:
        if pos >= len(data):
            out.append(('ft3185_wire_end', pos))
            end = pos
            break
        if data[pos] == 0x54:
            if pos + 2 > len(data) or data[pos + 1] < 3 or pos + data[pos + 1] + 2 > len(data):
                return [('ft3185_wire_parse', pos)]
            n, a, total = data[pos + 1] - 3, data[pos + 2] << 8 | data[pos + 3], data[pos + 1] + 2
            if sum(data[pos:pos + total - 1]) & 255 != data[pos + total - 1]:
                out.append(('ft3185_wire_frame_checksum', pos + total - 1))
            if a + n > size:
                out.append(('ft3185_wire_frame_range', pos))
            else:
                span = range(a, a + n)
                if any(got[i] for i in span):
                    out.append(('ft3185_wire_overlap', pos))
                if any(16 <= i < 48 for i in span):
                    out.append(('ft3185_wire_never_sent', pos))
                for i in span:
                    got[i] = True
            pos += total
        elif data[pos] == 0x45:
            if pos + 3 > len(data):
                return [('ft3185_wire_parse', pos)]
            end = pos
            if data[pos:pos + 3] != bytes.fromhex('450146'):
                out.append(('ft3185_wire_end', pos))
            pos += 3
            if pos < len(data):
                out.append(('ft3185_wire_trailing', pos))
            break
        else:
            return [('ft3185_wire_parse', pos)]
    if not all(got[i] for i in range(size) if not 16 <= i < 48):
        out.append(('ft3185_wire_coverage', end))
    return out


def ref_rt(data):
    if len(data) != 74113:
        return [('ft3185_rt_layout', 0)]
    p = json.loads((REAL / 'spec' / 'dictionary' / 'normalisation.json').read_text(encoding='utf-8'))
    hp = next(r for r in p['rules'] if r['key'] == 'ft3185_rt_header')['params']
    out = []
    if data[93] != sum(data[:93]) & 255:
        out.append(('ft3185_rt_header_checksum', 93))
    want = {0: bytes([94]), 1: hp['radio_name'].encode().ljust(20, b'\0'), 37: bytes([hp['file_version']]), 38: hp['radio_number'].encode().ljust(10, b'\0')}
    at = {'memory': 48, 'limit': 57, 'home': 66, 'vfo': 75}
    for sec, o in at.items():
        want[o] = hp['offsets'][sec].to_bytes(4, 'little')
        want[o + 4] = hp['counts'][sec].to_bytes(4, 'little')
        want[o + 8] = bytes([hp['groups'][sec]])
    want[84], want[88], want[89] = hp['offsets']['dtmf'].to_bytes(4, 'little'), bytes([hp['groups']['dtmf']]), hp['offsets']['radio_specific'].to_bytes(4, 'little')
    out += [('ft3185_rt_header_constants', o) for o, v in want.items() if data[o:o + len(v)] != v]
    vp = RULES['ft3185_rt_program_versions']['params']
    c = fr.O['common']
    for i, step in enumerate(('new', 'read_from', 'save', 'send_to')):
        v = '%d.%d.%d' % (data[c + 9 * i + 5], data[c + 9 * i + 6], int.from_bytes(data[c + 9 * i + 7:c + 9 * i + 9], 'little'))
        if v not in vp['known'] and not (step in vp['zero_allowed'] and v == '0.0.0'):
            out.append(('ft3185_rt_program_versions', c + 9 * i + 5))
    if data[c + 81] not in RULES['ft3185_rt_struct_version']['params']['known']:
        out.append(('ft3185_rt_struct_version', c + 81))
    m = fr.O['image_state']
    if data[m:m + 9].decode('latin-1') not in p['rules'][[r['key'] for r in p['rules']].index('ft3185_rt_layout_detection')]['params']['markers']:
        out.append(('ft3185_rt_image_marker', m))
    return sorted(out, key=lambda t: t[1])


def test_ft3185_structure_rules_agree_with_a_second_evaluation(env):
    _, cases, _ = env
    for name in FT_NAMES(cases):
        c = cases[name]
        got = sorted((f['rule'], f['offset']) for f in c['findings']['findings'])
        fmt = c['findings']['format']
        if fmt == 'ft3185_wire':
            assert sorted(t for t in got if t[0] in WIRE_RULES) == sorted(ref_wire(c['data'])), name
        elif fmt == 'ft3185_rt':
            assert sorted(t for t in got if t[0] in RT_RULES) == sorted(ref_rt(c['data'])), name
        else:
            assert [t for t in got if t[0] == 'ft3185_image_size'] == ([('ft3185_image_size', 0)] if len(c['data']) != 6356 else []), name


def test_every_ft3185_rule_and_the_generic_ones_have_a_mutant(env):
    _, cases, _ = env
    used = {f['rule'] for n in FT_NAMES(cases) for f in cases[n]['findings']['findings']}
    mine = {k for k, r in RULES.items() if k.startswith('ft3185_')}
    assert mine <= used, mine - used
    assert {'zero_range_nonzero', 'unknown_range_nonzero', 'enum_member', 'field_range'} <= used
    # no rule of a format fires in another format's case
    for n in FT_NAMES(cases):
        fmt = cases[n]['findings']['format']
        for f in cases[n]['findings']['findings']:
            assert fmt in RULES[f['rule']]['formats'] or 'ft3185_image' in RULES[f['rule']]['formats'], (n, f['rule'])


def test_ft3185_mutants_differ_from_their_base_exactly_where_the_case_says(env):
    _, cases, bases = env
    for name in FT_NAMES(cases):
        c = cases[name]
        base, data = bases[c['findings']['base']], c['data']
        if c['touched'] is not None:
            assert len(data) == len(base), name
            assert [i for i in range(len(base)) if base[i] != data[i]] == sorted(c['touched']), name
        elif name.endswith('truncated') or name.endswith('no_end'):
            assert data == base[:len(data)] and len(data) < len(base), name
        elif name.endswith('trailing_bytes'):
            assert data[:len(base)] == base and len(data) > len(base), name
        else:                                                     # frames added, replaced or removed before the end frame
            assert name in ('ft3185_wire_frame_beyond_image', 'ft3185_wire_overlap', 'ft3185_wire_never_sent', 'ft3185_wire_coverage',
                            'ft3185_wire_plan_mixed'), name
            assert data[:4] == base[:4] and data[-3:] == base[-3:] and data[:cf.wire_frames(base)[1][0]] == base[:cf.wire_frames(base)[1][0]]


def test_wire_checksum_finding_names_the_only_wrong_frame(env):
    _, cases, bases = env
    base = bases['synthetic_ft3185_wire_basic']
    assert all(sum(base[p:p + n + 4]) & 255 == base[p + n + 4] for p, a, n in cf.wire_frames(base))
    c = cases['ft3185_wire_checksum_bad']
    wrong = [p + n + 4 for p, a, n in cf.wire_frames(c['data']) if sum(c['data'][p:p + n + 4]) & 255 != c['data'][p + n + 4]]
    (f,) = [f for f in c['findings']['findings'] if f['rule'] == 'ft3185_wire_frame_checksum']
    assert wrong == [f['offset']]
    # the generic cases recompute the checksum of the frame they change, so that no checksum finding is expected there
    for n in ('ft3185_wire_model_code', 'ft3185_wire_zero_region_nonzero', 'ft3185_wire_unknown_range_nonzero', 'ft3185_wire_enum_out_of_range'):
        d = cases[n]['data']
        assert all(sum(d[p:p + k + 4]) & 255 == d[p + k + 4] for p, a, k in cf.wire_frames(d)), n
        assert not [x for x in cases[n]['findings']['findings'] if x['rule'] == 'ft3185_wire_frame_checksum']


def test_wire_coverage_finding_names_the_missing_frame_and_valid_plans_cover_everything(env):
    _, cases, bases = env
    def covered(d):
        got = set()
        for p, a, n in cf.wire_frames(d):
            got |= set(range(a, a + n))
        return got
    full = set(range(0, 16)) | set(range(48, 6356))
    assert covered(bases['synthetic_ft3185_wire_basic']) == full
    assert covered(cases['ft3185_wire_plan_mixed']['data']) == full
    assert cases['ft3185_wire_plan_mixed']['data'] != bases['synthetic_ft3185_wire_basic']
    sizes = {n for p, a, n in cf.wire_frames(cases['ft3185_wire_plan_mixed']['data'])}
    assert {32, 16, 5, 7, 24} <= sizes
    miss = full - covered(cases['ft3185_wire_coverage']['data'])
    assert miss == set(range(336, 368))                           # the 11th data frame: 0x30 + 9 * 32 .. + 31
    (f,) = [f for f in cases['ft3185_wire_coverage']['findings']['findings'] if f['rule'] == 'ft3185_wire_coverage']
    assert f['offset'] == len(cases['ft3185_wire_coverage']['data']) - 3 and '336' in f['message']


def test_ft3185_valid_variants_report_nothing_and_other_content_is_a_warning(env):
    _, cases, _ = env
    for name in ('ft3185_image_region_template', 'ft3185_rt_marker_newimage', 'ft3185_rt_marker_oldimage', 'ft3185_wire_plan_mixed'):
        assert cases[name]['findings']['findings'] == [], name
    # the template form of the header bytes is a listed value; content that is none of the listed values is a warning
    seen = {r['key']: r['values_seen'] for r in json.loads((REAL / 'spec' / 'dictionary' / 'undecoded.json').read_text(encoding='utf-8'))['ranges']
            if r.get('values_seen')}
    # the two padding ranges behind the image of an RT document hold 0xFF in the fixtures (no finding in their expected files)
    assert set(seen) == {'ft3185_image.header_reserved', 'ft3185_image.reserved_1124', 'ft3185_image.reserved_180c', 'ft3185_image.reserved_1874',
                         'ftx1_rt.image_extra_old', 'ftx1_rt.image_extra_new'}
    assert seen['ftx1_rt.image_extra_new'] == ['ff' * 13] and seen['ftx1_rt.image_extra_old'] == ['ff' * 512]
    assert 'ff01ffffffffffffff' in seen['ft3185_image.header_reserved']
    for n, c in cases.items():
        if n.endswith('_other_content'):
            assert [(f['code'], f['severity'], f['rule']) for f in c['findings']['findings']] == [('known-undecoded', 'warning', 'unknown_range_nonzero')], n
            region = c['findings']['findings'][0]['region']
            base = json.loads((REAL / 'conformance' / 'check' / (n + '.findings.json')).read_text(encoding='utf-8'))
            assert region in seen and base['findings'][0]['region'] == region


def test_fatal_ft3185_findings_end_the_check(env):
    _, cases, _ = env
    fatal = {k for k, r in RULES.items() if r['fatal']}
    for n in FT_NAMES(cases):
        fs = cases[n]['findings']['findings']
        if any(f['rule'] in fatal for f in fs):
            assert len(fs) == 1, n
    assert {'ft3185_image_size', 'ft3185_rt_layout', 'ft3185_wire_start', 'ft3185_wire_parse'} <= fatal
