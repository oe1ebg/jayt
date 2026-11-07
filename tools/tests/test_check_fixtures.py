"""Unit tier for tools/check_fixtures.py: the mutants differ from their base exactly where the findings say."""
import json
import pathlib
import sys

import pytest
from jsonschema import Draft202012Validator

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import check_fixtures as cf  # noqa: E402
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
             'synthetic_ftx1_sd_menu_settings': sd.build_case(sf.case_menu_settings())[0]}
    return dd, {c['name']: c for c in cases}, bases


def test_case_list(env):
    _, cases, _ = env
    assert len(cases) == 20 + 17
    assert {c['findings']['format'] for c in cases.values()} == {'ftx1_adms', 'ftx1_rt', 'ftx1_sd'}
    assert sum(1 for c in cases.values() if c['findings']['format'] == 'ftx1_sd') == 17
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
            assert doc['format'] in r['formats'] or 'ftx1_image' in r['formats']
        keys = [(f['offset'] is None, f['offset'] or 0, f['code']) for f in doc['findings']]
        assert keys == sorted(keys)


def test_mutants_differ_from_the_base_exactly_at_the_findings(env):
    dd, cases, bases = env
    for name, c in cases.items():
        doc = c['findings']
        if doc['input'] != 'file':
            continue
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
