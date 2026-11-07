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


def build(tmp_path, fields=FIELDS, ksy=KSY, enums=ENUMS, undecoded=None):
    for sub in ('schema', 'dictionary', 'ksy'):
        (tmp_path / 'spec' / sub).mkdir(parents=True, exist_ok=True)
    for p in (REAL / 'spec' / 'schema').glob('*.json'):
        shutil.copy(p, tmp_path / 'spec' / 'schema' / p.name)
    for name, doc in (('fields', fields), ('enums', enums), ('version', VERSION), ('undecoded', undecoded)):
        if doc is not None:
            (tmp_path / 'spec' / 'dictionary' / (name + '.json')).write_text(json.dumps(doc))
    (tmp_path / 'spec' / 'ksy' / 'm.ksy').write_text(yaml.safe_dump(ksy))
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
    (root / 'spec' / 'dictionary' / 'protocol_ftx1.json').write_text('{}')
    assert has(spec_check.check(root, quiet=True), 'protocol.schema.json does not exist')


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
