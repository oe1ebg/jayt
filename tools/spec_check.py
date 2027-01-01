#!/usr/bin/env python3
"""Validate the jayt spec (SPEC R1, R2; AGENTS.md "Commands").

Checks, all data-free:
 1. every spec/dictionary/*.json validates against its schema (named by its "$schema" or
    spec/schema/<stem>.schema.json; menu_* -> menu, protocol_* -> protocol); every schema is itself valid;
 2. spec_version of every dictionary file equals dictionary/version.json;
 3. "key" unique inside each top-level array; field keys unique repo-wide; no two objects share a ksy ref;
 4. cross references resolve (field.record/element/enum, region.format/record/parent, format.embeds);
 5. tiling: regions tile each layout without gap/overlap, fields tile each record down to the bit
    (records with variable: true and fields with derived: true are exempt)
    (masks of one byte are disjoint and OR to 0xFF; whole-byte and masked fields never share a byte);
    child regions are absolute offsets inside their parent (gaps there are warnings);
 6. spec/ksy/*.ksy: meta.id == file stem; every seq/instances entry has doc, -evidence in {C,E,?},
    -source = non-empty list of allowed kinds (read from common.schema.json); every dictionary ksy ref
    "<stem>::<type path>[.<id>]" resolves; every seq/instance id is referenced by exactly one object;
 6b. doc_key of every field of a document-root record resolves in spec/schema/radio.schema.json;
 6c. undecoded.json: every range lies inside its regions, inside regions of kind unknown/zero/unused or inside an
    unknown/zero field, matches that field's offset and size, does not overlap another range, and together the ranges
    cover every region of kind unknown/zero and every field of kind unknown/zero;
 6c2. codec and assembly: the banner template, key, checksum and kinds of a format with a `codec` agree with its regions and
    layouts; the regions of a format with an `assembly` are exact copies (same size) of the regions they name;
 6d. menu_*.json (the menu dictionaries): item keys and document keys unique (across both radios), row count equals
    the manual's count stated in the file, value specs well formed, every document key resolves in radio.schema.json and
    every settings leaf of the schema has an item, every storage base exists, and the storage cells agree with
    fields.json (a cell lies in its field, the field names the item in `menu` and carries the item's document key,
    every `menu` reference of a field points at an item that lists the field), and the rt_copy cells lie in the same field
    of the settings-copy region (`copy_of`) as the image cells do in the image, counted from the start of the format's
    `radio_specific` region, which is the base of the rt_copy offsets;
 6e. normalisation.json: country numbers unique, ARS ranges ordered, and every enum, record, field, region and menu item
    that a rule names exists;
 6f. check.json: every rule names a code of the file and one of its severities, its formats exist, and everything it `uses`
    exists (regions, records, fields, formats, enums, undecoded ranges, normalisation rules); every code has a rule; the
    code the country rule names exists; the key the country rule records resolves in radio.schema.json;
 6g. conformance/check and conformance/normalisation: every findings file validates against findings.schema.json, has its
    mutant next to it, names rules, codes, severities and regions that exist (and agree with check.json), has offsets inside
    the mutant and is in the documented order; every normalisation case validates and names a nearest_value rule;
 7. kaitai-struct-compiler (or ksc), when on PATH, compiles every .ksy to python and javascript;
 8. --kaitai: decode conformance/files fixtures (ADMS-19, image, RT .FTX1 and the FTX-1 microSD files: container, key and checksum
    from the `codec` data of the format, then the body) with the generated Python parser and compare channel freq_hz and name (needs the kaitaistruct runtime: `uv run --with kaitaistruct tools/spec_check.py --kaitai`).

Exit 0 when there are no errors. The last line is `spec check: N error(s), M warning(s)`.
"""
import argparse
import hashlib
import importlib.util
import json
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
from collections import defaultdict

import yaml
from jsonschema import Draft202012Validator
from referencing import Registry, Resource
from referencing.jsonschema import DRAFT202012

ROOT = pathlib.Path(__file__).resolve().parents[1]


class Report:
    def __init__(self, quiet=False):
        self.errors, self.warnings, self.quiet = [], [], quiet

    def error(self, where, msg):
        self.errors.append('%s: %s' % (where, msg))
        print('ERROR %s: %s' % (where, msg))

    def warn(self, where, msg):
        self.warnings.append('%s: %s' % (where, msg))
        if not self.quiet:
            print('warning %s: %s' % (where, msg))

    def info(self, msg):
        if not self.quiet:
            print(msg)


def load_json(path, rep):
    try:
        return json.loads(path.read_text(encoding='utf-8'))
    except (OSError, ValueError) as e:
        rep.error(path.name, 'cannot read: %s' % e)
        return None


# ---------------------------------------------------------------- schemas and dictionaries

def load_schemas(root, rep):
    """Returns (registry, {filename: schema})."""
    schemas, resources = {}, []
    for p in sorted((root / 'spec' / 'schema').glob('*.json')):
        s = load_json(p, rep)
        if s is None:
            continue
        schemas[p.name] = s
        res = Resource.from_contents(s, default_specification=DRAFT202012)
        resources.append((p.name, res))
        if '$id' in s:
            resources.append((s['$id'], res))
        try:
            Draft202012Validator.check_schema(s)
        except Exception as e:  # SchemaError
            rep.error('schema/' + p.name, 'invalid schema: %s' % getattr(e, 'message', e))
    return Registry().with_resources(resources), schemas


# The schemas of the JSON that the commands and bindings emit (detect, check, diff, dump, info, build/import).
OUTPUT_SCHEMAS = ('detect', 'check_report', 'diff', 'dump', 'info', 'build_result', 'convert', 'mcp_results', 'machine_results')
SCHEMA_ID_PREFIX = 'https://jayt.invalid/spec/schema/'


def _refs(node):
    """Every "$ref" string below a schema node."""
    if isinstance(node, dict):
        for k, v in node.items():
            if k == '$ref' and isinstance(v, str):
                yield v
            else:
                yield from _refs(v)
    elif isinstance(node, list):
        for v in node:
            yield from _refs(v)


def check_schema_refs(schemas, registry, rep):
    """Every $ref of every schema resolves through the registry; the output schemas exist, carry the id of their
    file and have at least one named definition."""
    for name, s in sorted(schemas.items()):
        base = s.get('$id', name)
        for ref in sorted(set(_refs(s))):
            try:
                registry.resolver(base_uri=base).lookup(ref)
            except Exception as e:  # referencing.exceptions.Unresolvable and friends
                rep.error('schema/' + name, '$ref %r does not resolve: %s' % (ref, getattr(e, 'ref', e) or e))
    for stem in OUTPUT_SCHEMAS:
        name = stem + '.schema.json'
        s = schemas.get(name)
        if s is None:
            rep.error('schema/' + name, 'output schema is missing')
            continue
        if s.get('$id') != SCHEMA_ID_PREFIX + name:
            rep.error('schema/' + name, '$id must be %s%s' % (SCHEMA_ID_PREFIX, name))
        if not s.get('$defs'):
            rep.error('schema/' + name, 'output schema has no named definitions ($defs)')


def schema_name(path, doc):
    ref = doc.get('$schema') if isinstance(doc, dict) else None
    if ref:
        return pathlib.PurePosixPath(ref).name
    stem = path.stem
    for pre in ('menu', 'protocol'):
        if stem.startswith(pre + '_'):
            stem = pre
    return stem + '.schema.json'


def jpath(err):
    return '$' + ''.join('[%d]' % p if isinstance(p, int) else '.%s' % p for p in err.absolute_path)


def check_dictionaries(root, rep, registry, schemas):
    """Schema validation + spec_version. Returns {file name: document}."""
    docs = {}
    files = sorted((root / 'spec' / 'dictionary').glob('*.json'))
    for p in files:
        doc = load_json(p, rep)
        if doc is None:
            continue
        docs[p.name] = doc
        name = schema_name(p, doc)
        if name not in schemas:
            rep.error(p.name, 'schema spec/schema/%s does not exist' % name)
            continue
        v = Draft202012Validator(schemas[name], registry=registry, format_checker=Draft202012Validator.FORMAT_CHECKER)
        for err in sorted(v.iter_errors(doc), key=lambda e: list(map(str, e.absolute_path))):
            rep.error('%s %s' % (p.name, jpath(err)), err.message[:300])
    ver = docs.get('version.json', {}).get('spec_version')
    if 'version.json' not in docs:
        rep.error('version.json', 'missing')
    for n, d in docs.items():
        if isinstance(d, dict) and ver and d.get('spec_version') != ver:
            rep.error('%s $.spec_version' % n, '%r differs from version.json %r' % (d.get('spec_version'), ver))
    return docs


# ---------------------------------------------------------------- keys and cross references

def objects(docs):
    """Yield (file, array name, index, object) for every dict in a top-level array of objects."""
    for fn, d in docs.items():
        if not isinstance(d, dict):
            continue
        for arr, items in d.items():
            if isinstance(items, list):
                for i, o in enumerate(items):
                    if isinstance(o, dict):
                        yield fn, arr, i, o


def check_keys(docs, rep):
    seen = defaultdict(dict)
    field_keys = {}
    for fn, arr, i, o in objects(docs):
        k = o.get('key')
        if k is None:
            continue
        where = '%s $.%s[%d]' % (fn, arr, i)
        if k in seen[(fn, arr)]:
            rep.error(where, 'duplicate key %r (first at index %d)' % (k, seen[(fn, arr)][k]))
        seen[(fn, arr)][k] = i
        if arr == 'fields':
            if k in field_keys:
                rep.error(where, 'field key %r already defined at %s' % (k, field_keys[k]))
            field_keys.setdefault(k, where)


def keyset(docs, fn, arr):
    return {o.get('key') for o in (docs.get(fn, {}).get(arr) or []) if isinstance(o, dict)}


def check_xrefs(docs, rep):
    fl = docs.get('fields.json')
    if not isinstance(fl, dict):
        return
    formats, records, regions = (keyset(docs, 'fields.json', a) for a in ('formats', 'records', 'regions'))
    enums = keyset(docs, 'enums.json', 'enums')
    if 'enums.json' not in docs:
        rep.warn('enums.json', 'missing: enum references cannot be resolved')

    def need(where, kind, val, pool, skip=False):
        if val is not None and not skip and val not in pool:
            rep.error(where, 'dangling %s %r' % (kind, val))

    for arr, props in (('fields', (('record', 'record', records), ('element', 'record', records), ('enum', 'enum', enums))),
                       ('regions', (('format', 'format', formats), ('record', 'record', records), ('parent', 'region', regions), ('copy_of', 'region', regions))),
                       ('formats', (('embeds', 'format', formats),))):
        for i, o in enumerate(fl.get(arr) or []):
            for prop, kind, pool in props:
                need('fields.json $.%s[%d].%s' % (arr, i, prop), kind, o.get(prop), pool, skip=(prop == 'enum' and 'enums.json' not in docs))


def entry_address_lists(radio_schema, doc_def):
    """The dotted paths of the lists with an `x-entry-address` in the document definition `doc_def` of the radio
    schema (at the top of the document or one object below it): the lists an edit can address."""
    props = ((radio_schema or {}).get('$defs', {}).get(doc_def) or {}).get('properties')
    if not isinstance(props, dict):
        return None
    out = set()
    for key, prop in props.items():
        if not isinstance(prop, dict):
            continue
        if 'x-entry-address' in prop:
            out.add(key)
        for k, p in (prop.get('properties') or {}).items():
            if isinstance(p, dict) and 'x-entry-address' in p:
                out.add('%s.%s' % (key, k))
    return out


def check_tables(docs, schemas, rep):
    """Tables of fields.json: the record exists, the path is a list with an entry address in the document of the radio
    the key names (its first segment), one table per list, and id_field / id_key / live only where the identity needs them."""
    fl = docs.get('fields.json')
    if not isinstance(fl, dict):
        return
    records = keyset(docs, 'fields.json', 'records')
    radio = schemas.get('radio.schema.json')
    seen = {}
    for i, t in enumerate(fl.get('tables') or []):
        where = 'fields.json $.tables[%d]' % i
        if not isinstance(t, dict):
            continue
        if t.get('record') not in records:
            rep.error(where + '.record', 'table %r: unknown record %r' % (t.get('key'), t.get('record')))
        if t.get('identity') == 'position':
            for prop in ('id_field', 'id_key', 'live'):
                if prop in t:
                    rep.error(where + '.' + prop, 'table %r: %s is not for a position table' % (t.get('key'), prop))
        doc_def = '%s_document' % str(t.get('key', '')).split('.')[0]
        lists = entry_address_lists(radio, doc_def) if radio else None
        if lists is None:
            if radio:
                rep.error(where + '.key', 'table %r: the first segment of the key names no document of radio.schema.json (%s)' % (t.get('key'), doc_def))
            continue
        if t.get('path') not in lists:
            rep.error(where + '.path', 'table %r: %r is not a list with an entry address in %s' % (t.get('key'), t.get('path'), doc_def))
        elif (doc_def, t['path']) in seen:
            rep.error(where, 'table %r: the list %r has a table already (%s)' % (t.get('key'), t['path'], seen[(doc_def, t['path'])]))
        else:
            seen[(doc_def, t['path'])] = t.get('key')


def check_doc_parts(docs, rep):
    """Fields that form one document value (doc_part) list the parts 0..n-1 once each, with one doc_join."""
    fl = docs.get('fields.json')
    if not isinstance(fl, dict):
        return
    groups = defaultdict(list)
    for i, f in enumerate(fl.get('fields') or []):
        if 'doc_part' in f or 'doc_join' in f:
            if 'doc_part' not in f or 'doc_join' not in f or 'doc_key' not in f:
                rep.error('fields.json $.fields[%d]' % i, 'doc_part, doc_join and doc_key go together')
                continue
            groups[(f['record'], f['doc_key'])].append((f['doc_part'], f['doc_join'], i))
    for (rec, dk), items in groups.items():
        if sorted(p for p, _, _ in items) != list(range(len(items))) or len({j for _, j, _ in items}) != 1:
            rep.error('fields.json $.fields[%d]' % items[0][2], 'doc_key %r of record %r: parts are not 0..%d once each with one doc_join' % (dk, rec, len(items) - 1))


# ---------------------------------------------------------------- tiling

def check_tiling(docs, rep):
    fl = docs.get('fields.json')
    if not isinstance(fl, dict):
        return
    regions = [(i, r) for i, r in enumerate(fl.get('regions') or [])]
    for f in fl.get('formats') or []:
        fk = f.get('key')
        mine = [(i, r) for i, r in regions if r.get('format') == fk]
        names = {l.get('name') for l in f.get('layouts', [])}
        for i, r in mine:
            for ln in r.get('layouts', []):
                if ln not in names:
                    rep.error('fields.json $.regions[%d]' % i, 'layout %r is not a layout of format %r' % (ln, fk))
        for lay in f.get('layouts', []):
            ln, size, var = lay.get('name'), lay.get('size', 0), lay.get('variable', False)
            applicable = [(i, r) for i, r in mine if ln in r.get('layouts', [])]
            top = [x for x in applicable if not x[1].get('parent')]
            tile('format %s layout %s' % (fk, ln), top, 0, size, var, rep, strict=True)
            for pi, p in applicable:
                kids = [x for x in applicable if x[1].get('parent') == p.get('key')]
                if kids:
                    tile('region %s (layout %s)' % (p.get('key'), ln), kids, p['offset'], p['offset'] + p['size'], p['size'] == 0, rep, strict=False,
                     quiet=bool(p.get('copy_of')))
    for ri, rec in enumerate(fl.get('records') or []):
        if rec.get('variable'):
            continue  # canonical offsets, alternatives allowed: the .ksy is the layout authority
        check_record(rec, [(i, f) for i, f in enumerate(fl.get('fields') or [])
                           if f.get('record') == rec.get('key') and not f.get('derived')], rep)


def tile(what, items, start, end, variable, rep, strict, quiet=False):
    """items: [(index, region)]. Gaps are errors when strict, warnings otherwise (not reported when quiet: the children of a copy
    name single bytes inside it); overlaps always errors."""
    gap = rep.error if strict else (lambda *a: None) if quiet else rep.warn
    cur, ended = start, False
    for i, r in sorted(items, key=lambda x: (x[1]['offset'], x[1]['size'])):
        where = 'fields.json $.regions[%d]' % i
        if ended:
            rep.error(where, '%s: region %r follows a variable-size region' % (what, r['key']))
            continue
        if r['offset'] < cur:
            rep.error(where, '%s: region %r at 0x%X overlaps the previous one (ends 0x%X)' % (what, r['key'], r['offset'], cur))
        elif r['offset'] > cur:
            gap(where, '%s: gap 0x%X..0x%X before region %r' % (what, cur, r['offset'], r['key']))
        if r['size'] == 0:
            ended = True
            if not r.get('size_rule'):
                rep.error(where, '%s: size 0 region %r needs size_rule' % (what, r['key']))
        cur = max(cur, r['offset'] + r['size'])
    if not ended and cur != end and not (variable and cur < end):
        (rep.error if cur > end else gap)('fields.json', '%s: regions end at 0x%X, expected 0x%X' % (what, cur, end))
    if not items and strict:
        rep.error('fields.json', '%s: no regions' % what)


def check_record(rec, fields, rep):
    size, whole, masked = rec.get('size', 0), defaultdict(list), defaultdict(list)
    what = 'record %s' % rec.get('key')
    for i, f in fields:
        where = 'fields.json $.fields[%d]' % i
        if f['offset'] + (1 if f.get('mask') else f['size']) > size:
            rep.error(where, '%s: field %r exceeds record size %d' % (what, f['key'], size))
            continue
        if f.get('mask'):
            masked[f['offset']].append((int(f['mask'], 16), f['key'], where))
        else:
            for b in range(f['offset'], f['offset'] + f['size']):
                whole[b].append((f['key'], where))
    for b in range(size):
        w, m = whole.get(b, []), masked.get(b, [])
        if len(w) > 1:
            rep.error(w[1][1], '%s: byte %d covered by %s' % (what, b, ' and '.join(repr(k) for k, _ in w)))
        if w and m:
            rep.error(m[0][2], '%s: byte %d is both whole-byte (%r) and masked (%r)' % (what, b, w[0][0], m[0][1]))
        if m:
            acc = 0
            for mask, k, where in m:
                if acc & mask:
                    rep.error(where, '%s: byte %d: mask of %r (0x%02X) overlaps another field (0x%02X)' % (what, b, k, mask, acc))
                acc |= mask
            if acc != 0xFF and not w:
                rep.error(m[0][2], '%s: byte %d: masks cover 0x%02X, not 0xFF' % (what, b, acc))
        if not w and not m:
            rep.error('fields.json', '%s: byte %d is not covered by any field' % (what, b))



# ---------------------------------------------------------------- doc_key resolution (radio.schema.json)

def _deref(node, schemas):
    """Follow local and cross-file $ref chains; sibling keywords of the $ref are kept."""
    for _ in range(20):
        if not (isinstance(node, dict) and '$ref' in node):
            break
        name, _, frag = node['$ref'].partition('#')
        target = schemas.get(name or 'radio.schema.json')
        for part in [p for p in frag.split('/') if p]:
            target = (target or {}).get(part)
        node = {**{k: v for k, v in node.items() if k != '$ref'}, **(target if isinstance(target, dict) else {})}
    return node


def resolves(node, parts, schemas, depth=0):
    """True when the dotted path `parts` names a property below `node` (arrays are looked through)."""
    node = _deref(node, schemas)
    if not parts:
        return True
    if not isinstance(node, dict) or depth > 40:
        return False
    for kw in ('anyOf', 'oneOf', 'allOf'):
        if any(resolves(b, parts, schemas, depth + 1) for b in node.get(kw, [])):
            return True
    for kw in ('then', 'else'):          # the document is selected by `radio` (if/then/else of radio.schema.json)
        if kw in node and resolves(node[kw], parts, schemas, depth + 1):
            return True
    props = node.get('properties') or {}
    if parts[0] in props and resolves(props[parts[0]], parts[1:], schemas, depth + 1):
        return True
    if 'items' in node and resolves(node['items'], parts, schemas, depth + 1):
        return True
    if node.get('type') == 'object' and 'properties' not in node and node.get('additionalProperties', True) is not False:
        return True       # free-form object: anything below it is allowed
    return False


def root_records(fl):
    """Records whose doc_key paths start at the radio document: placed by a region without count and never used as an element."""
    elements = {f.get('element') for f in fl.get('fields') or [] if f.get('element')}
    elements |= {r.get('record') for r in fl.get('regions') or [] if r.get('count')}
    return {r['record'] for r in fl.get('regions') or [] if r.get('record') and not r.get('count')} - elements


def check_doc_keys(docs, schemas, rep):
    fl = docs.get('fields.json')
    radio = schemas.get('radio.schema.json')
    if not isinstance(fl, dict) or not radio:
        return
    roots = root_records(fl)
    nested = set(roots)         # records reached through uncounted record fields share the document root
    grew = True
    while grew:
        grew = False
        for f in fl.get('fields') or []:
            if f['record'] in nested and f.get('type') == 'record' and f.get('element') and not f.get('count') and f['element'] not in nested:
                nested.add(f['element'])
                grew = True
    for i, f in enumerate(fl.get('fields') or []):
        if f['record'] in nested and f.get('doc_key') and not f.get('derived'):
            parts = f['doc_key'].split('.')
            # the slot bitmaps are exported as per-slot flags of the slot entries
            starts = [radio] + ([{'$ref': '#/$defs/slot_entry'}] if f.get('type') == 'bitmap' else [])
            if not any(resolves(s, parts, schemas) for s in starts):
                rep.error('fields.json $.fields[%d].doc_key' % i, '%r does not resolve in radio.schema.json' % f['doc_key'])


# ---------------------------------------------------------------- undecoded.json

def record_reach(fl):
    """{record: set of records reachable through record-typed fields, itself included}."""
    sub = defaultdict(set)
    for f in fl.get('fields') or []:
        if f.get('type') == 'record' and f.get('element'):
            sub[f['record']].add(f['element'])
    out = {}
    for r in fl.get('records') or []:
        seen, todo = set(), [r['key']]
        while todo:
            k = todo.pop()
            if k not in seen:
                seen.add(k)
                todo.extend(sub[k])
        out[r['key']] = seen
    return out


def check_undecoded(docs, rep):
    ud = docs.get('undecoded.json')
    fl = docs.get('fields.json')
    if not isinstance(ud, dict) or not isinstance(fl, dict):
        return
    formats = {f['key']: f for f in fl.get('formats') or []}
    regions = {r['key']: r for r in fl.get('regions') or []}
    fields = {f['key']: f for f in fl.get('fields') or []}
    placed = {r['record'] for r in regions.values() if r.get('record')}
    reach = record_reach(fl)
    open_kinds = ('unknown', 'zero', 'unused')
    listed_fields, absolute = set(), defaultdict(list)       # absolute: layout -> [(offset, size, key)]
    for i, e in enumerate(ud.get('ranges') or []):
        where = 'undecoded.json $.ranges[%d] (%s)' % (i, e.get('key'))
        fmt = formats.get(e.get('format'))
        if fmt is None:
            rep.error(where, 'dangling format %r' % e.get('format'))
            continue
        if e.get('values_seen') and (e.get('kind') != 'unknown' or any(len(v) != 2 * e.get('size', 0) for v in e['values_seen'])):
            rep.error(where, 'values_seen is only for kind unknown and every value has `size` bytes')
        if not str(e.get('key', '')).startswith(e['format'] + '.'):
            rep.error(where, 'key must start with the format key %r' % (e['format'] + '.'))
        names = {l['name'] for l in fmt.get('layouts', [])}
        for ln in e.get('layouts', []):
            if ln not in names:
                rep.error(where, 'layout %r is not a layout of format %r' % (ln, e['format']))
        fld = None
        if 'field' in e:
            fld = fields.get(e['field'])
            if fld is None:
                rep.error(where, 'dangling field %r' % e['field'])
            else:
                listed_fields.add(e['field'])
                if fld['kind'] not in ('unknown', 'zero'):
                    rep.error(where, 'field %r has kind %r, not unknown or zero' % (e['field'], fld['kind']))
                if not any(fld['record'] in reach.get(rec, ()) for rec in placed):
                    rep.warn(where, 'the record %r of field %r is not placed by any region' % (fld['record'], e['field']))
        if 'regions' not in e:
            continue
        covered = set()
        for rk in e['regions']:
            r = regions.get(rk)
            if r is None:
                rep.error(where, 'dangling region %r' % rk)
                continue
            if r['format'] != e['format']:
                rep.error(where, 'region %r belongs to format %r' % (rk, r['format']))
            for ln in r['layouts']:
                if ln not in e['layouts']:
                    rep.error(where, 'region %r applies to layout %r, which the range does not list' % (rk, ln))
            covered.update(r['layouts'])
            if not (r['offset'] <= e['offset'] and e['offset'] + e['size'] <= r['offset'] + r['size']):
                rep.error(where, 'range 0x%X+%d lies outside region %r (0x%X+%d)' % (e['offset'], e['size'], rk, r['offset'], r['size']))
            if r['kind'] not in open_kinds and not (fld is not None and fld['kind'] in ('unknown', 'zero')):
                rep.error(where, 'region %r has kind %r: the range needs an unknown or zero field' % (rk, r['kind']))
            if fld is not None:
                if r.get('record') != fld['record']:
                    rep.error(where, 'field %r is not a field of the record of region %r' % (e['field'], rk))
                elif fld.get('mask') is None and (e['offset'] != r['offset'] + fld['offset'] or e['size'] != fld['size']):
                    rep.error(where, 'range 0x%X+%d differs from field %r (0x%X+%d)' % (
                        e['offset'], e['size'], e['field'], r['offset'] + fld['offset'], fld['size']))
        for ln in e['layouts']:
            if ln not in covered:
                rep.error(where, 'no listed region applies to layout %r' % ln)
            absolute[ln].append((e['offset'], e['size'], e['key']))
    for ln, items in absolute.items():
        end, last = 0, None
        for off, size, key in sorted(items):
            if off < end:
                rep.error('undecoded.json', 'layout %s: range %r at 0x%X overlaps %r' % (ln, key, off, last))
            if off + size > end:
                end, last = off + size, key
    # completeness: every unknown/zero region and field is listed
    for rk, r in regions.items():
        if r['kind'] not in ('unknown', 'zero') or r['size'] == 0:
            continue
        for ln in r['layouts']:
            hit = sorted((off, size) for off, size, key in absolute[ln]
                         if r['offset'] <= off and off + size <= r['offset'] + r['size'])
            cur = r['offset']
            for off, size in hit:
                if off > cur:
                    break
                cur = max(cur, off + size)
            if cur < r['offset'] + r['size']:
                rep.error('undecoded.json', 'region %r (layout %s) is not fully covered by ranges (first uncovered byte 0x%X)' % (rk, ln, cur))
    for fk, f in fields.items():
        if f['kind'] in ('unknown', 'zero') and fk not in listed_fields:
            rep.error('undecoded.json', 'field %r (kind %s) has no range' % (fk, f['kind']))



# ---------------------------------------------------------------- container codec and assembled bodies

def check_volatile(docs, rep):
    """The volatile ranges of a region lie inside it, do not overlap and are named once."""
    fl = docs.get('fields.json')
    if not isinstance(fl, dict):
        return
    for r in fl.get('regions') or []:
        v = r.get('volatile')
        if not v:
            continue
        where = 'fields.json region %s volatile' % r.get('key')
        end, names = 0, set()
        for g in sorted(v.get('ranges') or [], key=lambda g: g['offset']):
            if g['offset'] < end:
                rep.error(where, 'range %r overlaps the one before it' % g['name'])
            if g['offset'] + g['size'] > r['size']:
                rep.error(where, 'range %r (%d+%d) lies outside the region (%d bytes)' % (g['name'], g['offset'], g['size'], r['size']))
            if g['name'] in names:
                rep.error(where, 'range name %r is used twice' % g['name'])
            names.add(g['name'])
            end = g['offset'] + g['size']


def check_codec(docs, rep):
    """The `codec` of a format (banner template, key, checksum, kinds) agrees with the regions and layouts of the format, and the
    regions of a format with an `assembly` are exact copies of the regions they name (copy_of): same size, target exists."""
    fl = docs.get('fields.json')
    if not isinstance(fl, dict):
        return
    regions = {r['key']: r for r in fl.get('regions') or []}
    for i, f in enumerate(fl.get('formats') or []):
        where = 'fields.json $.formats[%d] (%s)' % (i, f.get('key'))
        c = f.get('codec')
        if c:
            layouts = {l['name']: l for l in f.get('layouts', [])}
            seen_names, seen_types = set(), set()
            for k in c['kinds']:
                if k['layout'] not in layouts:
                    rep.error(where, 'codec kind %r is not a layout of the format' % k['layout'])
                if k['banner_name'] in seen_names or k['body_type'] in seen_types:
                    rep.error(where, 'codec kinds: banner name or body type used twice')
                seen_names.add(k['banner_name'])
                seen_types.add(k['body_type'])
            if set(layouts) != {k['layout'] for k in c['kinds']}:
                rep.error(where, 'every layout needs exactly one codec kind')
            b = c['banner']
            banner = regions.get(f['key'] + '.banner')
            body = regions.get(f['key'] + '.body')
            if banner is None or body is None:
                rep.error(where, 'a format with a codec needs the regions <key>.banner and <key>.body')
            else:
                if (b['line_width'] + len(bytes.fromhex(b['line_end_hex']))) * b['lines'] != banner['size']:
                    rep.error(where, 'codec banner: lines x (width + line end) is not the size of the banner region')
                for ln, l in layouts.items():
                    if banner['size'] + body['size'] != l['size']:
                        rep.error(where, 'banner and body regions do not add up to the size of layout %s' % ln)
            if not all(p in b['template'] for p in ('{name}', '{version}', '{checksum}')):
                rep.error(where, 'codec banner template needs {name}, {version} and {checksum}')
            else:
                longest = max(len(b['template'].format(name=k['banner_name'], version=c['version']['value'], checksum='%08X' % 0)) for k in c['kinds'])
                if longest > b['line_width']:
                    rep.error(where, 'codec banner line is longer than the line width')
            if len(c['obfuscation']['key_hex']) < 2:
                rep.error(where, 'codec key is empty')
        if f.get('assembly'):
            for r in fl.get('regions') or []:
                if r.get('format') != f['key'] or not r.get('copy_of'):
                    continue
                tgt = regions.get(r['copy_of'])
                if tgt is not None and tgt['size'] != r['size']:
                    rep.error('fields.json region %s' % r['key'], 'copy of %s has size %d, the region %d' % (r['copy_of'], tgt['size'], r['size']))


# ---------------------------------------------------------------- menu_*.json

MENU_ARRAYS = ('items', 'vendor_items', 'function_items', 'other_items')


def menu_docs(docs):
    return {n: d for n, d in docs.items() if n.startswith('menu_') and isinstance(d, dict)}


def check_value_spec(where, v, rep):
    """Well-formedness of one value spec beyond what the schema says."""
    t = v.get('type')
    if t in ('int', 'pair'):
        if v['min'] > v['max']:
            rep.error(where, 'min %r is above max %r' % (v['min'], v['max']))
        if v.get('step', 1) <= 0:
            rep.error(where, 'step must be positive')
    elif t == 'enum':
        codes = [e['code'] for e in v['values']]
        texts = [e['value'] for e in v['values']]
        if len(set(codes)) != len(codes):
            rep.error(where, 'duplicate enum code')
        if len(set(map(str, texts))) != len(texts):
            rep.error(where, 'duplicate enum value')
    elif t == 'code':
        if not v.get('scale'):
            rep.error(where, 'a code value needs a scale')
        if v.get('min', 0) < 0 or v.get('min', 0) > v.get('max', 0):
            rep.error(where, 'code range must be 0 <= min <= max')
        if 'step' in v or 'unit' in v:
            rep.error(where, 'a code value has no step/unit of its own (they belong in scale)')
    elif t == 'text_list':
        if v['count'] < 1 or v['chars'] < 1:
            rep.error(where, 'count and chars must be positive')


REGIONS = ('USA', 'Asia', 'Europe')


def check_default(where, it, rep, siblings):
    """The defaults of a menu item (`default`, `default_by_region`, `default_doc`) are values of the item."""
    v = it.get('value')
    texts = []
    if it.get('default') is not None and it.get('kind') == 'value' and not it.get('default_by_region'):
        texts.append(it['default'])      # with a default per region `default` is the text the manual prints
    texts += list((it.get('default_by_region') or {}).values())
    if not v:
        return
    for text in texts:
        t = v.get('type')
        if t == 'enum':
            if text not in {str(e['value']) for e in v['values']}:
                rep.error(where, 'default %r is no value of the item' % text)
        elif t == 'int':
            if not re.fullmatch(r'-?\d+', text) or not v['min'] <= int(text) <= v['max']:
                rep.error(where, 'default %r is not an integer in %d..%d' % (text, v['min'], v['max']))
        elif t == 'pair':
            m = re.fullmatch(r'(\d+)\.(\d+)', text)
            if not m or not all(v['min'] <= int(g) <= v['max'] for g in m.groups()):
                rep.error(where, 'default %r is not a pair in %d..%d' % (text, v['min'], v['max']))
        elif t == 'text_list' and text != '':
            rep.error(where, 'the default of a text list is the empty text')
    for r in (it.get('default_by_region') or {}):
        if r not in REGIONS:
            rep.error(where, 'region %r is unknown' % r)
    if it.get('default_doc') is not None and v.get('type') != 'function_list':
        rep.error(where, 'default_doc is only for a function list')
    elif it.get('default_doc') is not None:
        keys = {i_['key'] for arr in MENU_ARRAYS for i_ in (siblings.get(arr) or [])}
        for slot, item in it['default_doc'].items():
            if not re.fullmatch(r'F[1-9]', slot) or item not in keys:
                rep.error(where, 'default_doc %s: %r is no function slot or menu item' % (slot, item))
    has = it.get('default') is not None or it.get('default_by_region') or it.get('default_doc') is not None
    if (it.get('default_evidence') or it.get('default_source')) and not has:
        rep.error(where, 'a default mark without a default')
    if bool(it.get('default_evidence')) != bool(it.get('default_source')):
        rep.error(where, 'default_evidence and default_source go together')


def schema_settings_leaves(radio, schemas):
    """{dotted path below `settings`: node} for every leaf: a node without properties; a node named by `leaf_paths` is
    handled by the caller (objects that are leaves because an item names them)."""
    out = {}

    def walk(node, path):
        node = _deref(node, schemas)
        props = node.get('properties') if isinstance(node, dict) else None
        if props is None:
            out[path] = node
            return
        out[path] = node
        for k, v in props.items():
            walk(v, path + '.' + k)
    nodes = [(radio.get('properties') or {}).get('settings')]
    for doc in ('ftx1_document', 'ft3185_document'):      # one settings tree per radio document
        nodes.append((((radio.get('$defs') or {}).get(doc) or {}).get('properties') or {}).get('settings'))
    for n in nodes:
        if n:
            walk(n, 'settings')
    return out


def check_menu(docs, schemas, rep):
    mds = menu_docs(docs)
    if not mds:
        return
    fl = docs.get('fields.json') if isinstance(docs.get('fields.json'), dict) else {}
    fields = {f['key']: f for f in fl.get('fields') or []}
    regions_of = defaultdict(list)            # record -> regions of the radio image that place it
    rs_regions_of = defaultdict(list)         # record -> regions of the vendor program's settings copy that place it
    rs_base = {}                              # format -> offset of the region that storage.rt_copy offsets start at
    for r in fl.get('regions') or []:
        if r.get('record') and r.get('copy_of'):
            rs_regions_of[r['record']].append(r)
        elif r.get('record'):
            regions_of[r['record']].append(r)
        if r.get('key') == r.get('format', '') + '.radio_specific':
            rs_base[r['format']] = r['offset']
    all_dk = {}
    all_items = {}                       # (file, key) -> item
    for fn, d in sorted(mds.items()):
        bases = d.get('bases') or {}
        seen_keys = {}
        radio_keys = {}                  # key the radio itself uses -> where it is declared
        for arr in MENU_ARRAYS:
            for i, it in enumerate(d.get(arr) or []):
                where = '%s $.%s[%d] (%s)' % (fn, arr, i, it.get('key'))
                k = it.get('key')
                if k in seen_keys:
                    rep.error(where, 'item key %r already used at %s' % (k, seen_keys[k]))
                seen_keys.setdefault(k, where)
                all_items[(fn, k)] = it
                v = it.get('value')
                if it.get('kind') == 'value' and v is None:
                    rep.error(where, 'an item of kind value needs a value spec (type unspecified when the manual prints none)')
                if v:
                    check_value_spec(where + '.value', v, rep)
                    check_default(where, it, rep, d)
                dk = it.get('doc_key')
                if dk:
                    if dk in all_dk:
                        rep.error(where, 'document key %r already used by %s' % (dk, all_dk[dk]))
                    all_dk.setdefault(dk, where)
                    if not v:
                        rep.error(where, 'an item with a document key needs a value spec')
                num = it.get('numbering')
                if num and num['program_key'] == k:
                    rep.error(where + '.numbering', 'program_key equals the item key')
                rk = (it.get('radio') or {}).get('key')
                if num and num.get('radio') == 'program_key' and rk != num['program_key']:
                    rep.error(where + '.radio', 'numbering.radio is program_key, so radio.key must equal the program key %s (found %r)' % (num['program_key'], rk))
                if num and rk and num.get('radio') == 'open':
                    rep.error(where + '.numbering', 'the item has a radio key, so numbering.radio cannot be open')
                if rk:
                    if rk == k:
                        rep.error(where + '.radio', 'radio.key equals the item key; leave it out')
                    if rk in radio_keys:
                        rep.error(where + '.radio', 'radio key %r already used by %s' % (rk, radio_keys[rk]))
                    radio_keys.setdefault(rk, where)
                st = it.get('storage') or {}
                for part in ('image', 'rt_copy'):
                    s = st.get(part)
                    if not s:
                        continue
                    b = s.get('base')
                    if (part == 'rt_copy' or b) and b not in bases:
                        rep.error(where + '.storage.' + part, 'base %r is not defined in bases' % (b,))
                if st.get('image') and st.get('rt_copy') and (v or {}).get('type') != 'text_list':
                    a = sum(c['size'] for c in st['image']['cells'])
                    b = sum(c['size'] for c in st['rt_copy']['cells'])
                    if a != b:
                        rep.error(where + '.storage', 'image cells cover %d bytes, rt_copy cells %d' % (a, b))
                img = st.get('image')
                if img:
                    if v and v.get('type') in ('int', 'enum', 'code') and img['encoding'] in ('composite', 'text'):
                        rep.error(where, 'a numeric value cannot use %s storage' % img['encoding'])
                    if v and v.get('type') == 'text' and img['encoding'] not in ('text', 'composite'):
                        rep.error(where, 'a text value needs text or composite storage')
                    if img['encoding'] == 'composite' and len(img['cells']) < 2:
                        rep.error(where, 'composite storage needs at least two cells')
                    for c in img['cells']:
                        fk = c.get('field')
                        if not fk:
                            continue
                        f = fields.get(fk)
                        ref = where + '.storage.image'
                        if f is None:
                            rep.error(ref, 'dangling field %r' % fk)
                            continue
                        if d.get('radio') not in f.get('radios', []):
                            rep.error(ref, 'field %r does not belong to radio %s' % (fk, d.get('radio')))
                        m = f.get('menu')
                        ms = [m] if isinstance(m, str) else (m or [])
                        if k not in ms:
                            rep.error(ref, 'field %r does not name this item in its menu attribute' % fk)
                        if len(img['cells']) == 1 and len(ms) == 1 and dk and f.get('doc_key') != dk:
                            rep.error(ref, 'field %r has doc_key %r, the item %r' % (fk, f.get('doc_key'), dk))
                        regs = regions_of.get(f['record'], [])
                        offs = {r['offset'] for r in regs}
                        if len(offs) == 1 and not img.get('base'):
                            lo = next(iter(offs)) + f['offset']
                            hi = lo + f['size']
                            if not (lo <= c['offset'] and c['offset'] + c['size'] <= hi):
                                rep.error(ref, 'cell 0x%X+%d lies outside field %r (0x%X+%d)' % (c['offset'], c['size'], fk, lo, f['size']))
                            elif f.get('count') is None and f['kind'] != 'unknown' and (c['offset'], c['size']) != (lo, f['size']) and not f.get('mask'):
                                rep.error(ref, 'cell 0x%X+%d differs from field %r (0x%X+%d)' % (c['offset'], c['size'], fk, lo, f['size']))
                        # the vendor program's copy: the cell of rt_copy at the same position lies in the same field of
                        # the mirror region, counted from the start of the RadioSpecific region (the base of rt_copy)
                        rt = st.get('rt_copy')
                        rregs = rs_regions_of.get(f['record'], [])
                        if rt and len(rregs) == 1 and len(img['cells']) == len(rt['cells']) and rregs[0]['format'] in rs_base:
                            k_ = img['cells'].index(c)
                            rc = rt['cells'][k_]
                            rlo = rregs[0]['offset'] - rs_base[rregs[0]['format']] + f['offset']
                            if not (rlo <= rc['offset'] and rc['offset'] + rc['size'] <= rlo + f['size']):
                                rep.error(where + '.storage.rt_copy', 'cell 0x%X+%d lies outside field %r of the settings copy (0x%X+%d)' % (
                                    rc['offset'], rc['size'], fk, rlo, f['size']))
            if arr == 'items':
                n = d.get('manual_rows')
                if n is None:
                    rep.error(fn, 'manual_rows (the number of rows of the manual) is missing')
                elif n != len(d['items']):
                    rep.error(fn, 'items has %d rows, the manual has %d' % (len(d['items']), n))
        item_by_key = {it.get('key'): it for arr in MENU_ARRAYS for it in d.get(arr) or []}
        for rk, where in radio_keys.items():
            other = item_by_key.get(rk)
            if other is not None and (other.get('radio') or {}).get('key') in (None, rk):
                rep.error(where + '.radio', 'radio key %r is also the key of item %r, which has no different radio key' % (rk, other.get('name')))
        if d.get('radio') == 'FT-3185':
            nums = sorted(it.get('number', 0) for it in d.get('items') or [])
            if nums != list(range(1, len(nums) + 1)):
                rep.error(fn, 'item numbers are not 1..%d without gap' % len(nums))
    # fields -> items
    ms_by_radio = {}
    for (fn, k), it in all_items.items():
        ms_by_radio.setdefault(mds[fn].get('radio'), {})[k] = it
    for fk, f in fields.items():
        m = f.get('menu')
        if m is None:
            continue
        for k in ([m] if isinstance(m, str) else m):
            hit = [ms_by_radio.get(r, {}).get(k) for r in f.get('radios', [])]
            it = next((x for x in hit if x), None)
            if it is None:
                rep.error('fields.json field %s' % fk, 'menu %r names no item' % k)
                continue
            cells = ((it.get('storage') or {}).get('image') or {}).get('cells') or []
            if fk not in [c.get('field') for c in cells]:
                rep.error('fields.json field %s' % fk, 'item %r does not list the field in its image cells' % k)
    # document keys <-> radio.schema.json
    radio = schemas.get('radio.schema.json')
    if radio:
        for dk, where in all_dk.items():
            if not resolves(radio, dk.split('.'), schemas):
                rep.error(where, 'document key %r does not resolve in radio.schema.json' % dk)
        leaves = schema_settings_leaves(radio, schemas)
        for path, node in leaves.items():
            if path == 'settings' or path in all_dk or any(path.startswith(dk + '.') for dk in all_dk):
                continue                     # an item names it or an object above it
            if any(p.startswith(path + '.') for p in all_dk):
                continue                     # a group
            if 'properties' not in (_deref(node, schemas) or {}):
                rep.error('radio.schema.json %s' % path, 'settings leaf without a menu item')

IMPORT_SOURCES = {'cat-manual', 'operating-manual', 'firmware', 'vendor-file', 'vendor-program', 'radio', 'capture'}


def check_normalisation(docs, rep, schemas=None):
    """normalisation.json: countries are well formed and numbered once, and every key a rule names exists (enums,
    records, fields, regions, menu items)."""
    nd = docs.get('normalisation.json')
    if not isinstance(nd, dict):
        return
    fl = docs.get('fields.json') or {}
    enums = keyset(docs, 'enums.json', 'enums')
    records = {r['key']: r for r in fl.get('records') or []}
    fields = {f['key'] for f in fl.get('fields') or []}
    regions = keyset(docs, 'fields.json', 'regions')
    menu_dk = {it.get('doc_key'): it.get('key') for n, d in docs.items() if n.startswith('menu_') and isinstance(d, dict)
               for arr in MENU_ARRAYS for it in d.get(arr) or []}
    menu_keys = set(menu_dk.values())
    numbers = [c['number'] for c in nd.get('countries') or []]
    if len(set(numbers)) != len(numbers):
        rep.error('normalisation.json $.countries', 'country numbers are not unique')
    for c in nd.get('countries') or []:
        for e in c['ars']:
            if e['low_hz'] > e['high_hz']:
                rep.error('normalisation.json country %s' % c['key'], 'ARS range %d..%d is reversed' % (e['low_hz'], e['high_hz']))
    kinds = defaultdict(list)
    for r in nd.get('rules') or []:
        kinds[r['rule']].append(r)
        where = 'normalisation.json rule %s' % r['key']
        p = r['params']

        def need_field(rec, name):
            if '%s.%s' % (rec, name) not in fields:
                rep.error(where, 'field %s.%s does not exist' % (rec, name))

        def need_enum(k):
            if k not in enums:
                rep.error(where, 'dangling enum %r' % k)
        k = r['rule']
        if k == 'country':
            if p.get('fallback') not in numbers:
                rep.error(where, 'fallback country %r has no table' % (p.get('fallback'),))
            radio = (schemas or {}).get('radio.schema.json')
            if radio and not resolves(radio, p['recorded_in'].split('.'), schemas):
                rep.error(where, 'recorded_in %r does not resolve in radio.schema.json' % p['recorded_in'])
            codes = {c['key'] for c in (docs.get('check.json') or {}).get('codes', [])}
            if 'check.json' in docs and p['missing']['code'] not in codes:
                rep.error(where, 'missing code %r is not a code of check.json' % p['missing']['code'])
        elif k == 'tx_derivation':
            if p['country_sources']['without_record'] not in numbers:
                rep.error(where, 'without_record country %r has no table' % p['country_sources']['without_record'])
        elif k == 'nearest_value':
            for v in p['values']:
                if v['min'] >= v['max']:
                    rep.error(where, '%s: min is not below max' % v['key'])
        elif k == 'band_shifts':
            for b in p['bands']:
                if b['low_hz'] >= b['high_hz']:
                    rep.error(where, 'band %s: range is reversed' % b['band'])
                if menu_dk.get(b['doc_key']) != b['menu_item']:
                    rep.error(where, 'band %s: menu item %r does not have the document key %r' % (b['band'], b['menu_item'], b['doc_key']))
        elif k == 'direction':
            nums = p['rt_numbers']
            if len(set(nums.values())) != len(nums):
                rep.error(where, 'RT direction numbers are not unique')
            if set(p['to_radio']) != set(nums) | {'other'}:
                rep.error(where, 'to_radio must cover every RT direction and `other`')
            names = {v['name'] for e in (docs.get('enums.json') or {}).get('enums', []) if e['key'] == 'ftx1.rpt_dir' for v in e['values']}
            for n, t_ in p['to_radio'].items():
                if t_['direction'] not in names:
                    rep.error(where, 'radio direction %r of %s is not in enum ftx1.rpt_dir' % (t_['direction'], n))
        elif k == 'enum_map':
            need_enum(p['rt_enum'])
            need_enum(p['radio_enum'])
        elif k in ('bit_crossing', 'byte_crossing'):
            pairs = p.get('pairs') or [p]
            for pr in pairs:
                need_field('ftx1_rt.document_record', pr['rt_field'])
                need_field(p['radio_record'], pr['radio_field'])
        elif k == 'filter_to_image':
            ir = records.get(p['image_record'], {}).get('size', 0)
            fs = records.get('ftx1_rt.filter_record', {}).get('size', 0)
            for e in p['map']:
                if e['image_offset'] + e['size'] > ir or e['filter_offset'] + e['size'] > fs:
                    rep.error(where, 'map entry %r lies outside its record' % e)
        elif k == 'vendor_keys':
            for n in p['flags'] + p['ints']:
                need_field(p['record'], n)
            if len(set(p['flags'] + p['ints'])) != len(p['flags'] + p['ints']):
                rep.error(where, 'a field is listed twice')
            for n in p['document_key']:
                if n not in p['flags'] + p['ints']:
                    rep.error(where, 'document_key names %r, which is not listed' % n)
            psr = p.get('pmg_source_row')
            if psr and psr['field'] not in fields:
                rep.error(where, 'pmg_source_row names the missing field %r' % psr['field'])
        elif k == 'import_merge':
            fmt_keys = {f_['key'] for f_ in fl.get('formats') or []}
            ids = [i['id'] for i in p['items']]
            if len(set(ids)) != len(ids):
                rep.error(where, 'an item id is used twice')
            for i in p['items']:
                if not set(i['formats']) <= fmt_keys:
                    rep.error(where, 'item %s names the unknown format(s) %s' % (i['id'], sorted(set(i['formats']) - fmt_keys)))
                if i['evidence'] not in ('C', 'E', '?'):
                    rep.error(where, 'item %s has the evidence mark %r' % (i['id'], i['evidence']))
                if not i['source'] or not set(i['source']) <= IMPORT_SOURCES:
                    rep.error(where, 'item %s has the source %r' % (i['id'], i['source']))
            for fk in p['template_keys']:
                if fk.split('_where')[0] not in fmt_keys:
                    rep.error(where, 'template_keys names the unknown format %r' % fk)
        elif k == 'template_free':
            ranges = {u_['key']: u_ for u_ in (docs.get('undecoded.json') or {}).get('ranges', [])}
            known_fmt = {f_['key'] for f_ in fl.get('formats') or []}
            for fk, f_ in p['formats'].items():
                base = fk[:-len('_memlist')] if fk.endswith('_memlist') else fk[:-len('_menu')] if fk.endswith('_menu') else fk
                if base not in known_fmt:
                    rep.error(where, 'unknown format %r' % fk)
                if not f_['allowed'] and not f_.get('refusal'):
                    rep.error(where, 'format %s is refused without a text' % fk)
                if f_.get('same_as') and f_['same_as'] not in p['formats']:
                    rep.error(where, 'format %s: same_as %r is not a format of the rule' % (fk, f_['same_as']))
                ids = [s_['id'] for s_ in f_.get('statements', [])]
                if len(set(ids)) != len(ids):
                    rep.error(where, 'format %s: a statement id is used twice' % fk)
                for s_ in f_.get('statements', []):
                    if s_['evidence'] not in ('C', 'E', '?') or not s_['source'] or not set(s_['source']) <= IMPORT_SOURCES:
                        rep.error(where, 'format %s statement %s: evidence %r source %r' % (fk, s_['id'], s_['evidence'], s_['source']))
                pv = f_.get('program_version_from')
                if pv and pv not in {r_['key'] for r_ in (docs.get('check.json') or {}).get('rules', [])}:
                    rep.error(where, 'format %s: program_version_from %r is no rule of check.json' % (fk, pv))
                for rk, hx in (f_.get('fillers') or {}).items():
                    seen = (ranges.get(rk) or {}).get('values_seen') or []
                    if hx not in seen:
                        rep.error(where, 'filler of %s is not one of the values_seen of the undecoded range' % rk)
            if sorted(p['regions']) != sorted(REGIONS):
                rep.error(where, 'regions must be %s' % (REGIONS,))
        elif k == 'document_shape':
            if p['source_format'] not in {f_['key'] for f_ in fl.get('formats') or []}:
                rep.error(where, 'source_format %r is not a format' % p['source_format'])
        elif k == 'layout_detection':
            for rk in p['marker_regions'].values():
                if rk not in regions:
                    rep.error(where, 'dangling region %r' % rk)
        elif k == 'undecoded_listing':
            for rk in p['entry_records']:
                if rk not in records:
                    rep.error(where, 'dangling record %r' % rk)
        elif k == 'slots':
            if len(p['labels']) != 5:
                rep.error(where, 'labels must name the five slot categories')
    for k in ('country', 'band_shifts', 'direction', 'tx_derivation'):
        if len(kinds[k]) != 1:
            rep.error('normalisation.json', 'exactly one rule of kind %r is needed' % k)


USES_POOL = {('fields.json', 'format'): ('fields.json', 'formats'), ('fields.json', 'region'): ('fields.json', 'regions'),
             ('fields.json', 'record'): ('fields.json', 'records'), ('fields.json', 'field'): ('fields.json', 'fields'),
             ('enums.json', 'enum'): ('enums.json', 'enums'), ('undecoded.json', 'undecoded'): ('undecoded.json', 'ranges'),
             ('normalisation.json', 'rule'): ('normalisation.json', 'rules')}


def check_binding_api(docs, rep):
    """binding_api.json: every `$Shape` a type names exists, the errors a function lists are error kinds, every example
    names a real function, real arguments and real samples, optional arguments come after the required ones."""
    ba = docs.get('binding_api.json')
    if not isinstance(ba, dict):
        return
    kinds = [k['name'] for k in ba.get('error_kinds') or []]
    if len(set(kinds)) != len(kinds):
        rep.error('binding_api.json error_kinds', 'duplicate kind')
    shapes = ba.get('shapes') or {}
    samples = ba.get('samples') or {}
    funcs = ba.get('functions') or {}

    def check_type(where, t):
        for ref in re.findall(r'\$([A-Za-z0-9]+)', t):
            if ref not in shapes:
                rep.error(where, 'unknown shape %r' % ref)

    def check_value(where, v):
        if isinstance(v, dict):
            if set(v) == {'$sample'}:
                if v['$sample'] not in samples:
                    rep.error(where, 'unknown sample %r' % v['$sample'])
            else:
                for x in v.values():
                    check_value(where, x)
        elif isinstance(v, list):
            for x in v:
                check_value(where, x)

    for name, sh in shapes.items():
        for keys in (sh.get('keys') or {}, sh.get('optional_keys') or {}):
            for k, t in keys.items():
                check_type('binding_api.json shape %s.%s' % (name, k), t)
        if set(sh.get('keys') or {}) & set(sh.get('optional_keys') or {}):
            rep.error('binding_api.json shape %s' % name, 'a key is both required and optional')
    for name, sm in samples.items():
        if 'of' in sm and sm['of'] not in samples:
            rep.error('binding_api.json sample %s' % name, 'unknown sample %r' % sm['of'])
        if sm['op'] in ('xor', 'set', 'export') and 'of' not in sm:
            rep.error('binding_api.json sample %s' % name, 'op %s needs `of`' % sm['op'])

    def check_result(where, r):
        if 'by_arg' in r:
            check_result(where, r['true'])
            check_result(where, r['false'])
        else:
            check_type(where, r['type'])

    for name, f in funcs.items():
        where = 'binding_api.json function %s' % name
        names = [a['name'] for a in f['args']]
        if len(set(names)) != len(names):
            rep.error(where, 'duplicate argument name')
        seen_optional = False
        for a in f['args']:
            check_type('%s arg %s' % (where, a['name']), a['type'])
            if a.get('optional'):
                seen_optional = True
            elif seen_optional:
                rep.error(where, 'required argument %s after an optional one' % a['name'])
            if 'example' in a:
                check_value('%s arg %s' % (where, a['name']), a['example'])
            for r in a.get('requires', []):
                if r not in names:
                    rep.error('%s arg %s' % (where, a['name']), 'requires unknown argument %r' % r)
        check_result(where, f['result'])
        r = f['result']
        if 'by_arg' in r and r['by_arg'] not in names:
            rep.error(where, 'by_arg %r is no argument' % r['by_arg'])
        for k in f['errors']:
            if k not in kinds:
                rep.error(where, 'unknown error kind %r' % k)
        for a in f['args']:
            if not a.get('optional') and 'example' not in a:
                rep.error('%s arg %s' % (where, a['name']), 'a required argument needs an example')
    for k in ba.get('error_kinds') or []:
        ex = k.get('example')
        if not ex:
            continue
        where = 'binding_api.json error kind %s' % k['name']
        f = funcs.get(ex['function'])
        if f is None:
            rep.error(where, 'unknown function %r' % ex['function'])
            continue
        names = {a['name'] for a in f['args']}
        for a in ex['args']:
            if a not in names:
                rep.error(where, '%s has no argument %r' % (ex['function'], a))
        for a in f['args']:
            if not a.get('optional') and a['name'] not in ex['args']:
                rep.error(where, 'required argument %r missing' % a['name'])
        check_value(where, ex['args'])
    for c, spec in (ba.get('machines', {}).get('classes') or {}).items():
        for o in spec['options']:
            check_type('binding_api.json machine %s option %s' % (c, o['name']), o['type'])
            if not o.get('optional') and 'example' not in o:
                rep.error('binding_api.json machine %s' % c, 'required option %s needs an example' % o['name'])
        if (spec['path'] == 'read') != (c.endswith('Read') or c.endswith('Identify')):
            rep.error('binding_api.json machine %s' % c, 'path %r does not fit the name of the class' % spec['path'])
    members = ba.get('machines', {}).get('members') or {}
    check_type('binding_api.json machines.members.returns', members.get('returns', 'any'))


def check_check(docs, rep):
    """check.json: rules name existing codes, severities, formats and spec data."""
    cj = docs.get('check.json')
    if not isinstance(cj, dict):
        return
    codes = {c['key']: c for c in cj.get('codes') or []}
    formats = keyset(docs, 'fields.json', 'formats')
    used_codes = set()
    for r in cj.get('rules') or []:
        where = 'check.json rule %s' % r['key']
        c = codes.get(r['code'])
        if c is None:
            rep.error(where, 'unknown code %r' % r['code'])
        else:
            used_codes.add(r['code'])
            if r['severity'] not in c['severities']:
                rep.error(where, 'severity %r is not allowed for code %r' % (r['severity'], r['code']))
        for f in r['formats']:
            if f not in formats:
                rep.error(where, 'dangling format %r' % f)
        for u in r['uses']:
            pool = USES_POOL.get((u['file'], u['kind']))
            if pool is None:
                rep.error(where, 'cannot use kind %r of %s' % (u['kind'], u['file']))
            elif u['key'] != '*' and u['key'] not in keyset(docs, *pool):
                rep.error(where, 'dangling %s %r in %s' % (u['kind'], u['key'], u['file']))
    for k in codes:
        if k not in used_codes:
            rep.error('check.json code %s' % k, 'no rule produces it')


def check_conformance(root, docs, schemas, registry, rep):
    """conformance/check (findings next to their mutants) and conformance/normalisation (nearest-value cases)."""
    conf = root / 'conformance'
    fl = docs.get('fields.json') or {}
    regions = keyset(docs, 'fields.json', 'regions') | keyset(docs, 'fields.json', 'formats')
    rules = {r['key']: r for r in (docs.get('check.json') or {}).get('rules', [])}
    nd = {r['key']: r for r in (docs.get('normalisation.json') or {}).get('rules', [])}
    cdir, ndir = conf / 'check', conf / 'normalisation'

    def validator(name):
        return Draft202012Validator(schemas[name], registry=registry) if name in schemas else None

    fv, nv = validator('findings.schema.json'), validator('normalisation_case.schema.json')
    if cdir.is_dir() and fv:
        names = set()
        for p in sorted(cdir.glob('*.findings.json')):
            doc = load_json(p, rep)
            if doc is None:
                continue
            case = p.name[:-len('.findings.json')]
            names.add(case)
            for err in sorted(fv.iter_errors(doc), key=lambda e: list(map(str, e.absolute_path))):
                rep.error('%s %s' % (p.name, jpath(err)), err.message[:300])
            if doc.get('case') != case:
                rep.error(p.name, 'case %r differs from the file name' % doc.get('case'))
            mutants = [q for q in cdir.glob(case + '.*') if not q.name.endswith('.findings.json')]
            if len(mutants) != 1:
                rep.error(p.name, 'needs exactly one mutant file next to it (found %d)' % len(mutants))
                continue
            size = mutants[0].stat().st_size
            if doc.get('format') not in keyset(docs, 'fields.json', 'formats'):
                rep.error(p.name, 'unknown format %r' % doc.get('format'))
            if not list((conf / 'files').glob(doc.get('base', '?') + '.*')):
                rep.error(p.name, 'base fixture %r does not exist' % doc.get('base'))
            prev = None
            for i, f in enumerate(doc.get('findings') or []):
                where = '%s findings[%d]' % (p.name, i)
                r = rules.get(f.get('rule'))
                if r is None:
                    rep.error(where, 'unknown rule %r' % f.get('rule'))
                else:
                    if f.get('code') != r['code'] or f.get('severity') != r['severity']:
                        rep.error(where, 'code/severity disagree with rule %s' % r['key'])
                    if doc.get('format') not in r['formats'] and doc.get('input') == 'file' and not {'ftx1_image', 'ft3185_image'} & set(r['formats']):
                        rep.error(where, 'rule %s does not apply to format %s' % (r['key'], doc.get('format')))
                    if (r['input'] == 'document') != (doc.get('input') == 'document'):
                        rep.error(where, 'rule %s checks a %s, the case is a %s' % (r['key'], r['input'], doc.get('input')))
                if f.get('region') not in regions:
                    rep.error(where, 'unknown region %r' % f.get('region'))
                off = f.get('offset')
                if doc.get('input') == 'file':
                    if off is None or off > size or (off == size and r and r['key'] not in ('adms_declared_length', 'ft3185_wire_end')):
                        rep.error(where, 'offset %r is not inside the %d-byte file' % (off, size))
                elif off is not None:
                    rep.error(where, 'a finding about a document has no offset')
                key = (off is None, off or 0, f.get('code'))
                if prev is not None and key < prev:
                    rep.error(where, 'findings are not in the order offset (null last), code')
                prev = key
        for q in sorted(cdir.iterdir()):
            if not q.name.endswith('.findings.json') and q.name.split('.')[0] not in names:
                rep.error(q.name, 'mutant without findings file')
    if ndir.is_dir() and nv:
        for p in sorted(ndir.glob('*.json')):
            doc = load_json(p, rep)
            if doc is None:
                continue
            for err in sorted(nv.iter_errors(doc), key=lambda e: list(map(str, e.absolute_path))):
                rep.error('%s %s' % (p.name, jpath(err)), err.message[:300])
            rule = nd.get(doc.get('rule'))
            if rule is None or rule['rule'] not in ('nearest_value', 'channel_convert'):
                rep.error(p.name, 'rule %r is not a nearest_value or channel_convert rule of normalisation.json' % doc.get('rule'))
            elif rule['params']['target'] != doc.get('target'):
                rep.error(p.name, 'target %r differs from the rule\'s target' % doc.get('target'))


def check_gate_decisions(doc, name, schemas, registry, protos, ids, opts, rep):
    """conformance/protocol/gate_decisions.json: the schema, and the references that need no gate: every configuration names
    declared opt-ins, every recorded entry id is on the path of its configuration, every frame has one decision per configuration."""
    gv = Draft202012Validator(schemas['protocol_gate_decisions.schema.json'], registry=registry)
    for err in sorted(gv.iter_errors(doc), key=lambda e: list(map(str, e.absolute_path))):
        rep.error('%s %s' % (name, jpath(err)), err.message[:300])
    if not isinstance(doc, dict):
        return
    for radio in protos:
        section = doc.get(radio)
        if not isinstance(section, dict):
            continue
        configs = section.get('configs') or []
        for i, c in enumerate(configs):
            if not set(c.get('opt_ins', [])) <= opts[radio]:
                rep.error('%s %s configs[%d]' % (name, radio, i), 'opt_ins %r are not declared in protocol_%s.json' % (c.get('opt_ins'), radio))
            if c.get('target') is not None and c.get('target') not in (doc.get('target_recipe') or {}):
                rep.error('%s %s configs[%d]' % (name, radio, i), 'unknown target %r' % c.get('target'))
        for n, f in enumerate(section.get('frames') or []):
            admit = f.get('admit') or []
            if len(admit) != len(configs):
                rep.error('%s %s frames[%d]' % (name, radio, n), 'needs %d decisions, has %d' % (len(configs), len(admit)))
                continue
            for c, entry in zip(configs, admit):
                if entry is not None and entry not in ids[radio].get(c.get('path'), ()):
                    rep.error('%s %s frames[%d]' % (name, radio, n), 'entry %r is not on the %s path' % (entry, c.get('path')))


def _walk_steps(steps):
    """Every step object of a sequence, repeats included."""
    for st in steps or []:
        yield st
        for body in st.values():
            if isinstance(body, dict) and 'steps' in body:
                yield from _walk_steps(body['steps'])


def protocol_fact_errors(doc):
    """The structured `sequence_facts` (and gates.identity.min_firmware) of a protocol document against the prose of the
    sequences they repeat: each field must equal what the prose states. Returns a list of messages (empty: they agree).
    A document without `sequence_facts` (FT-3185) has nothing to check."""
    facts = doc.get('sequence_facts')
    if facts is None:
        return []
    errs = []
    seqs = {s['key']: list(_walk_steps(s.get('steps'))) for s in doc.get('sequences', [])}

    def find(seq, pattern, where):
        """All matches of `pattern` in the strings `where(step)` yields for one sequence."""
        out = []
        for st in seqs.get(seq, []):
            for text in where(st):
                m = re.search(pattern, text)
                if m:
                    out.append(m)
        return out

    def for_each(st):
        return [st['repeat']['for_each']] if 'repeat' in st else []

    def expect_checks(st):
        return [c for c in st.get('expect', {}).get('checks', []) if isinstance(c, str)]

    def docs(st):
        out = [st['doc']] if isinstance(st.get('doc'), str) else []
        for body in st.values():
            if isinstance(body, dict) and isinstance(body.get('doc'), str):
                out.append(body['doc'])
        if isinstance(st.get('on_error'), dict) and isinstance(st['on_error'].get('doc'), str):
            out.append(st['on_error']['doc'])
        return out

    def rules(st):
        return [st['check']['rule']] if 'check' in st else []

    def agree(name, matches, value, fn):
        if not matches:
            errs.append('sequence_facts.%s: no prose states it' % name)
        for m in matches:
            got = fn(m)
            if got != value:
                errs.append('sequence_facts.%s is %r but the prose says %r (%s)' % (name, value, got, m.group(0)))

    m = find('jayt_read', r'^baud candidate ([\d, ]+?) \(', for_each)
    agree('baud_candidates', m, facts['baud_candidates'], lambda m: [int(x) for x in re.findall(r'\d+', m.group(1))])
    units = facts['ve_units']
    for seq in ('jayt_read', 'jayt_write'):
        agree('ve_units (%s)' % seq, find(seq, r'^unit (\d+)\.\.(\d+)$', for_each), units,
              lambda m: {'first': int(m.group(1)), 'last': int(m.group(2))})
        for st in seqs.get(seq, []):
            if 'repeat' in st and st['repeat']['for_each'].startswith('unit ') and st['repeat'].get('count') != units['last'] - units['first'] + 1:
                errs.append('sequence_facts.ve_units: the %s unit repeat has count %r' % (seq, st['repeat'].get('count')))
    agree('block_idle_gap', find('jayt_read', r'max\(([0-9.]+) s, (\d+) character times\)', expect_checks), facts['block_idle_gap'],
          lambda m: {'seconds': float(m.group(1)), 'character_times': int(m.group(2))})
    agree('backup_retry_drain_s', find('jayt_write', r'([0-9.]+) s drain between attempts', docs), facts['backup_retry_drain_s'],
          lambda m: float(m.group(1)))
    agree('restart_limit_s', find('jayt_write', r'at most ([0-9.]+) s', for_each), facts['restart_limit_s'], lambda m: float(m.group(1)))
    agree('accessory_flag_offsets', find('jayt_read', r'0x([0-9A-Fa-f]+) and 0x([0-9A-Fa-f]+)', rules), facts['accessory_flag_offsets'],
          lambda m: [int(m.group(1), 16), int(m.group(2), 16)])
    split = lambda s: [n.strip() for n in s.replace(' and ', ', ').split(', ') if n.strip()]
    plan = find('jayt_write', r'^block of (.+?) \(opt-in: (.+?)\)', for_each)
    agree('default_write_regions', plan, facts['default_write_regions'], lambda m: split(m.group(1)))
    agree('optional_write_regions', plan, facts['optional_write_regions'], lambda m: split(m.group(2)))
    agree('variant_unit', find('jayt_read', r'VE(\d) answering decides the variant', docs), facts['variant_unit'], lambda m: int(m.group(1)))
    agree('block_read_key', find('jayt_write', r'key 0x([0-9A-Fa-f]+)', for_each), facts['block_read_key'], lambda m: int(m.group(1), 16))
    ident = doc.get('gates', {}).get('identity', {})
    fw = re.search(r'at least V(\d+)-(\d+)', ident.get('firmware', ''))
    got = {'major': int(fw.group(1)), 'minor': int(fw.group(2))} if fw else None
    if got != ident.get('min_firmware'):
        errs.append('gates.identity.min_firmware is %r but the firmware text says %r' % (ident.get('min_firmware'), got))
    regions = {r['name'] for e in doc.get('write_set', []) for r in e.get('match', {}).get('regions', [])}
    for n in facts['default_write_regions']:
        if n not in regions:
            errs.append('sequence_facts.default_write_regions: %r is no region of the write set' % n)
    return errs


def check_protocol(root, docs, schemas, registry, rep):
    """conformance/protocol: transcripts and frame fixtures against their schemas, and the references that do not need a parser:
    the scenario is the file name, the opt-ins and gate entries exist in protocol_<radio>.json, the image files exist and their
    digests agree, the host events carry the gate entry of the path."""
    pdir = root / 'conformance' / 'protocol'
    if not pdir.is_dir():
        return
    tv = Draft202012Validator(schemas['protocol_transcript.schema.json'], registry=registry)
    fv = Draft202012Validator(schemas['protocol_frames.schema.json'], registry=registry)
    protos = {r: docs.get('protocol_%s.json' % r) or {} for r in ('ftx1', 'ft3185')}
    for r, p in protos.items():
        for msg in protocol_fact_errors(p):
            rep.error('protocol_%s.json' % r, msg)
        hints = {h['key'] for h in p.get('operator_hints', [])}
        for q in p.get('sequences', []):
            for k in q.get('operator_hints', []):
                if k not in hints:
                    rep.error('protocol_%s.json' % r, 'sequence %s names the operator hint %r, which is not defined' % (q['key'], k))
    ids = {r: {'read': {e['id'] for e in p.get('read_allowlist', [])},
               'write': {e['id'] for e in p.get('read_allowlist', []) + p.get('write_set', [])}} for r, p in protos.items()}
    opts = {r: {o['key'] for o in p.get('opt_ins', [])} for r, p in protos.items()}
    names = set()
    for p in sorted(pdir.glob('*.json')):
        doc = load_json(p, rep)
        if doc is None:
            continue
        if p.name == 'frames.json':
            for err in sorted(fv.iter_errors(doc), key=lambda e: list(map(str, e.absolute_path))):
                rep.error('%s %s' % (p.name, jpath(err)), err.message[:300])
            continue
        if p.name == 'gate_decisions.json':
            check_gate_decisions(doc, p.name, schemas, registry, protos, ids, opts, rep)
            continue
        if not p.name.endswith('.transcript.json'):
            rep.error(p.name, 'not a transcript (<scenario>.transcript.json) or frames.json')
            continue
        for err in sorted(tv.iter_errors(doc), key=lambda e: list(map(str, e.absolute_path))):
            rep.error('%s %s' % (p.name, jpath(err)), err.message[:300])
        radio = doc.get('radio')
        if radio not in protos or doc.get('scenario') != p.name[:-len('.transcript.json')]:
            rep.error(p.name, 'scenario %r / radio %r do not match the file' % (doc.get('scenario'), radio))
            continue
        names.add(doc['scenario'])
        if not set(doc.get('opt_ins', [])) <= opts[radio]:
            rep.error(p.name, 'opt_ins %r are not declared in protocol_%s.json' % (doc.get('opt_ins'), radio))
        if doc.get('sequence') not in {s['key'] for s in protos[radio].get('sequences', [])}:
            rep.error(p.name, 'unknown sequence %r' % doc.get('sequence'))
        for n, im in (doc.get('images') or {}).items():
            if 'path' in im:
                f = root / 'conformance' / im['path']
                if not f.is_file():
                    rep.error(p.name, 'image %s: %s does not exist' % (n, im['path']))
                elif hashlib.sha256(f.read_bytes()).hexdigest() != im['sha256']:
                    rep.error(p.name, 'image %s does not match its digest' % n)
            elif im.get('from') not in doc['images']:
                rep.error(p.name, 'image %s derives from unknown image %r' % (n, im.get('from')))
        for i, ev in enumerate(doc.get('events') or []):
            where = '%s events[%d]' % (p.name, i)
            if ev.get('dir') == 'h2r' and not ev.get('lost') and ev.get('entry') not in ids[radio].get(doc.get('path'), ()):
                rep.error(where, 'gate entry %r is not on the %s path of protocol_%s.json' % (ev.get('entry'), doc.get('path'), radio))
            if ev.get('dir') == 'h2r' and ('event' in ev):
                rep.error(where, 'a host event cannot be a disconnect')
            if ev.get('dir') == 'r2h' and ('entry' in ev or 'lost' in ev):
                rep.error(where, 'entry and lost belong to host events')
            blk = ev.get('block')
            if blk and blk.get('data') not in doc.get('images', {}):
                rep.error(where, 'block data names unknown image %r' % blk.get('data'))
    rep.info('protocol conformance: %d transcript(s)' % len(names))


# ---------------------------------------------------------------- ksy

def load_ksy(root, rep, allowed_source):
    """Returns {stem: (types set, ids set)}; reports entry problems. types: chains (tuples), ids: (chain, id)."""
    index = {}
    for p in sorted((root / 'spec' / 'ksy').glob('*.ksy')):
        try:
            y = yaml.safe_load(p.read_text(encoding='utf-8'))
        except (OSError, yaml.YAMLError) as e:
            rep.error(p.name, 'cannot parse: %s' % e)
            continue
        if not isinstance(y, dict):
            rep.error(p.name, 'not a mapping')
            continue
        if (y.get('meta') or {}).get('id') != p.stem:
            rep.error(p.name + ' meta.id', '%r differs from file stem %r' % ((y.get('meta') or {}).get('id'), p.stem))
        types, ids = set(), set()

        def entry(e, chain, kind, id_, path):
            if not id_:
                rep.error('%s %s' % (p.name, path), '%s entry without id' % kind)
                return
            ids.add((chain, id_))
            where = '%s %s' % (p.name, path)
            if not e.get('doc'):
                rep.error(where, 'missing doc')
            if e.get('-evidence') not in ('C', 'E', '?'):
                rep.error(where, '-evidence must be one of C, E, ? (got %r)' % (e.get('-evidence'),))
            src = e.get('-source')
            if not isinstance(src, list) or not src:
                rep.error(where, '-source must be a non-empty list')
            else:
                for s in src:
                    if s not in allowed_source:
                        rep.error(where, 'forbidden -source %r (allowed: %s)' % (s, ', '.join(allowed_source)))

        def walk(node, chain, path):
            types.add(chain)
            for n, e in enumerate(node.get('seq') or []):
                if isinstance(e, dict):
                    entry(e, chain, 'seq', e.get('id'), '%s.seq[%d]' % (path, n))
            for id_, e in (node.get('instances') or {}).items():
                if isinstance(e, dict):
                    entry(e, chain, 'instances', id_, '%s.instances.%s' % (path, id_))
            for tn, t in (node.get('types') or {}).items():
                if isinstance(t, dict):
                    walk(t, chain + (tn,), '%s.types.%s' % (path, tn))
        walk(y, (), '$')
        index[p.stem] = (types, ids)
    return index


def resolve_ref(ref, ksy):
    """-> ('type', stem, chain) | ('id', stem, chain, id) | None"""
    stem, _, rest = ref.partition('::')
    if stem not in ksy:
        return None
    types, ids = ksy[stem]
    comps = rest.split('.')
    if comps and comps[0] == stem:
        # explicit top-level form "<stem>::<stem>.<id>": a seq/instance id of the root type, never a nested type
        if len(comps) == 2 and ((), comps[1]) in ids:
            return ('id', stem, (), comps[1])
        comps = comps[1:]
    if tuple(comps) in types:
        return ('type', stem, tuple(comps))
    if comps and (tuple(comps[:-1]), comps[-1]) in ids:
        return ('id', stem, tuple(comps[:-1]), comps[-1])
    return None


def check_ksy_refs(docs, ksy, rep):
    seen, used = {}, set()
    for fn, arr, i, o in objects(docs):
        ref = o.get('ksy')
        if not ref or not isinstance(ref, str) or '::' not in ref:
            continue
        where = '%s $.%s[%d].ksy' % (fn, arr, i)
        if ref in seen:
            rep.error(where, 'ksy ref %r already used by %s' % (ref, seen[ref]))
        seen.setdefault(ref, where)
        res = resolve_ref(ref, ksy)
        if res is None:
            rep.error(where, 'ksy ref %r does not resolve' % ref)
        elif res[0] == 'id':
            if res in used:
                rep.error(where, 'ksy id %r is referenced more than once' % ref)
            used.add(res)
        elif arr == 'fields':
            rep.error(where, 'field ksy ref %r names a type, not a seq/instance id' % ref)
    if ksy and any(d for d in docs):
        for stem, (_, ids) in sorted(ksy.items()):
            for chain, id_ in sorted(ids):
                if ('id', stem, chain, id_) not in used:
                    rep.error('%s.ksy' % stem, '%s.%s is not referenced by any dictionary object' % ('.'.join(chain) or stem, id_))


def compiler():
    return shutil.which('kaitai-struct-compiler') or shutil.which('ksc')


def run_ksc(cc, target, outdir, ksy):
    # --outdir, not -d: the launcher script of some installs takes -d as its own debug flag
    return subprocess.run([cc, '-t', target, '--outdir', str(outdir), '--import-path', str(ksy.parent), str(ksy)],
                          capture_output=True, text=True, encoding='utf-8', errors='replace')


def compile_ksy(root, rep):
    cc = compiler()
    files = sorted((root / 'spec' / 'ksy').glob('*.ksy'))
    if not cc:
        rep.info('kaitai compile (skipped: kaitai-struct-compiler not on PATH)')
        return
    with tempfile.TemporaryDirectory() as tmp:
        for target in ('python', 'javascript'):
            for p in files:
                r = run_ksc(cc, target, tmp, p)
                if r.returncode != 0:
                    rep.error('%s.ksy [%s]' % (p.stem, target), (r.stdout + r.stderr).strip()[:500])
    rep.info('kaitai compile: %d file(s) x python, javascript' % len(files))


# ---------------------------------------------------------------- --kaitai (R1 acceptance)
# Decode every conformance fixture with the parser Kaitai generates from spec/ksy and compare it with the
# expected radio document. The mapping parser attribute -> document key comes from fields.json (ksy id,
# doc_key, scale, enum, padding, bit_order), so this checks the .ksy and the dictionary against each other.

# where each memory sub-region's entries live in the radio document (radio.schema.json)
DOC_LIST = {'normal': ('channels',), 'pms': ('pms',), 'five_mhz': ('special', 'five_mhz'),
            'emg': ('special', 'emg'), 'wx': ('special', 'wx')}


def _put(doc, path, v):
    ks = path.split('.')
    for k in ks[:-1]:
        doc = doc.setdefault(k, {})
    doc[ks[-1]] = v


def _get(doc, path, default=None):
    for k in path.split('.'):
        if not isinstance(doc, dict) or k not in doc:
            return default
        doc = doc[k]
    return doc


DEGREE = {0xDF: '\u00b0'}


def _ascii_doc(b):
    """Fixed byte field -> document text: printable ASCII, trailing zeros stripped, 0xDF is the degree sign; any other
    content is {"hex": ...} (radio.schema.json ascii_text)."""
    if isinstance(b, str):
        b = b.encode('latin-1')
    t = bytes(b).rstrip(b'\0')
    if all(32 <= c < 127 or c in DEGREE for c in t):
        return ''.join(DEGREE.get(c) or chr(c) for c in t)
    return {'hex': bytes(b).hex()}


def _kaitai_doc(obj, rk, by_rec, enums, out, parts=None):
    """Decode Kaitai object `obj` of record `rk` into document keys (dictionary-driven). Fields that share a doc_key
    through doc_part are joined with doc_join; counted record fields with a doc_key become lists of dictionaries."""
    top = parts is None
    parts = {} if top else parts
    for f in by_rec.get(rk, []):
        attr = f['ksy'].rsplit('.', 1)[-1]
        if f['type'] == 'record' and f.get('element'):
            if f.get('count'):
                if f.get('doc_key') and not f.get('derived'):
                    _put(out, f['doc_key'], [_kaitai_doc(e, f['element'], by_rec, enums, {}) for e in getattr(obj, attr)])
                continue
            _kaitai_doc(getattr(obj, attr), f['element'], by_rec, enums, out, parts)
            continue
        if 'doc_key' not in f or f.get('derived'):
            continue
        v = getattr(obj, attr)
        if f['type'] == 'flag':
            v = bool(v)
        elif f['type'] == 'bitmap':
            if f.get('bit_order') != 'lsb0':
                raise ValueError('%s: unsupported bit_order' % f['key'])
            v = [g for g in range(len(v) * 8) if (v[g >> 3] >> (g & 7)) & 1]
        elif isinstance(v, bytes) and f['type'] == 'utf16be':
            v = v.decode('utf-16-be', 'replace')  # raw name bytes; invalid units become U+FFFD
            if f.get('padding'):
                v = v.rstrip(chr(int(f['padding'][2:], 16)))
        elif f['type'] == 'ascii':
            v = [_ascii_doc(x) for x in v] if isinstance(v, list) else _ascii_doc(v)
        elif f['type'] == 'bcd_le':
            v = int(''.join('%02x' % b for b in reversed(bytes(v))))   # packed BCD, least significant byte first
        elif f['type'] == 'bytes':
            v = bytes(v).hex()
        elif isinstance(v, str) and f.get('padding'):
            v = v.rstrip(chr(int(f['padding'][2:], 16)))
        if 'scale' in f:
            v = v * f['scale']
        if 'enum' in f:
            v = enums.get(f['enum'], {}).get(v, v)
        if 'doc_part' in f:
            parts.setdefault((f['doc_key'], f['doc_join']), {})[f['doc_part']] = v
        else:
            _put(out, f['doc_key'], v)
    if top:
        for (key, join), ps in parts.items():
            _put(out, key, join.join(str(ps[i]) for i in sorted(ps)))
    return out


def _compare_kaitai(fx, exp, obj, fl, en, rep):
    by_rec = defaultdict(list)
    for f in fl.get('fields', []):
        by_rec[f['record']].append(f)
    enums = {e['key']: {x['value']: x['name'] for x in e['values']} for e in en.get('enums', [])}
    regions = {r['key']: r for r in fl.get('regions', [])}
    fmt = exp['source']['format']
    img = getattr(obj, 'image') if fmt != 'ftx1_image' else obj
    bad = []
    # memory slots: sub-regions of the region parsed as <root>.mem_ch, for the layout of the document
    mem = [r for r in regions.values() if r.get('ksy', '').endswith('.mem_ch') and exp.get('layout', 'new') in r['layouts']]
    seen = {'used': set(), 'scan_skip': set(), 'mgrp': set()}
    for parent in mem:
        for sub in (r for r in regions.values() if r.get('parent') == parent['key']):
            cat = sub['key'].rsplit('.', 1)[-1]
            rsize = next(x['size'] for x in fl['records'] if x['key'] == sub['record'])
            first = (sub['offset'] - parent['offset']) // rsize
            recs = getattr(img.mem_ch, cat)
            recs = recs if isinstance(recs, list) else [recs]
            for e in _get(exp, '.'.join(DOC_LIST[cat]), []) or []:
                for k in seen:
                    if e.get(k):
                        seen[k].add(e['slot'])
                got = _kaitai_doc(recs[e['slot'] - first], sub['record'], by_rec, enums, {})
                for k, v in sorted(got.items()):
                    if e.get(k) != v:
                        bad.append('slot %d %s: expected %r, parser %r' % (e['slot'], k, e.get(k), v))
    for e in exp.get('home', []):
        got = _kaitai_doc(img.home[e['index']], regions['ftx1_image.home']['record'], by_rec, enums, {})
        for k, v in sorted(got.items()):
            if e.get(k) != v:
                bad.append('home %d %s: expected %r, parser %r' % (e['index'], k, e.get(k), v))
    info = _kaitai_doc(img.mem_ch_info, 'ftx1.mem_ch_info', by_rec, enums, {})
    for k in seen:                    # bits no listed entry carries are the document's extra_bits
        seen[k] |= set(_get(exp, 'vendor.adms19.mem_ch_info.extra_bits.%s' % k, []))
    for k in seen:
        if set(info.get(k, [])) != seen[k]:
            bad.append('%s bitmap: expected slots %s, parser %s' % (k, sorted(seen[k])[:8], sorted(info.get(k, []))[:8]))
    if info.get('memory_info') != exp.get('memory_info'):
        bad.append('memory_info: expected %r, parser %r' % (exp.get('memory_info'), info.get('memory_info')))
    want_bits = _get(exp, 'vendor.adms19.mem_ch_info.derived_bits')
    if want_bits is not None and _get(info, 'vendor.adms19.mem_ch_info.derived_bits') != want_bits:
        bad.append('derived bitmaps differ')
    if fmt == 'ftx1_adms':
        c = _get(exp, 'vendor.adms19.container', {})
        for what, want, got in (('model_code', exp.get('model_code'), obj.prefix.model_code),
                                ('memory_usage', c.get('memory_usage'), obj.prefix.memory_usage),
                                ('dictionary version', _get(c, 'comments_dictionary.version'), obj.trailer.dictionary_version),
                                ('hash size', _get(c, 'comments_dictionary.hash_size'), obj.trailer.hash_size)):
            if want != got:
                bad.append('%s: expected %r, parser %r' % (what, want, got))
    for b in bad[:10]:
        rep.error(fx, b)
    return not bad


CHAN_CATS = (('normal', 999), ('pms', 100), ('five_mhz', 15), ('emg', 1), ('wx', 10))


def _slot_cat(slot):
    first = 0
    for cat, n in CHAN_CATS:
        if slot < first + n:
            return cat, slot - first
        first += n
    raise ValueError('slot %d' % slot)


def _same(want, got, where, bad):
    """Compare the keys the parser produced with the expected entry (extra expected keys are the document's own)."""
    for k, v in sorted(got.items()):
        if want.get(k) != v:
            bad.append('%s %s: expected %r, parser %r' % (where, k, want.get(k), v))


def _compare_kaitai_rt(fx, exp, obj, fl, en, rep):
    """Decode check of an RT .FTX1 fixture: header, common data, marker, the settings copy's `other` fields, the image's
    records, and the document records' own values against the RT-only keys of the vendor entries."""
    by_rec = defaultdict(list)
    for f in fl.get('fields', []):
        by_rec[f['record']].append(f)
    enums = {e['key']: {x['value']: x['name'] for x in e['values']} for e in en.get('enums', [])}
    regions = {r['key']: r for r in fl.get('regions', [])}
    v = (exp.get('vendor') or {}).get('rtsystems') or {}
    bad = []
    kd = lambda o, rk: _kaitai_doc(o, rk, by_rec, enums, {})
    if obj.layout.is_new_layout != (exp.get('layout') == 'new'):
        bad.append('layout: expected %r, parser says new=%r' % (exp.get('layout'), obj.layout.is_new_layout))
    for rk, o, path in (('ftx1_rt.header', obj.header, 'vendor.rtsystems.header'), ('ftx1_rt.common', obj.common, 'vendor.rtsystems.common')):
        if _get(kd(o, rk), path) != _get(exp, path):
            bad.append('%s differs from the parser' % path)
    if _get(kd(obj.image_state, 'ftx1_rt.image_state'), 'source.image_state') != _get(exp, 'source.image_state'):
        bad.append('image state marker differs')
    tail = _get(v, 'container.tail', {})
    if len(obj.tail) != tail.get('length'):
        bad.append('tail length: expected %r, parser %r' % (tail.get('length'), len(obj.tail)))
    # the settings copy: fields outside the menu (the document takes its values from this copy)
    rs = obj.radio_specific
    for r in regions.values():
        if r.get('parent') != 'ftx1_rt.radio_specific' or not r.get('record') or r.get('count'):
            continue
        got = kd(getattr(rs, r['key'].split('rs_', 1)[1]), r['record'])
        for k, val in sorted((got.get('other') or {}).items()):
            if k == 'status_band_memory':
                continue
            for name, x in sorted(val.items()):
                if _get(exp, 'other.%s.%s' % (k, name)) != x:
                    bad.append('other.%s.%s: expected %r, parser %r' % (k, name, _get(exp, 'other.%s.%s' % (k, name)), x))
    img = obj.image
    for key in ('vfo_a', 'vfo_b'):
        for i, e in enumerate(getattr(img.band_stack, key)):
            _same(exp['band_stack'][key][i], kd(e, 'ftx1.channel_record'), 'band_stack.%s[%d]' % (key, i), bad)
    for name, attr, want in (('pmg', 'channels', exp.get('pmg')), ('qmb', 'channels', exp.get('qmb')), ('vfo', 'work_channels', exp.get('vfo'))):
        for i, e in enumerate(getattr(getattr(img, name), attr)):
            _same(want[i], kd(e, 'ftx1.channel_record'), '%s[%d]' % (name, i), bad)
    head = img.status.head if hasattr(img.status, 'head') else img.status
    for i, e in enumerate(head.band_memory):
        _same(_get(exp, 'other.status_band_memory')[i], kd(e, 'ftx1.channel_record'), 'status_band_memory[%d]' % i, bad)
    for i, e in enumerate(img.home):
        _same(v['image']['home'][i], kd(e, 'ftx1.channel_record'), 'image.home[%d]' % i, bad)
    listed = {e['slot']: e for e in v['image']['channels'] + _get(exp, 'special.wx', [])}
    info = kd(img.mem_ch_info, 'ftx1.mem_ch_info')
    used = set(info.get('used', []))
    want_used = set(listed) | set(_get(v, 'image.mem_ch_info.extra_bits.used', []))
    if used != want_used:
        bad.append('image used bitmap: expected %s, parser %s' % (sorted(want_used)[:8], sorted(used)[:8]))
    if info.get('memory_info') != exp.get('memory_info'):
        bad.append('memory_info: expected %r, parser %r' % (exp.get('memory_info'), info.get('memory_info')))
    if _get(info, 'vendor.adms19.mem_ch_info.derived_bits') != _get(v, 'image.mem_ch_info.derived_bits'):
        bad.append('derived bitmaps differ')
    for slot, e in sorted(listed.items()):
        cat, idx = _slot_cat(slot)
        rec = getattr(img.mem_ch, cat)
        rec = rec[idx] if isinstance(rec, list) else rec
        _same(e, kd(rec, 'ftx1.channel_record'), 'image slot %d' % slot, bad)
        if (slot in info.get('scan_skip', [])) != e['scan_skip'] or (slot in info.get('mgrp', [])) != e['mgrp']:
            bad.append('image slot %d: skip or group bit differs' % slot)
    # document records: the keys that carry the record's own values (rt, comment) and the values the conversion keeps
    vend = {e['slot']: e for e in v.get('channels', [])}
    ents = [(e['slot'], e) for k in ('channels', 'pms') for e in exp.get(k, [])]
    ents += [(e['slot'], e) for k in ('five_mhz', 'emg') for e in _get(exp, 'special.' + k, [])]
    dr = [f for f in by_rec['ftx1_rt.document_record'] if not f.get('derived')]
    for slot, e in ents:
        if slot < 999:
            rec = obj.memory[slot]
        elif slot < 1099:
            rec = obj.limit[slot - 999]
        elif slot < 1114:
            rec = rs.five_mhz[slot - 1099]
        else:
            rec = rs.emergency
        ve = vend.get(slot, {})
        rt = dict(ve.get('rt') or {})
        if 'offset' in ((ve.get('overrides') or {}).get('rt') or {}):
            rt['offset'] = ve['overrides']['rt']['offset']
        if not rec.used:
            bad.append('slot %d: used flag clear in the parser' % slot)
        if e['att'] != bool(rec.att):
            bad.append('slot %d: att differs' % slot)
        fr = rec.rx - 1500 if (1099 <= slot < 1114 and rec.mode == 6) else rec.rx
        if e['freq_hz'] != max(fr, 0):
            bad.append('slot %d: freq_hz %r, parser rx %r' % (slot, e['freq_hz'], rec.rx))
        for f in dr:
            dk = f.get('doc_key', '')
            attr = f['ksy'].rsplit('.', 1)[-1]
            if dk.startswith('rt.') and attr not in ('ctcss_dec', 'skip'):
                if attr in ('offset', 'tx_clar', 'rx_clar') and attr not in rt:
                    continue                  # the radio entry carries these (derived offset, clarifier flags in unknown_hex)
                want = rt.get(dk[3:], False if f['type'] == 'flag' else 0)
                got = getattr(rec, attr)
                got = bool(got) if f['type'] == 'flag' else (int.from_bytes(got, 'little') if f['type'] == 'u24le' else got)
                if want != got:
                    bad.append('slot %d %s: expected %r, parser %r' % (slot, dk, want, got))
        if (rec.skip > 1) != ('skip_raw' in rt) or ('skip_raw' in rt and rt['skip_raw'] != rec.skip):
            bad.append('slot %d: skip_raw differs' % slot)
        cm = bytes(rec.comment).decode('utf-16-le', 'replace').split('\0')[0]
        if cm != ve.get('comment', ''):
            bad.append('slot %d: comment differs' % slot)
    for b in bad[:10]:
        rep.error(fx, b)
    return not bad


def _compare_kaitai_sd(fx, exp, path, fl, en, rep, mods):
    """Decode check of an FTX-1 microSD fixture: the container with the generated parser of ftx1_sd.ksy, the key and the
    checksum from the `codec` of the format ftx1_sd (the .ksy cannot say them), then the decoded body with the generated
    parser of ftx1_sd_body.ksy; compared with the expected document (the menu values are checked by the generator and the
    reference, as for the RT document)."""
    import zlib
    by_rec = defaultdict(list)
    for f in fl.get('fields', []):
        by_rec[f['record']].append(f)
    enums = {e['key']: {x['value']: x['name'] for x in e['values']} for e in en.get('enums', [])}
    regions = {r['key']: r for r in fl.get('regions', [])}
    codec = next(f for f in fl['formats'] if f['key'] == 'ftx1_sd')['codec']
    key, salt = bytes.fromhex(codec['obfuscation']['key_hex']), bytes.fromhex(codec['checksum']['appended_hex'])
    kinds = {k['banner_name']: k for k in codec['kinds']}
    v = (exp.get('vendor') or {})
    kind_key, vend = next(((k, x) for k, x in v.items() if k in ('sd_memlist', 'sd_menu')), (None, None))
    bad = []
    kd = lambda o, rk: _kaitai_doc(o, rk, by_rec, enums, {})
    Container, Body = mods
    cont = Container.from_file(str(path))
    b = cont.banner
    want_name = 'MemList' if kind_key == 'sd_memlist' else 'Menu'
    if b.name != want_name or b.name not in kinds:
        bad.append('banner name: expected %r, parser %r' % (want_name, b.name))
    if int(b.version) != vend['container']['banner_version']:
        bad.append('banner version: expected %r, parser %r' % (vend['container']['banner_version'], b.version))
    if not set(b.blank_lines) <= {' ', '\r', '\n'}:
        bad.append('banner lines 1 to 8 are not blank')
    enc = bytes(cont.body)
    if len(enc) != regions['ftx1_sd.body']['size']:
        bad.append('body length %d' % len(enc))
    crc = zlib.crc32(enc + salt) & 0xFFFFFFFF
    if int(b.checksum, 16) != crc:
        bad.append('checksum: banner %s, computed %08X' % (b.checksum, crc))
    plain = bytes((x - key[i % len(key)]) & 0xFF for i, x in enumerate(enc))
    body = Body.from_bytes(plain)
    c = vend['container']
    if (body.header.body_type, body.header.version, bytes(body.header.reserved).hex()) != (c['type'], c['version'], c['reserved_hex']):
        bad.append('body header differs from the container facts of the document')
    if body.header.body_type != kinds[want_name]['body_type']:
        bad.append('body type word does not match the banner name')
    pl = body.payload
    if kind_key == 'sd_memlist':
        info = kd(pl.mem_ch_info, 'ftx1.mem_ch_info')
        extra = (vend['mem_ch_info'].get('extra_bits') or {})
        flags = {'used': set(), 'scan_skip': set(), 'mgrp': set()}
        for e in exp['channels'] + exp['pms']:
            for k in flags:
                if e.get(k):
                    flags[k].add(e['slot'])
            rec = pl.normal[e['slot']] if e['slot'] < 999 else pl.pms[e['slot'] - 999]
            _same(e, kd(rec, 'ftx1.channel_record'), 'slot %d' % e['slot'], bad)
        for k in flags:
            if set(info.get(k, [])) != flags[k] | set(extra.get(k, [])):
                bad.append('%s bitmap: expected %s, parser %s' % (k, sorted(flags[k] | set(extra.get(k, [])))[:8], sorted(info.get(k, []))[:8]))
        if info.get('memory_info') != exp.get('memory_info'):
            bad.append('memory_info: expected %r, parser %r' % (exp.get('memory_info'), info.get('memory_info')))
        if _get(info, 'vendor.adms19.mem_ch_info.derived_bits') != vend['mem_ch_info']['derived_bits']:
            bad.append('derived bitmaps differ')
        for e in exp['home']:
            _same(e, kd(pl.home[e['index']], 'ftx1.channel_record'), 'home %d' % e['index'], bad)
        for e in exp['pmg']:
            _same(e, kd(pl.pmg.channels[e['index']], 'ftx1.channel_record'), 'pmg %d' % e['index'], bad)
        got = kd(pl.pmg, 'ftx1.pmg').get('other', {}).get('pmg', {})
        if got != exp['other'].get('pmg', {}):
            bad.append('other.pmg: expected %r, parser %r' % (exp['other'].get('pmg'), got))
        if bool(any(pl.pad)) == bool(vend['pad'].get('zero')) or len(pl.pad) != regions['ftx1_sd_body.pad']['size']:
            bad.append('pad differs')
    else:
        for e in exp['qmb']:
            _same(e, kd(pl.qmb.channels[e['index']], 'ftx1.channel_record'), 'qmb %d' % e['index'], bad)
        for r in regions.values():
            if r['format'] != 'ftx1_sd_body' or 'menu' not in r['layouts'] or not r.get('copy_of') or not r.get('record') or r.get('count'):
                continue
            got = kd(getattr(pl, r['ksy'].rsplit('.', 1)[-1]), r['record']).get('other') or {}
            for k, val in sorted(got.items()):
                for name, x in sorted(val.items()):
                    if _get(exp, 'other.%s.%s' % (k, name)) != x:
                        bad.append('other.%s.%s: expected %r, parser %r' % (k, name, _get(exp, 'other.%s.%s' % (k, name)), x))
        if pl.length_field != int(vend['length_field_hex'], 16):
            bad.append('length field: expected %s, parser %08x' % (vend['length_field_hex'], pl.length_field))
        if bytes(pl.prefix).hex() != vend['prefix_hex']:
            bad.append('prefix differs')
        if bool(any(pl.tail)) == bool(vend['tail'].get('zero')) or len(pl.tail) != vend['tail']['length']:
            bad.append('left-over buffer differs')
    for m in bad[:10]:
        rep.error(fx, m)
    return not bad


# ---- FT-3185: images, RT documents and clone streams (the parsers of ft3185_image, ft3185_rt and ft3185_wire)

FT_UNKNOWN_KEYS = ('unknown_0', 'unknown_4', 'unknown_1_123', 'unknown_1_7')


def _ft_name(b):
    """Name rule of the image document: ff x 8 is empty; six printable characters then ff ff are the text without trailing
    blanks (not all blanks); anything else is {"hex"} (rule ft3185_rt_name, raw_fallback)."""
    b = bytes(b.encode('latin-1') if isinstance(b, str) else b)
    if b == b'\xff' * 8:
        return ''
    h = b[:6]
    if b[6:] == b'\xff\xff' and all(32 <= c < 127 for c in h) and h.rstrip(b' ') and h == h.rstrip(b' ').ljust(6):
        return h.rstrip(b' ').decode('ascii')
    return {'hex': b.hex()}


def _ft_fixed(b):
    b = bytes(b.encode('latin-1') if isinstance(b, str) else b)
    t = b.rstrip(b'\xff')
    return t.decode('ascii') if all(32 <= c < 127 for c in t) else {'hex': b.hex()}


def _ft_name_text(b):
    return b.decode('ascii') if isinstance(b, (bytes, bytearray)) else b


def _ft_dtmf(b):
    b = bytes(b.encode('latin-1') if isinstance(b, str) else b)
    if not any(b):
        return ''
    t = b.rstrip(b'-')
    if t and all(32 <= c < 127 for c in b) and t.ljust(len(b), b'-') == b:
        return t.decode('ascii')
    return {'hex': b.hex()}


def _ft_wire_image(path, mods, rep, fx):
    """Reassemble the image of a clone stream from the frames the stream parser found; returns (image bytes, frame runs)."""
    w = mods['ft3185_wire'].Ft3185Wire.from_file(str(path))
    img = bytearray(6356)
    runs = []
    for fr in w.frames:
        if fr.kind != 0x54:
            continue
        d = fr.body
        if not fr.valid:
            rep.error(fx, 'frame at %d has a wrong checksum' % d.address)
        data = bytes(d.data.bytes)
        img[d.address:d.address + len(data)] = data
        if runs and runs[-1]['length'] == len(data) and runs[-1]['addr'] + len(data) * runs[-1]['count'] == d.address:
            runs[-1]['count'] += 1
        else:
            runs.append({'addr': d.address, 'length': len(data), 'count': 1})
    return bytes(img), runs


def _compare_ft3185_image(fx, exp, img, by_rec, enums, menu, rep, rt=False):
    """The image object `img` (ft3185_image) against the expected document; for an RT document against vendor.rtsystems.image."""
    bad = []
    kd = lambda o, rk: _kaitai_doc(o, rk, by_rec, enums, {})

    def same(where, want, got):
        for k, v in sorted(got.items()):
            if k in FT_UNKNOWN_KEYS or k == 'info_unknown':
                if not v and k not in want:
                    continue
            if k == 'split' or want.get(k) != v:
                if k != 'split':
                    bad.append('%s %s: expected %r, parser %r' % (where, k, want.get(k), v))

    def entry(slot):
        if slot < 200:
            rec, info, nm = img.mem_chan[slot], img.mem_info[slot], img.mem_names[slot].text
        else:
            rec, info, nm = img.limit_chan[slot - 200], img.limit_info[slot - 200], img.limit_names[slot - 200].text
        got = kd(rec, 'ft3185.channel_record')
        got.update(kd(info, 'ft3185.mem_info'))
        if getattr(info, 'unnamed_0_0xf0', 0):
            got['info_unknown'] = info.unnamed_0_0xf0
        got['name'] = _ft_fixed(nm) if rt else _ft_name(nm)
        if got.get('split') or (rec.offset_dir == 3):
            got['rpt'] = 'SIMP'
            got['tx_freq_hz'] = got.pop('offset_hz')
        return got

    if rt:
        want_ch = [e for e in _get(exp, 'vendor.rtsystems.image.channels', [])]
        sections = [('image channel', want_ch)]
        want_home = _get(exp, 'vendor.rtsystems.image.home', {})
        want_vfo = _get(exp, 'vendor.rtsystems.image.vfo', {})
        want_pmg = _get(exp, 'vendor.rtsystems.image.pmg_chan', [])
    else:
        sections = [('channel', exp.get('channels', []) + exp.get('pms', []))]
        want_home, want_vfo = exp['home'][0], exp['vfo'][0]
        want_pmg = exp['pmg']['channels']
    for what, lst in sections:
        for e in lst:
            same('%s %d' % (what, e['slot']), e, entry(e['slot']))
    used = {i for i in range(220) if (img.mem_info[i] if i < 200 else img.limit_info[i - 200]).used}
    listed = {e['slot'] for _, lst in sections for e in lst}
    if used != listed:
        bad.append('used slots: expected %s, parser %s' % (sorted(listed)[:6], sorted(used)[:6]))
    got = kd(img.home[0], 'ft3185.channel_record')
    got.update(kd(img.home_info[0], 'ft3185.mem_info'))
    if rt:
        got = {k: v for k, v in got.items() if k in want_home}
        got['name'] = _ft_fixed(img.home_name[0].text)
        want_home = dict(want_home)
        want_home.update(_get(exp, 'vendor.rtsystems.image.home_info', {}))
        want_home['name'] = _get(exp, 'vendor.rtsystems.image.home_name')
        got.update({k: getattr(img.home_info[0], k) and True or False for k in ('used', 'show_name', 'priority', 'scan_skip')})
        got = {k: v for k, v in got.items() if k in want_home}
    else:
        got['name'] = _ft_name(img.home_name[0].text)
    if img.home[0].offset_dir == 3:
        got['rpt'] = 'SIMP'
        got['tx_freq_hz'] = got.pop('offset_hz', None)
    same('home', want_home, got)
    same('vfo', want_vfo, {k: v for k, v in kd(img.vfo[0], 'ft3185.channel_record').items()})
    for i, rec in enumerate(img.pmg.channels):
        g_ = kd(rec, 'ft3185.channel_record')
        if rec.offset_dir == 3:
            g_['rpt'] = 'SIMP'
            g_['tx_freq_hz'] = g_.pop('offset_hz')
        same('pmg %d' % i, want_pmg[i], g_)
    pm = kd(img.pmg, 'ft3185.pmg').get('pmg', {})
    if rt:
        wp = {'auto_scan': _get(exp, 'vendor.rtsystems.image.pmg_auto_scan'), 'count': _get(exp, 'vendor.rtsystems.image.pmg_count'),
              'current': _get(exp, 'vendor.rtsystems.image.pmg_current')}
    else:
        wp = exp['pmg']
    for k in ('auto_scan', 'count', 'current'):
        if pm.get(k) != wp.get(k):
            bad.append('pmg %s: expected %r, parser %r' % (k, wp.get(k), pm.get(k)))
    if not rt:
        wx = [_ft_fixed(w.text) for w in img.wx_names]
        if wx != [w['name'] for w in exp['special']['wx']]:
            bad.append('weather names differ')
        if [dict(used=bool(x.used), show_name=bool(x.show_name), priority=bool(x.priority), scan_skip=bool(x.scan_skip),
                 **({'unknown': x.unnamed_0_0xf0} if x.unnamed_0_0xf0 else {})) for x in img.extra_info] != exp['other']['extra_info']:
            bad.append('extra_info differs')
        if _ft_name_text(img.header.model_code) != exp['model_code'] or img.header.region != _get(exp, 'other.header.region'):
            bad.append('header differs')
        # settings: the stored byte of every set-mode value against the document value
        for it in menu:
            if it.get('kind') != 'value' or it['key'] in ('dt_mem', 'function_list', 'arts_enable') or 'image' not in (it.get('storage') or {}):
                continue
            v = it['value']
            dk = it['doc_key'][len('settings.'):]
            want = _get(exp['settings'], dk)
            c = it['storage']['image']['cells'][0]
            off = c['offset']
            if it['key'] in ('memory_mode_list', 'last_func_key'):
                raw = getattr(img.set_mode_tail, it['key'])
            elif it['key'] in ('pag_cdr', 'pag_cdt'):
                raw = list(getattr(img.set_mode, it['key']))
                want = [int(x) for x in want.split('.')] if isinstance(want, str) else want
            else:
                raw = getattr(img.set_mode, it['key'])
            if v['type'] == 'enum' and isinstance(want, str):
                want = next(e['code'] for e in v['values'] if e['value'] == want)
            if raw != want:
                bad.append('setting %s: expected %r, parser %r' % (it['key'], want, raw))
        fl = list(img.set_mode_tail.function_list)
        fd = exp['settings']['function_list']
        if 'raw_enable_menus' in fd:
            if fl != fd['raw_enable_menus']:
                bad.append('raw function list differs')
        else:
            slots = {}
            for i, b in enumerate(fl):
                if b:
                    slots['F%d' % b] = i
            if {k: v for k, v in slots.items()} != {k: next(i for i, it in enumerate(sorted([x for x in menu if 'number' in x], key=lambda x: x['number'])) if it['key'] == v)
                                                   for k, v in fd.items() if v != '-'}:
                bad.append('function list differs')
        if [_ft_dtmf(x) for x in img.dtmf.memories] != exp['settings']['dt_mem']:
            bad.append('DTMF memories differ')
    # byte 59: the operating mode, one whole byte (a name of the enum, else the number)
    mode_enum = enums.get('ft3185.operating_mode', {})
    mode = img.operating_mode.mode
    mode_key = 'vendor.rtsystems.image.operating_mode' if rt else 'other.operating_mode'
    if mode_enum.get(mode, mode) != _get(exp, mode_key):
        bad.append('operating mode differs: expected %r, parser %r' % (_get(exp, mode_key), mode_enum.get(mode, mode)))
    for b in bad[:10]:
        rep.error(fx, b)
    return not bad


def _compare_kaitai_ft3185(fx, fmt, exp, path, fl, en, rep):
    by_rec = defaultdict(list)
    for f in fl.get('fields', []):
        by_rec[f['record']].append(f)
    enums = {e['key']: {x['value']: x['name'] for x in e['values']} for e in en.get('enums', [])}
    root = path.parent.parent.parent
    menu = _load_json_quiet(root / 'spec' / 'dictionary' / 'menu_ft3185.json')
    items = (menu.get('items') or []) + (menu.get('other_items') or [])
    mods = {m: importlib.import_module(m) for m in ('ft3185_image', 'ft3185_rt', 'ft3185_wire')}
    ok = True
    if fmt == 'ft3185_image':
        img = mods['ft3185_image'].Ft3185Image.from_file(str(path))
        return _compare_ft3185_image(fx, exp, img, by_rec, enums, items, rep)
    if fmt == 'ft3185_wire':
        data, runs = _ft_wire_image(path, mods, rep, fx)
        img = mods['ft3185_image'].Ft3185Image.from_bytes(data)
        ok = _compare_ft3185_image(fx, exp, img, by_rec, enums, items, rep)
        want = exp['vendor']['wire']
        if runs != want['frames']:
            rep.error(fx, 'frame runs: expected %r, parser %r' % (want['frames'][:3], runs[:3]))
            ok = False
        return ok
    r = mods['ft3185_rt'].Ft3185Rt.from_file(str(path))
    got = {}
    _kaitai_doc(r.header, 'ft3185_rt.header', by_rec, enums, got)
    _kaitai_doc(r.common, 'ft3185_rt.common', by_rec, enums, got)
    bad = []
    for k, v in sorted(_flat(got)):
        if _get(exp, k) != v:
            bad.append('%s: expected %r, parser %r' % (k, _get(exp, k), v))
    if r.image_state.marker != exp['source']['image_state'] if isinstance(r.image_state.marker, str) else bytes(r.image_state.marker).decode() != exp['source']['image_state']:
        bad.append('image state marker differs')
    if r.radio_specific.flags.busy_carrier_lockout not in (_get(exp, 'vendor.rtsystems.rs.busy_carrier_lockout'),) and \
            bool(r.radio_specific.flags.busy_carrier_lockout) != _get(exp, 'vendor.rtsystems.rs.busy_carrier_lockout'):
        bad.append('busy-carrier lockout differs')
    a = r.radio_specific.flags.arts_mode
    if {0: 'OFF', 1: 'ON'}.get(a, a) != _get(exp, 'settings.other.arts_enable'):
        bad.append('ARTS flag differs')
    for b in bad[:10]:
        rep.error(fx, b)
    img_ok = _compare_ft3185_image(fx, exp, r.image, by_rec, enums, items, rep, rt=True)
    return not bad and img_ok


def _flat(d, prefix=''):
    for k, v in d.items():
        if isinstance(v, dict):
            yield from _flat(v, prefix + k + '.')
        else:
            yield prefix + k, v


def _load_json_quiet(p):
    return json.loads(pathlib.Path(p).read_text(encoding='utf-8'))


FT_START, FT_END = bytes.fromhex('53 03 00 56'), bytes.fromhex('45 01 46')


def _kaitai_protocol_frames(root, rep):
    """conformance/protocol/frames.json: every example frame, read by the generated cat_block_frame / ft3185_wire parser, gives the
    fields and the validity the fixture states. Returns (checked, agreeing)."""
    import io
    from kaitaistruct import KaitaiStream
    path = root / 'conformance' / 'protocol' / 'frames.json'
    if not path.is_file():
        return 0, 0
    frames = (load_json(path, rep) or {}).get('frames', [])
    cat = importlib.import_module('cat_block_frame').CatBlockFrame
    wire = importlib.import_module('ft3185_wire').Ft3185Wire
    n = ok = 0

    def ks(b):
        return KaitaiStream(io.BytesIO(b))
    for fx in frames:
        raw = bytes.fromhex(fx['hex'])
        want = dict(fx['fields'])
        got, valid = {}, None
        n += 1
        try:
            if fx['radio'] == 'ftx1':
                f = cat.from_bytes(raw).frame
                valid, body = f.valid, f.body
                if f.command == 0x30:
                    got['key'] = body.key
                    if body.has_header:
                        got['address'], got['length'] = body.address, body.length
                    else:
                        got['ack'] = body.ack
                elif body.is_answer:
                    got['key'] = body.key
                    plain = bytes(p.plain for p in body.plain_payload)
                    if f.command == 0x31:
                        got['usage'] = body.usage
                    else:
                        got['model'], got['mtx_ptn'] = plain[:6].decode('ascii'), body.mtx_ptn
            else:
                kind = fx['kind']
                if kind in ('start', 'end', 'data'):
                    # a saved stream is start, data frames, end: wrap the frame under test
                    stream = {'start': raw + FT_END, 'end': FT_START + raw, 'data': FT_START + raw + FT_END}[kind]
                    w = wire.from_bytes(stream)
                    if kind == 'start':
                        valid = w.start.magic == FT_START
                    else:
                        fr = w.frames[0]
                        valid = fr.valid
                        if kind == 'data':
                            got['address'], got['length'] = fr.body.address, fr.body.length - 3
                elif kind == 'ack':
                    wire.HostAck(ks(raw))
                    valid = True
                elif kind == 'request':
                    r = wire.RequestFrame(ks(raw))
                    valid, got['address'], got['count'] = r.valid, r.address, r.count
                elif kind == 'host_data':
                    r = wire.HostDataFrame(ks(raw))
                    valid, got['address'], got['length'] = r.body.valid, r.body.address, r.body.length - 3
        except Exception as e:  # a parser failure is a finding, not a crash
            rep.error('frames.json %s' % fx['kind'], 'generated parser failed: %r' % e)
            continue
        if valid != fx['valid'] or any(got.get(k) != v for k, v in want.items()):
            rep.error('frames.json %s %s' % (fx['radio'], fx['kind']), 'parser read %r (valid %r), the fixture says %r (valid %r)' % (got, valid, want, fx['valid']))
        else:
            ok += 1
    return n, ok


def kaitai_decode(root, rep):
    cc = compiler()
    if not cc:
        rep.info('kaitai decode (skipped: kaitai-struct-compiler not on PATH)')
        return
    try:
        import kaitaistruct  # noqa: F401
    except ImportError:
        rep.info('kaitai decode (skipped: kaitaistruct runtime missing; run `uv run --group dev tools/spec_check.py --kaitai`)')
        return
    fl = load_json(root / 'spec' / 'dictionary' / 'fields.json', rep) or {}
    en = load_json(root / 'spec' / 'dictionary' / 'enums.json', rep) or {}
    cdir = root / 'conformance' / 'files'
    n = ok = 0
    with tempfile.TemporaryDirectory() as tmp:
        for p in sorted((root / 'spec' / 'ksy').glob('*.ksy')):
            run_ksc(cc, 'python', tmp, p)
        sys.path.insert(0, tmp)
        try:
            pn, pok = _kaitai_protocol_frames(root, rep)
            n, ok = n + pn, ok + pok
            for ep in sorted(cdir.glob('*.json')) if cdir.is_dir() else []:
                if ep.name.endswith(('.lossless.json', '.info.json')):
                    continue
                exp = load_json(ep, rep)
                fmt = ((exp or {}).get('source') or {}).get('format')
                bins = [b for b in cdir.glob(ep.stem + '.*') if b.suffix != '.json']
                if fmt == 'ftx1_sd' and len(bins) == 1:
                    n += 1
                    try:
                        mods = (importlib.import_module('ftx1_sd').Ftx1Sd, importlib.import_module('ftx1_sd_body').Ftx1SdBody)
                        ok += _compare_kaitai_sd(bins[0].name, exp, bins[0], fl, en, rep, mods)
                    except Exception as e:  # a parser failure is a finding, not a crash
                        rep.error(bins[0].name, 'generated parser failed: %s' % e)
                    continue
                if fmt in ('ft3185_image', 'ft3185_rt', 'ft3185_wire') and len(bins) == 1:
                    n += 1
                    try:
                        ok += _compare_kaitai_ft3185(bins[0].name, fmt, exp, bins[0], fl, en, rep)
                    except Exception as e:  # a parser failure is a finding, not a crash
                        rep.error(bins[0].name, 'generated parser failed: %r' % e)
                    continue
                if fmt not in ('ftx1_adms', 'ftx1_image', 'ftx1_rt') or len(bins) != 1:
                    continue
                n += 1
                mod = importlib.import_module(fmt)
                cls = getattr(mod, ''.join(w.capitalize() for w in fmt.split('_')))
                try:
                    obj = cls.from_file(str(bins[0]))
                except Exception as e:  # a parser failure is a finding, not a crash
                    rep.error(bins[0].name, 'generated parser failed: %s' % e)
                    continue
                ok += (_compare_kaitai_rt if fmt == 'ftx1_rt' else _compare_kaitai)(bins[0].name, exp, obj, fl, en, rep)
        finally:
            sys.path.remove(tmp)
    rep.info('kaitai decode: %d / %d fixture(s) agree with their expected document' % (ok, n))


# ---------------------------------------------------------------- driver

def check(root, kaitai=False, quiet=False, compile=True):
    root = pathlib.Path(root)
    rep = Report(quiet)
    registry, schemas = load_schemas(root, rep)
    check_schema_refs(schemas, registry, rep)
    docs = check_dictionaries(root, rep, registry, schemas)
    allowed = ((schemas.get('common.schema.json') or {}).get('$defs', {}).get('source') or {}).get('enum') or []
    check_keys(docs, rep)
    check_xrefs(docs, rep)
    check_doc_parts(docs, rep)
    check_tables(docs, schemas, rep)
    check_tiling(docs, rep)
    check_doc_keys(docs, schemas, rep)
    check_undecoded(docs, rep)
    check_volatile(docs, rep)
    check_codec(docs, rep)
    check_menu(docs, schemas, rep)
    check_normalisation(docs, rep, schemas)
    check_check(docs, rep)
    check_binding_api(docs, rep)
    check_conformance(root, docs, schemas, registry, rep)
    check_protocol(root, docs, schemas, registry, rep)
    ksy = load_ksy(root, rep, allowed)
    check_ksy_refs(docs, ksy, rep)
    if compile:
        compile_ksy(root, rep)
    if kaitai:
        kaitai_decode(root, rep)
    return rep


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('--kaitai', action='store_true', help='also decode conformance fixtures with the generated parser')
    ap.add_argument('-q', action='store_true', help='print only errors and the summary')
    a = ap.parse_args(argv)
    rep = check(ROOT, kaitai=a.kaitai, quiet=a.q)
    print('spec check: %d error(s), %d warning(s)' % (len(rep.errors), len(rep.warnings)))
    return 1 if rep.errors else 0


if __name__ == '__main__':
    sys.exit(main())
