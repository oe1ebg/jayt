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
 7. kaitai-struct-compiler (or ksc), when on PATH, compiles every .ksy to python and javascript;
 8. --kaitai: decode conformance/files fixtures with the generated Python parser and compare channel
    freq_hz and name (needs the kaitaistruct runtime: `uv run --with kaitaistruct tools/spec_check.py --kaitai`).

Exit 0 when there are no errors. The last line is `spec check: N error(s), M warning(s)`.
"""
import argparse
import importlib.util
import json
import pathlib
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
                       ('regions', (('format', 'format', formats), ('record', 'record', records), ('parent', 'region', regions))),
                       ('formats', (('embeds', 'format', formats),))):
        for i, o in enumerate(fl.get(arr) or []):
            for prop, kind, pool in props:
                need('fields.json $.%s[%d].%s' % (arr, i, prop), kind, o.get(prop), pool, skip=(prop == 'enum' and 'enums.json' not in docs))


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
                    tile('region %s (layout %s)' % (p.get('key'), ln), kids, p['offset'], p['offset'] + p['size'], p['size'] == 0, rep, strict=False)
    for ri, rec in enumerate(fl.get('records') or []):
        if rec.get('variable'):
            continue  # canonical offsets, alternatives allowed: the .ksy is the layout authority
        check_record(rec, [(i, f) for i, f in enumerate(fl.get('fields') or [])
                           if f.get('record') == rec.get('key') and not f.get('derived')], rep)


def tile(what, items, start, end, variable, rep, strict):
    """items: [(index, region)]. Gaps are errors when strict, warnings otherwise; overlaps always errors."""
    gap = rep.error if strict else rep.warn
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
                          capture_output=True, text=True)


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


def _kaitai_doc(obj, rk, by_rec, enums, out):
    """Decode Kaitai object `obj` of record `rk` into document keys (dictionary-driven)."""
    for f in by_rec.get(rk, []):
        attr = f['ksy'].rsplit('.', 1)[-1]
        if f['type'] == 'record' and f.get('element'):
            _kaitai_doc(getattr(obj, attr), f['element'], by_rec, enums, out)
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
        elif isinstance(v, str) and f.get('padding'):
            v = v.rstrip(chr(int(f['padding'][2:], 16)))
        if 'scale' in f:
            v = v * f['scale']
        if 'enum' in f:
            v = enums.get(f['enum'], {}).get(v, v)
        _put(out, f['doc_key'], v)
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
            for ep in sorted(cdir.glob('*.json')) if cdir.is_dir() else []:
                if ep.name.endswith(('.lossless.json', '.info.json')):
                    continue
                exp = load_json(ep, rep)
                fmt = ((exp or {}).get('source') or {}).get('format')
                bins = [b for b in cdir.glob(ep.stem + '.*') if b.suffix != '.json']
                if fmt not in ('ftx1_adms', 'ftx1_image') or len(bins) != 1:
                    continue
                n += 1
                mod = importlib.import_module(fmt)
                cls = getattr(mod, ''.join(w.capitalize() for w in fmt.split('_')))
                try:
                    obj = cls.from_file(str(bins[0]))
                except Exception as e:  # a parser failure is a finding, not a crash
                    rep.error(bins[0].name, 'generated parser failed: %s' % e)
                    continue
                ok += _compare_kaitai(bins[0].name, exp, obj, fl, en, rep)
        finally:
            sys.path.remove(tmp)
    rep.info('kaitai decode: %d / %d fixture(s) agree with their expected document' % (ok, n))


# ---------------------------------------------------------------- driver

def check(root, kaitai=False, quiet=False, compile=True):
    root = pathlib.Path(root)
    rep = Report(quiet)
    registry, schemas = load_schemas(root, rep)
    docs = check_dictionaries(root, rep, registry, schemas)
    allowed = ((schemas.get('common.schema.json') or {}).get('$defs', {}).get('source') or {}).get('enum') or []
    check_keys(docs, rep)
    check_xrefs(docs, rep)
    check_tiling(docs, rep)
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
