"""Unit tier for tools/spec_check.py: synthetic mini spec trees, data-free and fast."""
import copy
import json
import pathlib
import shutil
import sys

import pytest
import yaml

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import spec_check  # noqa: E402

REAL = pathlib.Path(__file__).resolve().parents[2]
MARK = {'evidence': 'E', 'source': ['capture'], 'doc': 'x'}

FIELDS = {
    'spec_version': '0.1.0',
    'formats': [dict(key='f', name='F', radio='FTX-1', ksy='m::m', layouts=[{'name': 'a', 'size': 4}], **MARK)],
    'regions': [dict(key='r', format='f', layouts=['a'], offset=0, size=4, kind='decoded', name='R', record='rec', **MARK)],
    'records': [dict(key='rec', name='Rec', size=4, ksy='m::rec', **MARK)],
    'fields': [
        dict(key='rec.freq', record='rec', offset=0, size=2, type='u16be', kind='decoded', radios=['FTX-1'], ksy='m::rec.freq', enum='e', **MARK),
        dict(key='rec.lo', record='rec', offset=2, size=1, mask='0x0F', type='bits', kind='decoded', radios=['FTX-1'], ksy='m::rec.lo', **MARK),
        dict(key='rec.hi', record='rec', offset=2, size=1, mask='0xF0', type='bits', kind='decoded', radios=['FTX-1'], ksy='m::rec.hi', **MARK),
        dict(key='rec.pad', record='rec', offset=3, size=1, type='u8', kind='zero', radios=['FTX-1'], ksy='m::rec.pad', **MARK),
    ],
}
ENUMS = {'spec_version': '0.1.0', 'enums': [dict(key='e', name='E', radios=['FTX-1'], values=[{'value': 0, 'name': 'a'}], **MARK)]}
VERSION = {'spec_version': '0.1.0', 'date': '2026-11-07', 'radios': ['FTX-1']}


def entry(i):
    return {'id': i, 'type': 'u1', 'doc': 'x', '-evidence': 'E', '-source': ['capture']}


KSY = {'meta': {'id': 'm'}, 'seq': [], 'types': {'rec': {'seq': [entry('freq'), entry('lo'), entry('hi'), entry('pad')]}}}


UNDECODED = {'spec_version': '0.1.0', 'ranges': [
    dict(key='f.rec_pad', format='f', layouts=['a'], kind='zero', seen='Always zero.', regions=['r'], offset=3, size=1,
         field='rec.pad', **MARK)]}


def build(tmp_path, fields=FIELDS, ksy=KSY, enums=ENUMS, undecoded=None, binding=None):
    for sub in ('schema', 'dictionary', 'ksy'):
        (tmp_path / 'spec' / sub).mkdir(parents=True, exist_ok=True)
    for p in (REAL / 'spec' / 'schema').glob('*.json'):
        shutil.copy(p, tmp_path / 'spec' / 'schema' / p.name)
    for name, doc in (('fields', fields), ('enums', enums), ('version', VERSION), ('undecoded', undecoded),
                      ('binding_api', binding)):
        if doc is not None:
            (tmp_path / 'spec' / 'dictionary' / (name + '.json')).write_text(json.dumps(doc), encoding='utf-8')
    (tmp_path / 'spec' / 'ksy' / 'm.ksy').write_text(yaml.safe_dump(ksy), encoding='utf-8')
    return tmp_path


def run(tmp_path, **kw):
    return spec_check.check(build(tmp_path, **kw), quiet=True, compile=False)


def has(rep, text):
    return any(text in e for e in rep.errors)


def test_passes(tmp_path):
    rep = run(tmp_path)
    assert rep.errors == [] and rep.warnings == []


def test_record_gap(tmp_path):
    f = copy.deepcopy(FIELDS)
    del f['fields'][3]
    assert has(run(tmp_path, fields=f), 'byte 3 is not covered')


def test_overlapping_masks(tmp_path):
    f = copy.deepcopy(FIELDS)
    f['fields'][2]['mask'] = '0xFC'
    assert has(run(tmp_path, fields=f), 'overlaps another field')


def test_incomplete_masks(tmp_path):
    f = copy.deepcopy(FIELDS)
    f['fields'][2]['mask'] = '0x30'
    assert has(run(tmp_path, fields=f), 'not 0xFF')


def test_whole_and_masked(tmp_path):
    f = copy.deepcopy(FIELDS)
    f['fields'][3]['offset'] = 2
    assert has(run(tmp_path, fields=f), 'is both whole-byte')


def test_region_gap(tmp_path):
    f = copy.deepcopy(FIELDS)
    f['regions'][0]['size'] = 3
    assert has(run(tmp_path, fields=f), 'expected 0x4')


def test_missing_ksy_evidence(tmp_path):
    k = copy.deepcopy(KSY)
    del k['types']['rec']['seq'][0]['-evidence']
    assert has(run(tmp_path, ksy=k), '-evidence')


def test_bad_source_kind(tmp_path):
    k = copy.deepcopy(KSY)
    k['types']['rec']['seq'][0]['-source'] = ['some/path.bin']
    assert has(run(tmp_path, ksy=k), "forbidden -source 'some/path.bin'")


def test_dangling_enum(tmp_path):
    e = copy.deepcopy(ENUMS)
    e['enums'][0]['key'] = 'other'
    assert has(run(tmp_path, enums=e), "dangling enum 'e'")


def test_ksy_id_referenced_twice(tmp_path):
    f = copy.deepcopy(FIELDS)
    f['fields'][3]['ksy'] = 'm::rec.hi'
    rep = run(tmp_path, fields=f)
    assert has(rep, 'already used') and has(rep, 'pad is not referenced')


def test_unreferenced_ksy_id(tmp_path):
    k = copy.deepcopy(KSY)
    k['types']['rec']['seq'].append(entry('extra'))
    assert has(run(tmp_path, ksy=k), 'extra is not referenced')


def test_schema_and_version(tmp_path):
    f = copy.deepcopy(FIELDS)
    f['spec_version'] = '9.9.9'
    del f['records'][0]['size']
    rep = run(tmp_path, fields=f)
    assert has(rep, 'differs from version.json') and has(rep, "'size' is a required property")


def test_missing_schema_is_failure(tmp_path):
    root = build(tmp_path)
    (root / 'spec' / 'dictionary' / 'nosuch.json').write_text('{}', encoding='utf-8')
    assert has(spec_check.check(root, quiet=True), 'nosuch.schema.json does not exist')


def test_duplicate_field_key(tmp_path):
    f = copy.deepcopy(FIELDS)
    f['fields'][3]['key'] = 'rec.hi'
    assert has(run(tmp_path, fields=f), "duplicate key 'rec.hi'")


def test_explicit_top_level_id_wins_over_same_named_type(tmp_path):
    # "m::m.rec" names the root seq entry 'rec' even though a type 'rec' exists too
    k = copy.deepcopy(KSY)
    k['seq'] = [entry('rec')]
    f = copy.deepcopy(FIELDS)
    f['regions'][0]['ksy'] = 'm::m.rec'
    rep = run(tmp_path, fields=f, ksy=k)
    assert rep.errors == []


def test_variable_record_exempt_from_tiling(tmp_path):
    f = copy.deepcopy(FIELDS)
    del f['fields'][3]
    f['records'][0]['variable'] = True
    assert not has(run(tmp_path, fields=f), 'not covered')


def test_derived_field_exempt_from_tiling(tmp_path):
    f = copy.deepcopy(FIELDS)
    k = copy.deepcopy(KSY)
    k['types']['rec']['seq'].append(entry('alias'))
    f['fields'].append(dict(key='rec.alias', record='rec', offset=0, size=2, type='u16be', kind='decoded', derived=True,
                            radios=['FTX-1'], ksy='m::rec.alias', **MARK))
    assert run(tmp_path, fields=f, ksy=k).errors == []
    f['fields'][-1]['derived'] = False
    assert has(run(tmp_path, fields=f, ksy=k), 'covered by')


# ------------------------------------------------------------------------------------------------ doc_key resolution

def test_doc_key_resolves(tmp_path):
    f = copy.deepcopy(FIELDS)
    f['fields'][0]['doc_key'] = 'model_code'
    assert run(tmp_path, fields=f).errors == []
    f['fields'][0]['doc_key'] = 'other.nothing_like_this'
    assert has(run(tmp_path, fields=f), "'other.nothing_like_this' does not resolve")


def test_doc_key_of_element_record_is_not_checked(tmp_path):
    f = copy.deepcopy(FIELDS)
    f['regions'][0]['count'] = 1       # an element record: its doc_keys are relative to the entry
    f['fields'][0]['doc_key'] = 'not_in_the_document_root'
    assert not has(run(tmp_path, fields=f), 'does not resolve')


# ------------------------------------------------------------------------------------------------ undecoded.json

def und(**kw):
    u = copy.deepcopy(UNDECODED)
    u['ranges'][0].update(kw)
    return u


def test_undecoded_passes(tmp_path):
    rep = run(tmp_path, undecoded=UNDECODED)
    assert rep.errors == [] and rep.warnings == []


def test_undecoded_field_without_range(tmp_path):
    assert has(run(tmp_path, undecoded={'spec_version': '0.1.0', 'ranges': []}), "field 'rec.pad' (kind zero) has no range")


def test_undecoded_range_outside_region(tmp_path):
    assert has(run(tmp_path, undecoded=und(offset=4)), 'outside region')


def test_undecoded_range_differs_from_field(tmp_path):
    assert has(run(tmp_path, undecoded=und(size=2)), 'differs from field')


def test_undecoded_decoded_region_needs_unknown_field(tmp_path):
    u = und()
    del u['ranges'][0]['field']
    assert has(run(tmp_path, undecoded=u), 'needs an unknown or zero field')


def test_undecoded_field_must_be_unknown_or_zero(tmp_path):
    u = und(field='rec.freq', offset=0, size=2)
    assert has(run(tmp_path, undecoded=u), "has kind 'decoded', not unknown or zero")


def test_undecoded_dangling_references(tmp_path):
    assert has(run(tmp_path, undecoded=und(regions=['nope'])), "dangling region 'nope'")
    assert has(run(tmp_path, undecoded=und(field='nope')), "dangling field 'nope'")
    assert has(run(tmp_path, undecoded=und(format='nope', key='nope.x')), "dangling format 'nope'")


def test_undecoded_overlap(tmp_path):
    u = copy.deepcopy(UNDECODED)
    u['ranges'].append(dict(u['ranges'][0], key='f.again'))
    assert has(run(tmp_path, undecoded=u), 'overlaps')


def test_undecoded_unknown_region_must_be_covered(tmp_path):
    f = copy.deepcopy(FIELDS)
    f['regions'][0]['kind'] = 'unknown'
    del f['regions'][0]['record']
    del f['records']
    del f['fields']
    f['records'], f['fields'] = [], []
    k = copy.deepcopy(KSY)
    k['types'] = {}
    u = {'spec_version': '0.1.0', 'ranges': [dict(key='f.part', format='f', layouts=['a'], kind='unknown', seen='x',
                                                 regions=['r'], offset=0, size=3, **MARK)]}
    assert has(run(tmp_path, fields=f, ksy=k, undecoded=u), 'not fully covered')
    u['ranges'][0]['size'] = 4
    assert not has(run(tmp_path, fields=f, ksy=k, undecoded=u), 'not fully covered')


def test_undecoded_key_prefix_and_schema(tmp_path):
    assert has(run(tmp_path, undecoded=und(key='g.rec_pad')), 'must start with the format key')
    u = und()
    del u['ranges'][0]['seen']
    assert has(run(tmp_path, undecoded=u), "'seen' is a required property")


# ------------------------------------------------------------------------------------------------ menu_*.json

RADIO_SCHEMA = {
    '$schema': 'https://json-schema.org/draft/2020-12/schema', '$id': 'https://jayt.invalid/spec/schema/radio.schema.json',
    'type': 'object', 'properties': {'settings': {'type': 'object', 'additionalProperties': False, 'properties': {
        'level': {'type': 'integer', 'minimum': 0, 'maximum': 9},
        'group': {'type': 'object', 'additionalProperties': False, 'properties': {'mode': {'type': 'string', 'enum': ['A', 'B']}}}}}}}

MENU = {
    'spec_version': '0.1.0', 'radio': 'FTX-1', 'manual_rows': 2,
    'bases': {'image': {'within': 'image', 'offset': 0, 'doc': 'x'}, 'radio_specific': {'within': 'rt_file', 'doc': 'x'}},
    'items': [
        dict(key='01-01-01', group='G', subgroup='S', name='LEVEL', kind='value', digits=1,
             value={'type': 'int', 'min': 0, 'max': 9}, doc_key='settings.level',
             storage={'image': dict(encoding='u16be', cells=[{'offset': 0, 'size': 2, 'field': 'rec.freq'}], **MARK),
                      'rt_copy': dict(base='radio_specific', cells=[{'offset': 10, 'size': 2}], **MARK)},
             evidence='C', source=['cat-manual']),
        dict(key='01-01-02', group='G', subgroup='S', name='MODE', kind='value', digits=1,
             value={'type': 'enum', 'values': [{'code': 0, 'value': 'A'}, {'code': 1, 'value': 'B'}]}, doc_key='settings.group.mode',
             evidence='C', source=['cat-manual']),
    ],
}


def menu_fields():
    f = copy.deepcopy(FIELDS)
    f['fields'][0]['menu'] = '01-01-01'
    f['fields'][0]['doc_key'] = 'settings.level'
    del f['fields'][0]['enum']
    return f


def run_menu(tmp_path, menu=MENU, fields=None, radio=RADIO_SCHEMA):
    root = build(tmp_path, fields=fields or menu_fields(), enums={'spec_version': '0.1.0', 'enums': []})
    (root / 'spec' / 'dictionary' / 'menu_ftx1.json').write_text(json.dumps(menu), encoding='utf-8')
    (root / 'spec' / 'schema' / 'radio.schema.json').write_text(json.dumps(radio), encoding='utf-8')
    return spec_check.check(root, quiet=True, compile=False)


def mutated(fn):
    m = copy.deepcopy(MENU)
    fn(m)
    return m


def test_menu_passes(tmp_path):
    rep = run_menu(tmp_path)
    assert rep.errors == [], rep.errors


def test_menu_key_pattern_and_schema(tmp_path):
    m = mutated(lambda m: m['items'][0].update(key='1-1-1'))
    assert has(run_menu(tmp_path, m), 'does not match')


def test_menu_duplicate_item_key_across_arrays(tmp_path):
    def f(m):
        m['vendor_items'] = [copy.deepcopy(m['items'][1])]
    assert has(run_menu(tmp_path, mutated(f)), "item key '01-01-02' already used")


def test_menu_duplicate_document_key(tmp_path):
    def f(m):
        m['items'][1]['doc_key'] = 'settings.level'
    assert has(run_menu(tmp_path, mutated(f)), "document key 'settings.level' already used")


def test_menu_row_count(tmp_path):
    assert has(run_menu(tmp_path, mutated(lambda m: m.update(manual_rows=3))), 'has 2 rows, the manual has 3')


def test_menu_value_item_needs_spec(tmp_path):
    def f(m):
        del m['items'][1]['value']
    assert has(run_menu(tmp_path, mutated(f)), 'needs a value spec')


def test_menu_value_spec_well_formed(tmp_path):
    def f(m):
        m['items'][0]['value'] = {'type': 'int', 'min': 5, 'max': 1}
        m['items'][1]['value']['values'][1]['code'] = 0
    rep = run_menu(tmp_path, mutated(f))
    assert has(rep, 'min 5 is above max 1') and has(rep, 'duplicate enum code')


def test_menu_defaults_are_values_of_their_items(tmp_path):
    def good(m):
        m['items'][0]['default'] = '3'
        m['items'][1]['default'] = 'B'
        m['items'][1]['default_by_region'] = {'USA': 'A', 'Europe': 'B'}
        m['items'][1]['default_evidence'] = 'E'
        m['items'][1]['default_source'] = ['vendor-file']
    assert run_menu(tmp_path, mutated(good)).errors == []


def test_menu_default_must_be_a_value(tmp_path):
    def f(m):
        m['items'][0]['default'] = '12'
        m['items'][1]['default_by_region'] = {'USA': 'Z'}
    rep = run_menu(tmp_path, mutated(f))
    assert has(rep, "default '12' is not an integer in 0..9") and has(rep, "default 'Z' is no value of the item")
    rep = run_menu(tmp_path, mutated(lambda m: m['items'][1].update(default='C')))
    assert has(rep, "default 'C' is no value of the item")


def test_menu_default_marks_go_together_and_regions_are_known(tmp_path):
    def f(m):
        m['items'][0]['default'] = '1'
        m['items'][0]['default_evidence'] = 'E'
        m['items'][1]['default_by_region'] = {'Mars': 'A'}
    rep = run_menu(tmp_path, mutated(f))
    assert has(rep, 'default_evidence and default_source go together')
    assert has(rep, "region 'Mars' is unknown") or has(rep, 'does not match') or has(rep, 'not one of')


def test_menu_document_key_must_resolve(tmp_path):
    def f(m):
        m['items'][1]['doc_key'] = 'settings.group.nothing'
    assert has(run_menu(tmp_path, mutated(f)), "'settings.group.nothing' does not resolve")


def test_menu_settings_leaf_without_item(tmp_path):
    r = copy.deepcopy(RADIO_SCHEMA)
    r['properties']['settings']['properties']['orphan'] = {'type': 'integer'}
    assert has(run_menu(tmp_path, radio=r), 'settings.orphan: settings leaf without a menu item')


def test_menu_undefined_base(tmp_path):
    def f(m):
        m['items'][0]['storage']['rt_copy']['base'] = 'nowhere'
    assert has(run_menu(tmp_path, mutated(f)), "base 'nowhere' is not defined")


def test_menu_cell_outside_field(tmp_path):
    def f(m):
        m['items'][0]['storage']['image']['cells'][0].update(offset=2)
    assert has(run_menu(tmp_path, mutated(f)), 'lies outside field')


def mirror_fields():
    """The menu toy plus a second layout whose RadioSpecific region holds a copy of region r at offset 10."""
    f = menu_fields()
    f['formats'][0]['layouts'].append({'name': 'b', 'size': 40})
    f['regions'] += [
        dict(key='f.radio_specific', format='f', layouts=['b'], offset=0, size=40, kind='decoded', name='RS', **MARK),
        dict(key='f.rs_r', format='f', layouts=['b'], offset=10, size=4, kind='decoded', name='RS copy of R', record='rec',
             parent='f.radio_specific', copy_of='r', **MARK)]
    return f


def test_menu_rt_copy_agrees_with_settings_copy_region(tmp_path):
    rep = run_menu(tmp_path, fields=mirror_fields())
    assert rep.errors == [], rep.errors

    def f(m):
        m['items'][0]['storage']['rt_copy']['cells'][0]['offset'] = 12
    assert has(run_menu(tmp_path, mutated(f), fields=mirror_fields()), 'lies outside field')


def test_menu_cell_sizes_must_agree(tmp_path):
    def f(m):
        m['items'][0]['storage']['rt_copy']['cells'][0]['size'] = 1
    assert has(run_menu(tmp_path, mutated(f)), 'image cells cover 2 bytes, rt_copy cells 1')


def test_menu_field_must_name_the_item(tmp_path):
    fl = menu_fields()
    del fl['fields'][0]['menu']
    assert has(run_menu(tmp_path, fields=fl), 'does not name this item in its menu attribute')


def test_menu_field_reference_must_exist(tmp_path):
    fl = menu_fields()
    fl['fields'][3]['menu'] = '09-09-09'
    assert has(run_menu(tmp_path, fields=fl), "menu '09-09-09' names no item")


def test_menu_field_reference_must_be_listed_by_the_item(tmp_path):
    fl = menu_fields()
    fl['fields'][3]['menu'] = '01-01-02'
    assert has(run_menu(tmp_path, fields=fl), "item '01-01-02' does not list the field")


def test_menu_field_doc_key_must_match(tmp_path):
    fl = menu_fields()
    fl['fields'][0]['doc_key'] = 'settings.group.mode'
    assert has(run_menu(tmp_path, fields=fl), "has doc_key 'settings.group.mode', the item 'settings.level'")


def test_menu_numbers_of_ft3185_have_no_gap(tmp_path):
    m = {'spec_version': '0.1.0', 'radio': 'FT-3185', 'manual_rows': 2, 'items': [
        dict(key='apo', number=1, name='APO', kind='action', evidence='C', source=['cat-manual']),
        dict(key='beep', number=3, name='BEEP', kind='action', evidence='C', source=['cat-manual'])]}
    assert has(run_menu(tmp_path, m), 'item numbers are not 1..2')


def test_check_value_spec_code():
    rep = spec_check.Report(quiet=True)
    spec_check.check_value_spec('x', {'type': 'code', 'min': 0, 'max': 19, 'scale': {'first': 100, 'step': 50, 'unit': 'Hz'}}, rep)
    assert rep.errors == []
    spec_check.check_value_spec('y', {'type': 'code', 'min': 0, 'max': 19, 'step': 50, 'unit': 'Hz'}, rep)
    assert any('needs a scale' in e for e in rep.errors) and any('no step/unit' in e for e in rep.errors)


def test_doc_parts_and_copy_of(tmp_path):
    f = copy.deepcopy(FIELDS)
    f['fields'][1].update(doc_key='v', doc_part=0, doc_join='.')
    f['fields'][2].update(doc_key='v', doc_part=1, doc_join='.')
    assert not any('doc_part' in e for e in run(tmp_path, fields=f).errors)
    f['fields'][2]['doc_part'] = 0
    assert has(run(tmp_path, fields=f), 'parts are not 0..1 once each')
    del f['fields'][2]['doc_join']
    assert has(run(tmp_path, fields=f), 'doc_part, doc_join and doc_key go together')
    g = copy.deepcopy(FIELDS)
    g['regions'][0]['copy_of'] = 'nowhere'
    assert has(run(tmp_path, fields=g), "dangling region 'nowhere'")


# ------------------------------------------------------------------------------------------------ normalisation.json

def norm_tree(tmp_path, mutate=None):
    """The real spec tree with a mutated normalisation.json."""
    root = tmp_path
    shutil.copytree(REAL / 'spec', root / 'spec')
    path = root / 'spec' / 'dictionary' / 'normalisation.json'
    doc = json.loads(path.read_text(encoding='utf-8'))
    if mutate:
        mutate(doc)
    path.write_text(json.dumps(doc), encoding='utf-8')
    return spec_check.check(root, quiet=True, compile=False)


def rule(doc, key):
    return next(r for r in doc['rules'] if r['key'] == key)


def test_normalisation_real_passes(tmp_path):
    assert norm_tree(tmp_path).errors == []


def test_normalisation_cross_references(tmp_path):
    def f(d):
        rule(d, 'rt_mode_map')['params']['rt_enum'] = 'nope.enum'
        rule(d, 'rt_clarifier')['params']['pairs'][0]['rt_field'] = 'nope'
        rule(d, 'rt_country')['params']['fallback'] = 99
        rule(d, 'tx_derivation')['params']['country_sources']['without_record'] = 98
        rule(d, 'rt_filter_limits')['params']['values'][0]['min'] = 5000
        d['countries'][0]['ars'][0]['low_hz'] = 10 ** 9
        rule(d, 'rt_band_shifts')['params']['bands'][0]['menu_item'] = '01-01-01'
        rule(d, 'rt_direction')['params']['to_radio']['plus']['direction'] = 'UP'
        rule(d, 'rt_vendor_only_keys')['params']['ints'].append('missing_field')
    rep = norm_tree(tmp_path, f)
    for text in ("dangling enum 'nope.enum'", 'ftx1_rt.document_record.nope does not exist', 'fallback country 99 has no table', 'without_record country 98 has no table', 'min is not below max',
                 'is reversed', 'does not have the document key', "'UP' of plus is not in enum", 'missing_field does not exist'):
        assert any(text in e for e in rep.errors), (text, rep.errors[:5])


def test_normalisation_unique_countries_and_schema(tmp_path):
    def f(d):
        d['countries'].append(dict(d['countries'][0], key='again'))
        d['rules'][0]['rule'] = 'nonsense'
    rep = norm_tree(tmp_path, f)
    assert any('country numbers are not unique' in e for e in rep.errors)
    assert any('is not one of' in e for e in rep.errors)


# ------------------------------------------------------------------------------------------------ check.json and conformance

def real_tree(tmp_path, mutate_check=None, conformance=None):
    """The real spec tree (and, when `conformance` is given, a conformance dir built by the callback) with a mutated check.json."""
    shutil.copytree(REAL / 'spec', tmp_path / 'spec')
    path = tmp_path / 'spec' / 'dictionary' / 'check.json'
    doc = json.loads(path.read_text(encoding='utf-8'))
    if mutate_check:
        mutate_check(doc)
    path.write_text(json.dumps(doc), encoding='utf-8')
    if conformance:
        conformance(tmp_path / 'conformance')
    return spec_check.check(tmp_path, quiet=True, compile=False)


def test_check_json_real_passes(tmp_path):
    rep = real_tree(tmp_path)
    assert rep.errors == [], rep.errors[:5]


def test_check_json_cross_references(tmp_path):
    def f(d):
        d['rules'][0]['code'] = 'no-such-code'
        d['rules'][1]['severity'] = 'warning'                       # not allowed for unknown-version
        d['rules'][2]['formats'] = ['nope']
        d['rules'][3]['uses'].append({'file': 'fields.json', 'kind': 'region', 'key': 'nope.region'})
        d['rules'][4]['uses'].append({'file': 'enums.json', 'kind': 'record', 'key': 'x'})
        d['codes'].append(dict(d['codes'][0], key='unused-code'))
    rep = real_tree(tmp_path, f)
    for text in ("unknown code 'no-such-code'", "severity 'warning' is not allowed for code 'unknown-version'", "dangling format 'nope'",
                 "dangling region 'nope.region'", "cannot use kind 'record' of enums.json", 'no rule produces it'):
        assert any(text in e for e in rep.errors), (text, rep.errors[:6])


def test_country_rule_must_name_a_known_warning_code(tmp_path):
    def f(d):
        d['rules'] = [r for r in d['rules'] if r['code'] != 'missing-country']
        d['codes'] = [c for c in d['codes'] if c['key'] != 'missing-country']
    assert any("missing code 'missing-country' is not a code" in e for e in real_tree(tmp_path, f).errors)


def write_check_case(cdir, mutate=None, extra_file=None, mutant=b'abc'):
    cdir.mkdir(parents=True)
    (cdir.parent / 'files').mkdir()
    (cdir.parent / 'files' / 'synthetic_ftx1_adms_basic.FTX-1').write_bytes(b'x')
    doc = {'case': 'c1', 'format': 'ftx1_adms', 'base': 'synthetic_ftx1_adms_basic', 'input': 'file', 'mutation': 'm',
           'findings': [{'code': 'unknown-bytes', 'severity': 'error', 'rule': 'zero_range_nonzero', 'offset': 1,
                         'region': 'ftx1_image.tuner', 'message': 'm'}]}
    if mutate:
        mutate(doc)
    (cdir / 'c1.findings.json').write_text(json.dumps(doc), encoding='utf-8')
    if mutant is not None:
        (cdir / 'c1.FTX-1').write_bytes(mutant)
    if extra_file:
        (cdir / extra_file).write_bytes(b'z')


def test_check_conformance_passes_for_a_consistent_case(tmp_path):
    rep = real_tree(tmp_path, conformance=lambda c: write_check_case(c / 'check'))
    assert rep.errors == [], rep.errors


@pytest.mark.parametrize('mutate, text', [
    (lambda d: d['findings'][0].update(rule='nope'), "unknown rule 'nope'"),
    (lambda d: d['findings'][0].update(severity='warning'), 'disagree with rule zero_range_nonzero'),
    (lambda d: d['findings'][0].update(region='nowhere'), "unknown region 'nowhere'"),
    (lambda d: d['findings'][0].update(offset=99), 'is not inside the 3-byte file'),
    (lambda d: d['findings'][0].update(offset=None), 'is not inside the 3-byte file'),
    (lambda d: d.update(base='gone'), "base fixture 'gone' does not exist"),
    (lambda d: d.update(case='other'), 'differs from the file name'),
    (lambda d: d['findings'].append(dict(d['findings'][0], offset=0)), 'not in the order'),
    (lambda d: d.update(input='document'), 'checks a file, the case is a document'),
    (lambda d: d.pop('mutation'), "'mutation' is a required property"),
])
def test_check_conformance_rejects(tmp_path, mutate, text):
    rep = real_tree(tmp_path, conformance=lambda c: write_check_case(c / 'check', mutate))
    assert any(text in e for e in rep.errors), (text, rep.errors[:4])


def test_check_conformance_needs_mutant_and_findings_together(tmp_path):
    rep = real_tree(tmp_path / 'a', conformance=lambda c: write_check_case(c / 'check', mutant=None))
    assert any('needs exactly one mutant file' in e for e in rep.errors)
    rep = real_tree(tmp_path / 'b', conformance=lambda c: write_check_case(c / 'check', extra_file='lonely.FTX-1'))
    assert any('mutant without findings file' in e for e in rep.errors)


def test_normalisation_case_files_are_validated(tmp_path):
    def conf(c):
        (c / 'normalisation').mkdir(parents=True)
        good = {'rule': 'rt_filter_limits', 'target': 'rtsystems', 'description': 'd', 'document': {}, 'expected': {}, 'notes': []}
        (c / 'normalisation' / 'good.json').write_text(json.dumps(good), encoding='utf-8')
        (c / 'normalisation' / 'badrule.json').write_text(json.dumps(dict(good, rule='rt_band_shifts')), encoding='utf-8')
        (c / 'normalisation' / 'bad.json').write_text(json.dumps({'rule': 'rt_filter_limits'}), encoding='utf-8')
    rep = real_tree(tmp_path, conformance=conf)
    assert any('badrule.json' in e and 'not a nearest_value or channel_convert rule' in e for e in rep.errors)
    assert any('bad.json' in e and 'required property' in e for e in rep.errors)
    assert not any('good.json' in e for e in rep.errors)


# ------------------------------------------------------------------------------------------------ container codec (microSD files)

def real_fields_tree(tmp_path, mutate):
    shutil.copytree(REAL / 'spec', tmp_path / 'spec')
    path = tmp_path / 'spec' / 'dictionary' / 'fields.json'
    doc = json.loads(path.read_text(encoding='utf-8'))
    mutate(doc)
    path.write_text(json.dumps(doc), encoding='utf-8')
    return spec_check.check(tmp_path, quiet=True, compile=False)


def sd_format(doc):
    return next(f for f in doc['formats'] if f['key'] == 'ftx1_sd')


def test_codec_real_passes(tmp_path):
    rep = real_fields_tree(tmp_path, lambda d: None)
    assert rep.errors == [], rep.errors[:5]


def test_codec_banner_must_fit_the_banner_region(tmp_path):
    def f(d):
        sd_format(d)['codec']['banner']['line_width'] = 61
    assert has(real_fields_tree(tmp_path, f), 'lines x (width + line end) is not the size of the banner region')


def test_codec_kinds_must_be_layouts_once(tmp_path):
    def f(d):
        k = sd_format(d)['codec']['kinds']
        k[0]['layout'] = 'nope'
        k[1]['body_type'] = k[0]['body_type']
    rep = real_fields_tree(tmp_path, f)
    assert has(rep, "codec kind 'nope' is not a layout") and has(rep, 'used twice') and has(rep, 'every layout needs exactly one codec kind')


def test_codec_template_and_line_length(tmp_path):
    def f(d):
        sd_format(d)['codec']['banner']['template'] = '{name} {version}'
    assert has(real_fields_tree(tmp_path, f), 'needs {name}, {version} and {checksum}')

    def g(d):
        sd_format(d)['codec']['banner']['template'] = '{name}' + 'x' * 50 + '{version}{checksum}'
    assert has(real_fields_tree(tmp_path / 'b', g), 'longer than the line width')


def test_codec_regions_must_add_up_to_the_layout(tmp_path):
    def f(d):
        next(r for r in d['regions'] if r['key'] == 'ftx1_sd.body')['size'] -= 1
    assert has(real_fields_tree(tmp_path, f), 'do not add up to the size of layout')


def test_assembly_copies_must_have_the_size_of_their_original(tmp_path):
    def f(d):
        next(r for r in d['regions'] if r['key'] == 'ftx1_sd_body.tuner')['copy_of'] = 'ftx1_image.band_select'
    assert has(real_fields_tree(tmp_path, f), 'copy of ftx1_image.band_select has size 13, the region 402')


def test_kaitai_decode_of_sd_fixtures_detects_a_wrong_expected_document(tmp_path):
    import shutil as sh
    if not spec_check.compiler():
        pytest.skip('kaitai-struct-compiler not on PATH')
    pytest.importorskip('kaitaistruct')
    sh.copytree(REAL / 'spec', tmp_path / 'spec')
    files = tmp_path / 'conformance' / 'files'
    files.mkdir(parents=True)
    for p in (REAL / 'conformance' / 'files').glob('synthetic_ftx1_sd_memlist_basic.*'):
        sh.copy(p, files / p.name)
    for p in (REAL / 'conformance' / 'files').glob('synthetic_ftx1_sd_menu_blocks.*'):
        sh.copy(p, files / p.name)
    rep = spec_check.Report(quiet=True)
    spec_check.kaitai_decode(tmp_path, rep)
    assert rep.errors == [], rep.errors
    doc_path = files / 'synthetic_ftx1_sd_memlist_basic.json'
    doc = json.loads(doc_path.read_text(encoding='utf-8'))
    doc['channels'][0]['freq_hz'] += 1
    doc['vendor']['sd_memlist']['container']['banner_version'] = 81
    doc_path.write_text(json.dumps(doc), encoding='utf-8')
    mn_path = files / 'synthetic_ftx1_sd_menu_blocks.json'
    mn = json.loads(mn_path.read_text(encoding='utf-8'))
    mn['vendor']['sd_menu']['prefix_hex'] = '0000'
    mn_path.write_text(json.dumps(mn), encoding='utf-8')
    rep = spec_check.Report(quiet=True)
    spec_check.kaitai_decode(tmp_path, rep)
    assert has(rep, 'freq_hz') and has(rep, 'banner version') and has(rep, 'prefix differs')


def numbered(m, radio, rk=None):
    it = m['items'][0]
    it['numbering'] = dict(program_key='01-02-01', radio=radio, radio_evidence='E', radio_source=['radio'], evidence='C', source=['vendor-program'])
    if rk:
        it['radio'] = dict(key=rk, present='yes', evidence='C', source=['firmware'])


def test_menu_radio_block_passes(tmp_path):
    m = mutated(lambda m: numbered(m, 'program_key', '01-02-01'))
    rep = run_menu(tmp_path, m)
    assert rep.errors == [], rep.errors


def test_menu_program_key_needs_matching_radio_key(tmp_path):
    assert has(run_menu(tmp_path, mutated(lambda m: numbered(m, 'program_key'))), 'radio.key must equal the program key')
    assert has(run_menu(tmp_path, mutated(lambda m: numbered(m, 'program_key', '01-02-02'))), 'radio.key must equal the program key')


def test_menu_radio_key_excludes_open_numbering(tmp_path):
    assert has(run_menu(tmp_path, mutated(lambda m: numbered(m, 'open', '01-02-01'))), 'cannot be open')


def test_menu_radio_key_unique_and_not_another_items_key(tmp_path):
    def dup(m):
        m['items'][0]['radio'] = dict(key='01-02-01', evidence='C', source=['firmware'])
        m['items'][1]['radio'] = dict(key='01-02-01', evidence='C', source=['firmware'])
    assert has(run_menu(tmp_path, mutated(dup)), 'already used')

    def clash(m):
        m['items'][0]['radio'] = dict(key='01-01-02', evidence='C', source=['firmware'])
    assert has(run_menu(tmp_path, mutated(clash)), 'which has no different radio key')

    def shift(m):  # a swap is fine
        m['items'][0]['radio'] = dict(key='01-01-02', evidence='C', source=['firmware'])
        m['items'][1]['radio'] = dict(key='01-01-01', evidence='C', source=['firmware'])
    assert run_menu(tmp_path, mutated(shift)).errors == []


def test_menu_radio_block_schema(tmp_path):
    m = mutated(lambda m: m['items'][0].update(radio=dict(key='1-2', evidence='C', source=['firmware'])))
    assert has(run_menu(tmp_path, m), 'does not match')
    m = mutated(lambda m: m['items'][0].update(radio=dict(present='maybe', evidence='C', source=['firmware'])))
    assert run_menu(tmp_path, m).errors


def _norm_docs(rules):
    nd = {'spec_version': '0.1.0', 'countries': [], 'rules': rules}
    return {'fields.json': {'formats': [{'key': 'f'}, {'key': 'g'}], 'fields': [{'key': 'rec.a'}], 'records': [], 'regions': []},
            'normalisation.json': nd}


def _import_merge(**over):
    item = {'id': 'one', 'text': 't', 'formats': ['f'], 'evidence': 'C', 'source': ['vendor-file'], 'proof': 'p'}
    item.update(over)
    return [{'key': 'import_merge', 'rule': 'import_merge', 'params': {'template_keys': {'f': ['x'], 'f_where': 'y'}, 'items': [item]}, **MARK},
            {'key': 'shape', 'rule': 'document_shape', 'params': {'source_format': 'g'}, **MARK},
            {'key': 'vk', 'rule': 'vendor_keys',
             'params': {'record': 'rec', 'flags': [], 'ints': ['a'], 'document_key': {}, 'pmg_source_row': {'field': 'rec.a'}}, **MARK}]


def _norm_errors(rules):
    rep = spec_check.Report(quiet=True)
    spec_check.check_normalisation(_norm_docs(rules), rep)
    return [e for e in rep.errors if 'exactly one rule' not in e]


def test_import_merge_rule_is_consistent():
    assert _norm_errors(_import_merge()) == []


def test_import_merge_rule_inconsistencies():
    assert any('unknown format' in e for e in _norm_errors(_import_merge(formats=['zz'])))
    assert any('evidence mark' in e for e in _norm_errors(_import_merge(evidence='X')))
    assert any('source' in e for e in _norm_errors(_import_merge(source=['a path'])))
    rules = _import_merge()
    rules[0]['params']['items'].append(copy.deepcopy(rules[0]['params']['items'][0]))
    rules[0]['params']['template_keys']['nope'] = []
    rules[1]['params']['source_format'] = 'nope'
    rules[2]['params']['pmg_source_row']['field'] = 'rec.missing'
    errs = _norm_errors(rules)
    assert any('used twice' in e for e in errs) and any('template_keys' in e for e in errs)
    assert any('not a format' in e for e in errs) and any('pmg_source_row' in e for e in errs)


# ------------------------------------------------------------------------------------------------ binding_api.json

def contract(**edit):
    """The real API contract of the bindings, at the version of the fixture; `edit` is applied by the caller's function."""
    doc = json.loads((REAL / 'spec' / 'dictionary' / 'binding_api.json').read_text(encoding='utf-8'))
    doc['spec_version'] = VERSION['spec_version']
    return doc


def test_the_real_binding_contract_passes(tmp_path):
    rep = run(tmp_path, binding=contract())
    assert rep.errors == [] and rep.warnings == []


@pytest.mark.parametrize('mutate,text', [
    (lambda c: c['functions']['detect']['errors'].append('no_such_kind'), "unknown error kind 'no_such_kind'"),
    (lambda c: c['shapes']['Detected']['keys'].update(x='$Missing'), "unknown shape 'Missing'"),
    (lambda c: c['functions']['detect']['args'][0].update(example={'$sample': 'nope'}), "unknown sample 'nope'"),
    (lambda c: c['functions']['build']['args'][2].update(requires=['nope']), "requires unknown argument 'nope'"),
    (lambda c: c['functions']['check']['args'].insert(0, {'name': 'x', 'type': 'bool', 'optional': True, 'default': False, 'example': True}),
     'required argument data after an optional one'),
    (lambda c: c['functions']['dump']['result'].update(by_arg='nope'), "by_arg 'nope' is no argument"),
    (lambda c: c['error_kinds'][0]['example'].update(function='nope'), "unknown function 'nope'"),
    (lambda c: c['error_kinds'][0]['example']['args'].update(extra=1), "has no argument 'extra'"),
    (lambda c: c['error_kinds'][0]['example']['args'].pop('data'), "required argument 'data' missing"),
    (lambda c: c['error_kinds'].append(dict(c['error_kinds'][0])), 'duplicate kind'),
    (lambda c: c['samples']['ftx1_document'].update(of='nope'), "unknown sample 'nope'"),
    (lambda c: c['shapes']['Detected'].update(optional_keys={'format': 'string'}), 'both required and optional'),
    (lambda c: c['machines']['classes']['Ftx1Write']['options'][0].pop('example'), 'required option target needs an example'),
    (lambda c: c['machines']['classes']['Ftx1Read'].update(path='write'), "path 'write' does not fit the name"),
    (lambda c: c['machines']['classes']['Ftx1Write'].update(path='read'), "path 'read' does not fit the name"),
])
def test_binding_contract_mistakes(tmp_path, mutate, text):
    c = contract()
    mutate(c)
    assert has(run(tmp_path, binding=c), text)


def test_sequence_naming_an_undefined_operator_hint_fails(tmp_path):
    root = build(tmp_path)
    (root / 'conformance' / 'protocol').mkdir(parents=True)
    proto = json.loads((REAL / 'spec' / 'dictionary' / 'protocol_ft3185.json').read_text(encoding='utf-8'))
    assert proto['operator_hints'][0]['key'] == 'push_knob'
    proto['sequences'][0]['operator_hints'] = ['no_such_hint']
    (root / 'spec' / 'dictionary' / 'protocol_ft3185.json').write_text(json.dumps(proto), encoding='utf-8')
    rep = spec_check.check(root, quiet=True, compile=False)
    assert has(rep, "operator hint 'no_such_hint'")


def test_volatile_range_inside_region_passes(tmp_path):
    f = copy.deepcopy(FIELDS)
    f['regions'][0]['volatile'] = dict(ranges=[{'offset': 1, 'size': 2, 'name': 'counter'}], **MARK)
    assert run(tmp_path, fields=f).errors == []


def test_volatile_range_outside_or_overlapping_region_fails(tmp_path):
    f = copy.deepcopy(FIELDS)
    f['regions'][0]['volatile'] = dict(ranges=[{'offset': 3, 'size': 2, 'name': 'counter'}], **MARK)
    assert has(run(tmp_path, fields=f), 'lies outside the region')
    f['regions'][0]['volatile'] = dict(ranges=[{'offset': 0, 'size': 2, 'name': 'a'}, {'offset': 1, 'size': 1, 'name': 'b'}], **MARK)
    assert has(run(tmp_path, fields=f), 'overlaps')


def test_volatile_needs_evidence_and_source(tmp_path):
    f = copy.deepcopy(FIELDS)
    f['regions'][0]['volatile'] = {'ranges': [{'offset': 0, 'size': 1, 'name': 'a'}], 'doc': 'x'}
    assert run(tmp_path, fields=f).errors


# ---------------------------------------------------------------- tables

def table(**kw):
    t = dict(key='ftx1.channels', path='channels', record='rec', identity='position', **MARK)
    t.update(kw)
    return t


def with_tables(*tables):
    f = copy.deepcopy(FIELDS)
    f['tables'] = list(tables)
    return f


def test_tables_pass(tmp_path):
    rep = run(tmp_path, fields=with_tables(
        table(), table(key='ftx1.home', path='home', min_live=5, name={'field': 'rec.freq'}),
        table(key='ft3185.channels', capacity=[{'models': ['A'], 'capacity': 3}])))
    assert rep.errors == [], rep.errors


@pytest.mark.parametrize('drop', ['key', 'path', 'record', 'identity', 'evidence', 'source'])
def test_table_needs_its_members(tmp_path, drop):
    t = table()
    del t[drop]
    assert run(tmp_path, fields=with_tables(t)).errors


@pytest.mark.parametrize('bad', [
    {'identity': 'order'}, {'sort': {'key': 'a', 'direction': 'up'}}, {'min_live': 0}, {'capacity': 0},
    {'capacity': []}, {'capacity': [{'models': [], 'capacity': 1}]}, {'capacity': [{'models': ['A', 'A'], 'capacity': 1}]},
    {'name': {}}, {'name': {'field': 'a', 'other': 'b'}}, {'extra': 1}, {'key': 'Bad Key'}, {'path': ''},
])
def test_table_refuses_bad_values(tmp_path, bad):
    assert run(tmp_path, fields=with_tables(table(**bad))).errors


def test_table_unknown_record(tmp_path):
    assert has(run(tmp_path, fields=with_tables(table(record='nope'))), 'unknown record')


def test_table_path_is_no_list_with_an_entry_address(tmp_path):
    assert has(run(tmp_path, fields=with_tables(table(path='settings'))), 'not a list with an entry address')


def test_two_tables_for_one_list(tmp_path):
    rep = run(tmp_path, fields=with_tables(table(), table(key='ftx1.channels2')))
    assert has(rep, 'has a table already')


def test_table_key_used_twice(tmp_path):
    assert has(run(tmp_path, fields=with_tables(table(), table())), 'duplicate key')


def test_position_table_takes_no_id_field_or_live(tmp_path):
    assert has(run(tmp_path, fields=with_tables(table(id_field='rec.freq'))), 'id_field is not for a position table')
    assert has(run(tmp_path, fields=with_tables(table(live='x'))), 'live is not for a position table')
    assert has(run(tmp_path, fields=with_tables(table(id_key=ID_KEY))), 'id_key is not for a position table')


ID_KEY = {'key': 'slot', 'min': 0, 'max': 9}


def test_id_table_takes_an_id_key(tmp_path):
    t = table(identity='id', id_key=ID_KEY, sort={'key': 'slot', 'direction': 'asc'})
    assert run(tmp_path, fields=with_tables(t)).errors == []


@pytest.mark.parametrize('bad', [
    {'key': 'slot', 'min': 0, 'max': 9, 'other': 1}, {'key': 'slot', 'min': 0}, {'key': 'slot', 'min': 'a', 'max': 9},
])
def test_id_key_refuses_bad_values(tmp_path, bad):
    assert run(tmp_path, fields=with_tables(table(identity='id', id_key=bad))).errors


def test_unset_value_is_an_integer(tmp_path):
    f = copy.deepcopy(FIELDS)
    f['fields'][0]['unset_value'] = 0
    assert not has(run(tmp_path, fields=f), 'unset_value')
    f['fields'][0]['unset_value'] = 'x'
    assert has(run(tmp_path, fields=f), 'unset_value')


def test_table_key_names_a_document(tmp_path):
    assert has(run(tmp_path, fields=with_tables(table(key='zz.channels'))), 'names no document')
