#!/usr/bin/env python3
"""Generate the static HTML documentation of the jayt spec (SPEC R7, ADR 0012).

    uv run tools/spec_docs.py -o site/ [--check-links]

Standard library only; the generator itself does no network access. Output is deterministic (no
timestamps, sorted iteration), uses only relative links and works from file://. Pages: index.html,
enums.html, formats/<format>.html, menu/<radio>.html, protocol/<radio>.html, assets/style.css, assets/site.js, and assets/mermaid.min.js when
--mermaid names the pinned copy fetched by tools/fetch_build_deps.py (`just docs` and CI do that). Byte
maps and packet diagrams are inline SVG drawn here; record diagrams are also emitted as Mermaid
`packet-beta` source, rendered in the browser when Mermaid is included.
"""
import argparse
import hashlib
import html
import json
import pathlib
import re
import shutil
import sys
from html.parser import HTMLParser

ROOT = pathlib.Path(__file__).resolve().parents[1]
SPEC = ROOT / 'spec'
DEPS = pathlib.Path(__file__).resolve().parent / 'build_deps.json'

KINDS = ['structure', 'decoded', 'unused', 'zero', 'unknown']
KIND_DOC = {
    'structure': 'container, framing or nested records',
    'decoded': 'bytes with a defined meaning',
    'unused': 'present but not used by the radio',
    'zero': 'always zero',
    'unknown': 'preserved, not decoded',
}
EVIDENCE_DOC = {
    'C': 'confirmed: byte-exact check or vendor-program behaviour reproduced',
    'E': 'empirical: seen in files or on the radio, not proven complete',
    '?': 'guess',
}
SOURCE_DOC = {
    'cat-manual': 'CAT manual',
    'operating-manual': 'operating manual',
    'firmware': 'radio firmware (static analysis)',
    'vendor-file': 'vendor file',
    'vendor-program': 'vendor program',
    'radio': 'radio',
    'capture': 'capture',
}
MAX_GRID_BYTES = 128  # records up to this size get the bit grid; larger ones the byte strip
MAX_MERMAID_BYTES = 128
MENU_SECTIONS = [  # (key in the menu file, heading, how the section is introduced)
    ('items', 'Menu items', 'rows of the manual\'s menu list'),
    ('vendor_items', 'Vendor-only items', 'sent by a vendor program, not in the manual'),
    ('function_items', 'Function items', 'settings with their own CAT command (no EX item), keyed by the command'),
    ('other_items', 'Other stored values', 'stored in the same block, no menu item'),
]
MAX_INLINE_VALUES = 12  # enum value lists longer than this are folded


def esc(s):
    return html.escape(str(s), quote=True)


def hx(n, width=4):
    return '0x%0*X' % (width, n)


def load(name):
    return json.loads((SPEC / 'dictionary' / name).read_text(encoding='utf-8'))


# ---------------------------------------------------------------------------------------------- model

class Model:
    def __init__(self):
        self.fields_doc = load('fields.json')
        self.enums_doc = load('enums.json')
        self.version = load('version.json')
        self.norm = load('normalisation.json') if (SPEC / 'dictionary' / 'normalisation.json').is_file() else None
        self.check = load('check.json') if (SPEC / 'dictionary' / 'check.json').is_file() else None
        d = self.fields_doc
        self.spec_version = d['spec_version']
        self.formats = d['formats']
        self.regions = d['regions']
        self.records = {r['key']: r for r in d['records']}
        self.fields = d['fields']
        self.enums = sorted(self.enums_doc['enums'], key=lambda e: e['key'])
        self.enum_by_key = {e['key']: e for e in self.enums}
        self.fields_by_record = {}
        for f in sorted(self.fields, key=lambda f: (f['offset'], -(f['size']), f.get('mask', ''), f['key'])):
            self.fields_by_record.setdefault(f['record'], []).append(f)
        self.format_by_key = {f['key']: f for f in self.formats}
        self.regions_by_format = {}
        for r in self.regions:
            self.regions_by_format.setdefault(r['format'], []).append(r)
        self.region_by_key = {r['key']: r for r in self.regions}
        # record -> format (by .ksy stem)
        stem_to_format = {f['ksy'].split('::')[0]: f['key'] for f in self.formats}
        self.record_format = {k: stem_to_format.get(r['ksy'].split('::')[0]) for k, r in self.records.items()}
        # users of records / enums
        self.record_users = {}
        for r in self.regions:
            if r.get('record'):
                self.record_users.setdefault(r['record'], []).append(('region', r['key']))
        for f in self.fields:
            if f['type'] == 'record' and f.get('element'):
                self.record_users.setdefault(f['element'], []).append(('field', f['key']))
        self.enum_users = {}
        for f in self.fields:
            if f.get('enum'):
                self.enum_users.setdefault(f['enum'], []).append(f['key'])
        self.field_record_format = {f['key']: self.record_format.get(f['record']) for f in self.fields}
        # menus: radio slug -> document; (slug, key) -> item; (slug, key) -> fields naming the item in `menu`
        self.menus, self.menu_items, self.menu_refs = {}, {}, {}
        for path in sorted((SPEC / 'dictionary').glob('menu_*.json')):
            doc = load(path.name)
            slug = path.stem[len('menu_'):]
            self.menus[slug] = doc
            for sec, _, _ in MENU_SECTIONS:
                for it in doc.get(sec, []):
                    self.menu_items[(slug, it['key'])] = it
        # protocols: radio slug -> protocol document
        self.protocols = {}
        for path in sorted((SPEC / 'dictionary').glob('protocol_*.json')):
            self.protocols[path.stem[len('protocol_'):]] = load(path.name)
        for f in self.fields:
            for k in self.field_menu_keys(f):
                slug = self.field_menu_radio(f, k)
                if slug:
                    self.menu_refs.setdefault((slug, k), []).append(f['key'])
        for v in self.menu_refs.values():
            v.sort()

    @staticmethod
    def field_menu_keys(f):
        m = f.get('menu')
        return [] if not m else ([m] if isinstance(m, str) else list(m))

    def field_menu_radio(self, f, key):
        """Radio slug of the menu a field's `menu` key belongs to: the radio of its format first, then any."""
        fmt = self.format_by_key.get(self.field_record_format.get(f['key']))
        order = [radio_slug(fmt['radio'])] if fmt else []
        order += [s for s in sorted(self.menus) if s not in order]
        for slug in order:
            if (slug, key) in self.menu_items:
                return slug
        return None

    def format_records(self, fkey):
        """Records of a format: reachable from its regions (DFS) first, then the rest, by .ksy stem."""
        mine = sorted(k for k, f in self.record_format.items() if f == fkey)
        seen, order = set(), []

        def visit(k):
            if k in seen or k not in self.records:
                return
            seen.add(k)
            order.append(k)
            for f in self.fields_by_record.get(k, []):
                if f['type'] == 'record' and f.get('element'):
                    visit(f['element'])

        for r in sorted(self.regions_by_format.get(fkey, []), key=lambda r: (r['offset'], r['key'])):
            if r.get('record'):
                visit(r['record'])
        for k in mine:
            visit(k)
        return [k for k in order if self.record_format.get(k) == fkey]

    def page_of(self, kind, key):
        if kind == 'region':
            return 'formats/%s.html' % self.region_by_key[key]['format']
        if kind == 'record':
            return 'formats/%s.html' % self.record_format[key]
        if kind == 'field':
            return 'formats/%s.html' % self.field_record_format[key]
        if kind == 'enum':
            return 'enums.html'
        raise KeyError(kind)


def radio_slug(radio):
    return radio.lower().replace('-', '')


def prefix_of(page):
    return '../' if '/' in page else ''


def link_to(page, target_page, frag=''):
    """Relative href from `page` to `target_page#frag` (relative links only)."""
    if page == target_page:
        return '#' + frag if frag else '#'
    prefix = prefix_of(page)
    return prefix + target_page + ('#' + frag if frag else '')


# ---------------------------------------------------------------------------------------------- SVG

def svg_defs():
    return ('<svg class="defs" width="0" height="0" aria-hidden="true" focusable="false"><defs>'
            '<pattern id="hatch-unknown" width="6" height="6" patternUnits="userSpaceOnUse" patternTransform="rotate(45)">'
            '<rect width="6" height="6" class="hatch-bg"/><line x1="0" y1="0" x2="0" y2="6" class="hatch-line"/></pattern>'
            '</defs></svg>')


def short(s, n):
    return s if len(s) <= n else s[:max(1, n - 1)] + '…'


def evidence_badge(obj):
    ev = obj.get('evidence')
    if not ev:
        return ''
    src = ', '.join(obj.get('source') or [])
    return ('<span class="ev ev-%s" title="%s">%s</span>' % ({'?': 'Q'}.get(ev, ev), esc(EVIDENCE_DOC.get(ev, '')), esc(ev))
            + ('<small class="src">%s</small>' % esc(src) if src else ''))


def strip_svg(items, total, page, children=None, W=1000, minw=16, x0=74):
    """Two-band byte map: a strictly proportional strip (A) above a readable strip (B) with a minimum cell
    width per item; optional third band (C) with the children of items in B.

    items: dicts with anchor, label, title, offset, size, kind. children: {anchor: [items]}.
    """
    children = children or {}
    wb = W - x0 - 2
    n = len(items)
    ya, ha = 22, 22
    yb, hb = 78, 104
    yc, hc = yb + hb + 12, 70
    has_children = any(children.get(it['anchor']) for it in items)
    height = (yc + hc if has_children else yb + hb) + 24
    out = ['<svg class="map" viewBox="0 0 %d %d" role="img" xmlns="http://www.w3.org/2000/svg">' % (W, height)]
    out.append('<text class="axis" x="4" y="%d">true scale</text>' % (ya + 15))
    out.append('<text class="axis" x="4" y="%d">readable</text>' % (yb + 14))
    if has_children:
        out.append('<text class="axis" x="4" y="%d">sub-regions</text>' % (yc + 14))
    out.append('<text class="axis" x="%d" y="%d">0</text>' % (x0, ya - 6))
    out.append('<text class="axis" text-anchor="end" x="%d" y="%d">%s bytes</text>' % (x0 + wb, ya - 6, format(total, ',')))

    def cell(it, x, y, w, h, label_chars, rot):
        title = it['title']
        s = ['<a href="%s"><rect class="cell k-%s" x="%.2f" y="%d" width="%.2f" height="%d"><title>%s</title></rect>'
             % (esc(it['href']), it['kind'], x, y, w, h, esc(title))]
        if rot and w >= 13:
            s.append('<text class="lbl" transform="translate(%.2f %d) rotate(-90)">%s</text>'
                     % (x + w / 2 + 4, y + h - 6, esc(short(it['label'], label_chars))))
        s.append('</a>')
        return ''.join(s)

    # band A: true scale
    pos_a = []
    for it in items:
        x = x0 + it['offset'] / total * wb
        w = max(it['size'] / total * wb, 0.8)
        pos_a.append((x, w))
        out.append(cell(it, x, ya, w, ha, 0, False))
    # band B: min width + proportional remainder
    spare = max(wb - n * minw, 0)
    tot_items = sum(it['size'] for it in items) or 1
    x = x0
    pos_b = []
    for it in items:
        w = minw + spare * it['size'] / tot_items
        pos_b.append((x, w))
        x += w
    scale_b = wb / (x - x0) if x - x0 > wb else 1.0
    for it, (x, w) in zip(items, pos_b):
        x = x0 + (x - x0) * scale_b
        w *= scale_b
        out.append(cell(it, x, yb, w, hb, 16, True))
    # guide lines A -> B
    guides = []
    for (xa, wa), (xb, wb_), it in zip(pos_a, pos_b, items):
        xb = x0 + (xb - x0) * scale_b
        wb_ = wb_ * scale_b
        guides.append('<line class="guide" x1="%.2f" y1="%d" x2="%.2f" y2="%d"/>' % (xa + wa / 2, ya + ha, xb + wb_ / 2, yb))
    out.extend(guides)
    # band C: children under their parent
    if has_children:
        for it, (xp, wp) in zip(items, pos_b):
            kids = children.get(it['anchor'])
            if not kids:
                continue
            xp = x0 + (xp - x0) * scale_b
            wp *= scale_b
            ktot = sum(k['size'] for k in kids) or 1
            kmin = min(14.0, wp / len(kids))
            kspare = max(wp - kmin * len(kids), 0)
            xx = xp
            out.append('<line class="guide" x1="%.2f" y1="%d" x2="%.2f" y2="%d"/>' % (xp, yb + hb, xp, yc))
            out.append('<line class="guide" x1="%.2f" y1="%d" x2="%.2f" y2="%d"/>' % (xp + wp, yb + hb, xp + wp, yc))
            for k in kids:
                w = kmin + kspare * k['size'] / ktot
                out.append(cell(k, xx, yc, w, hc, 11, True))
                xx += w
    out.append('</svg>')
    return ''.join(out)


def segments_of(field):
    """Bit segments (start, end) in stream order (bit 0 = MSB of the first byte) of a field."""
    off, size = field['offset'], field['size']
    if 'mask' in field:
        m = int(field['mask'], 16)
        runs, cur = [], None
        for b in range(7, -1, -1):  # MSB first
            if m >> b & 1:
                cur = [b, b] if cur is None else [cur[0], b]
            elif cur is not None:
                runs.append(cur)
                cur = None
        if cur is not None:
            runs.append(cur)
        return [(off * 8 + (7 - hi), off * 8 + (7 - lo)) for hi, lo in runs]
    return [(off * 8, (off + size) * 8 - 1)]


def tile_segments(rec, fields):
    """Sorted, gap-filled list of (start, end, field-or-None) over the whole record, derived fields skipped."""
    segs = []
    for f in fields:
        if f.get('derived'):
            continue
        for s, e in segments_of(f):
            segs.append((s, e, f))
    segs.sort(key=lambda t: (t[0], t[1]))
    out, pos = [], 0
    end = rec['size'] * 8
    for s, e, f in segs:
        if s > pos:
            out.append((pos, s - 1, None))
        if s < pos:  # overlap (alternatives): clip, keep it drawable
            s = pos
        if e < s:
            continue
        out.append((s, e, f))
        pos = e + 1
    if pos < end:
        out.append((pos, end - 1, None))
    return out


def field_label(f):
    return f['key'][len(f['record']) + 1:] if f['key'].startswith(f['record'] + '.') else f['key']


def grid_width(size):
    return 8 if size <= 12 else 32


def grid_svg(rec, fields):
    """Bit/byte grid of one record: each field a labelled cell linking to #field-<key>."""
    W = grid_width(rec['size'])
    segs = tile_segments(rec, fields)
    gw, gx, gy, rh = 640, 58, 24, 26
    unit = gw / W
    nrows = (rec['size'] * 8 + W - 1) // W
    height = gy + nrows * rh + 6
    out = ['<svg class="grid" viewBox="0 0 %d %d" role="img" xmlns="http://www.w3.org/2000/svg">' % (gx + gw + 6, height)]
    step = 1 if W == 8 else 8
    for b in range(0, W, step):
        out.append('<text class="axis" text-anchor="middle" x="%.1f" y="%d">%d</text>' % (gx + (b + (0.5 if step == 1 else 0)) * unit + (0 if step == 1 else 8 * unit / 2 - 0), gy - 8, b))
    for r in range(nrows):
        y = gy + r * rh
        out.append('<text class="axis" text-anchor="end" x="%d" y="%d">%s</text>' % (gx - 6, y + rh / 2 + 4, hx(r * W // 8, 2)))
    first_seen = set()
    for s, e, f in segs:
        for r in range(s // W, e // W + 1):
            a, b = max(s, r * W), min(e, r * W + W - 1)
            x, y = gx + (a - r * W) * unit, gy + r * rh
            w = (b - a + 1) * unit
            if f is None:
                out.append('<rect class="cell k-unknown" x="%.1f" y="%d" width="%.1f" height="%d"><title>not covered by a field</title></rect>' % (x, y, w, rh))
                continue
            lbl = field_label(f)
            cont = f['key'] in first_seen
            first_seen.add(f['key'])
            chars = int(w / 6.4)
            title = '%s  bytes %s+%d%s' % (f['key'], hx(f['offset'], 2), f['size'], '  mask ' + f['mask'] if 'mask' in f else '')
            out.append('<a href="#field-%s"><rect class="cell k-%s" x="%.1f" y="%d" width="%.1f" height="%d"><title>%s</title></rect>'
                       % (esc(f['key']), f['kind'], x, y, w, rh, esc(title)))
            if chars >= 2:
                out.append('<text class="lbl" x="%.1f" y="%d" text-anchor="middle">%s</text>'
                           % (x + w / 2, y + rh / 2 + 4, esc(short(('…' if cont else '') + lbl, chars))))
            out.append('</a>')
    out.append('</svg>')
    return ''.join(out)


def mermaid_packet(rec, fields):
    lines = ['packet-beta']
    for s, e, f in tile_segments(rec, fields):
        label = field_label(f) if f else 'gap'
        label = label.replace('"', "'")
        lines.append('%s: "%s"' % (('%d-%d' % (s, e)) if e > s else str(s), label))
    return '\n'.join(lines)


# ---------------------------------------------------------------------------------------------- HTML

def badge_kind(kind):
    return '<span class="kind k-%s-bg">%s</span>' % (kind, esc(kind))


def code(s):
    return '<code>%s</code>' % esc(s)


def legend():
    parts = ['<ul class="legend">']
    for k in KINDS:
        parts.append('<li><svg width="18" height="12" viewBox="0 0 18 12"><rect class="cell k-%s" width="18" height="12"/></svg> '
                     '<b>%s</b> <span class="muted">%s</span></li>' % (k, k, esc(KIND_DOC[k])))
    parts.append('</ul>')
    return ''.join(parts)


def evidence_legend():
    parts = ['<ul class="legend">']
    for k in ['C', 'E', '?']:
        parts.append('<li><span class="ev ev-%s">%s</span> %s</li>' % ({'?': 'Q'}.get(k, k), esc(k), esc(EVIDENCE_DOC[k])))
    parts.append('</ul><p class="muted">Sources: ' + ', '.join(esc(k) + ' (' + esc(v) + ')' for k, v in sorted(SOURCE_DOC.items())) + '.</p>')
    return ''.join(parts)


def mermaid_available(out, mermaid):
    """Copy the Mermaid file given by --mermaid into assets/ after checking it against tools/build_deps.json."""
    if not mermaid:
        return False
    p = pathlib.Path(mermaid)
    want = json.loads(DEPS.read_text(encoding='utf-8'))['mermaid']['sha256']
    if hashlib.sha256(p.read_bytes()).hexdigest() != want:
        raise SystemExit('%s: sha256 does not match tools/build_deps.json' % p)
    shutil.copyfile(p, out / 'assets' / 'mermaid.min.js')
    return True


class Site:
    def __init__(self, model, out, mermaid=None):
        self.m = model
        self.out = out
        self.mermaid_src = mermaid
        self.mermaid = False

    # -- shared chrome
    def page(self, path, title, body, nav='', head_extra=''):
        prefix = prefix_of(path)
        scripts = ''
        if self.mermaid:
            scripts += ('<script src="%sassets/mermaid.min.js"></script>'
                        '<script>mermaid.initialize({startOnLoad:true,theme:"neutral"});</script>' % prefix)
        scripts += '<script src="%sassets/site.js"></script>' % prefix
        foot = ('<footer>spec_version <b>%s</b> &middot; generated by <code>tools/spec_docs.py</code> from '
                '<code>spec/dictionary/*.json</code>; no timestamp, output is reproducible.</footer>' % esc(self.m.spec_version))
        return ('<!doctype html>\n<html lang="en"><head><meta charset="utf-8">'
                '<meta name="viewport" content="width=device-width, initial-scale=1">'
                '<title>%s – jayt spec</title><link rel="stylesheet" href="%sassets/style.css">%s</head>\n'
                '<body>%s<div class="shell"><aside class="side"><div class="brand"><a href="%sindex.html">jayt spec</a> '
                '<small>%s</small> <button id="theme" type="button" title="toggle light/dark">&#9680;</button></div>'
                '<input id="q" type="search" placeholder="search…" aria-label="search the spec; also filters navigation and tables"><ul id="res" class="res" hidden></ul>%s</aside>'
                '<main class="main">%s%s</main></div>%s</body></html>\n'
                % (esc(title), prefix, head_extra, svg_defs(), prefix, esc(self.m.spec_version), self.nav_common(path) + nav, body, foot, scripts))

    def nav_common(self, path):
        prefix = prefix_of(path)
        s = ['<nav class="nav"><h4>Formats</h4>']
        for f in self.m.formats:
            p = 'formats/%s.html' % f['key']
            s.append('<a href="%s%s"%s>%s</a>' % (prefix, p, ' class="cur"' if p == path else '', esc(f['name'])))
        s.append('<h4>Menus</h4>')
        for slug in sorted(self.m.menus):
            p = 'menu/%s.html' % slug
            s.append('<a href="%s%s"%s>%s menu</a>' % (prefix, p, ' class="cur"' if p == path else '', esc(self.m.menus[slug]['radio'])))
        if self.m.protocols:
            s.append('<h4>Protocols</h4>')
            for slug in sorted(self.m.protocols):
                p = 'protocol/%s.html' % slug
                s.append('<a href="%s%s"%s>%s protocol</a>' % (prefix, p, ' class="cur"' if p == path else '', esc(self.m.protocols[slug]['radio'])))
        s.append('<h4>Reference</h4><a href="%senums.html"%s>Enums</a>' % (prefix, ' class="cur"' if path == 'enums.html' else ''))
        s.append('<a href="%srelationships.html"%s>Relationships</a>' % (prefix, ' class="cur"' if path == 'relationships.html' else ''))
        if self.m.norm:
            s.append('<a href="%snormalisation.html"%s>Conversion rules</a>' % (prefix, ' class="cur"' if path == 'normalisation.html' else ''))
        if self.m.check:
            s.append('<a href="%scheck.html"%s>Check codes</a>' % (prefix, ' class="cur"' if path == 'check.html' else ''))
        s.append('<a href="%sschemas.html"%s>JSON Schemas</a>' % (prefix, ' class="cur"' if path == 'schemas.html' else ''))
        s.append('</nav>')
        return ''.join(s)

    # -- index
    def index(self):
        m = self.m
        rows = []
        for f in m.formats:
            lay = '; '.join('%s: %s B%s' % (esc(l['name']), format(l['size'], ','), '+' if l.get('variable') else '') for l in f['layouts'])
            rows.append('<tr><td><a href="formats/%s.html">%s</a><br><code>%s</code></td><td>%s</td><td>%s</td><td>%s</td><td>%s</td><td>%s</td></tr>'
                        % (esc(f['key']), esc(f['name']), esc(f['key']), esc(f['radio']), lay,
                           len(m.regions_by_format.get(f['key'], [])), len(m.format_records(f['key'])), evidence_badge(f)))
        body = ['<h1>jayt specification</h1>',
                '<p class="lead">Machine-readable description of the Yaesu FTX-1 and FT-3185 file formats and protocols. '
                'Everything here is generated from <code>spec/</code>; edit the spec, not these pages.</p>',
                '<table class="kv"><tr><th>spec_version</th><td>%s</td><th>radios</th><td>%s</td></tr>'
                '<tr><th>formats</th><td>%d</td><th>regions / records / fields</th><td>%d / %d / %d</td></tr>'
                '<tr><th>enums</th><td>%d (%d values)</td><th>spec date</th><td>%s</td></tr></table>'
                % (esc(m.spec_version), esc(', '.join(m.version.get('radios', []))), len(m.formats), len(m.regions), len(m.records),
                   len(m.fields), len(m.enums), sum(len(e['values']) for e in m.enums), esc(m.version.get('date', '')))]
        body.append('<h2 id="formats">Formats</h2><div class="tw"><table><thead><tr><th>Format</th><th>Radio</th><th>Layouts</th><th>Regions</th><th>Records</th><th>Evidence</th></tr></thead><tbody>%s</tbody></table></div>' % ''.join(rows))
        mrows = []
        for slug in sorted(m.menus):
            d = m.menus[slug]
            counts = ', '.join('%d %s' % (len(d[k]), k.replace('_', ' ')) for k, _, _ in MENU_SECTIONS if d.get(k))
            mrows.append('<tr><td><a href="menu/%s.html">%s menu</a></td><td>%s</td><td>%s</td></tr>'
                         % (esc(slug), esc(d['radio']), d['manual_rows'], esc(counts)))
        body.append('<p>See <a href="relationships.html">Relationships</a>: file &harr; image &harr; document &harr; radio, FTX-1 &harr; FT-3185 shared fields, document keys.</p>')
        body.append('<h2 id="menus">Menus</h2><div class="tw"><table><thead><tr><th>Menu</th><th>Manual rows</th><th>Items</th></tr></thead><tbody>%s</tbody></table></div>' % ''.join(mrows))
        if m.protocols:
            prow = []
            for slug in sorted(m.protocols):
                d = m.protocols[slug]
                described = ', '.join(esc(k) for k in ('link', 'frames', 'commands', 'address_map', 'sequences') if d.get(k))
                prow.append('<tr><td><a href="protocol/%s.html">%s protocol</a></td><td>%d / %d / %d</td><td>%s</td></tr>'
                            % (esc(slug), esc(d['radio']), len(d['read_allowlist']), len(d['write_set']), len(d['deny']),
                               described or '<span class="muted">safety lists only</span>'))
            body.append('<h2 id="protocols">Protocols</h2><div class="tw"><table><thead><tr><th>Protocol</th>'
                        '<th>Read allowlist / write set / deny entries</th><th>Described</th></tr></thead><tbody>%s</tbody></table></div>' % ''.join(prow))
        body.append('<h2 id="legend">Legend</h2><div class="two"><div><h3>Region and field kinds</h3>%s</div><div><h3>Evidence</h3>%s</div></div>' % (legend(), evidence_legend()))
        body.append('<h2 id="reading">Reading a format page</h2><ul>'
                    '<li><b>Byte map</b>: upper strip is strictly to scale; the lower strip gives every region a minimum width so small regions stay visible.</li>'
                    '<li><b>Regions</b>: a gap-free tiling of each layout. <b>Records</b>: a gap-free tiling of fields down to the bit.</li>'
                    '<li><b>Packet diagram</b>: bit 0 is the most significant bit of the first byte (stream order); masks are given as in the dictionary.</li></ul>')
        self.write('index.html', self.page('index.html', 'Overview', ''.join(body)))

    # -- enums
    def enums_page(self):
        m = self.m
        nav = ['<nav class="nav"><h4>Enums</h4>']
        body = ['<h1>Enums</h1><p class="lead">%d enums, %d values. Values not listed stay raw integers in the radio document.</p>'
                % (len(m.enums), sum(len(e['values']) for e in m.enums))]
        for e in m.enums:
            nav.append('<a href="#enum-%s">%s</a>' % (esc(e['key']), esc(e['key'])))
            users = ''
            if m.enum_users.get(e['key']):
                users = '<p class="muted">Used by: %s</p>' % ', '.join(
                    '<a href="%s">%s</a>' % (esc(link_to('enums.html', m.page_of('field', k), 'field-' + k)), esc(k)) for k in sorted(m.enum_users[e['key']]))
            body.append('<section><h2 id="enum-%s">%s <small>%s</small></h2><p>%s %s %s</p><p>%s</p>%s'
                        % (esc(e['key']), esc(e['name']), code(e['key']), evidence_badge(e),
                           '<span class="muted">radios: %s</span>' % esc(', '.join(e['radios'])),
                           ('<span class="muted">unit: %s</span>' % esc(e['unit'])) if e.get('unit') else '', esc(e.get('doc', '')), users))
            vend = sorted({k for v in e['values'] for k in (v.get('display') or {})})
            head = '<th>Value</th><th>Hex</th><th>Name</th>%s<th>Number</th><th>Evidence</th><th>Doc</th>' % ''.join('<th>%s</th>' % esc(v) for v in vend)
            rows = []
            for v in e['values']:
                rows.append('<tr id="enum-%s-%d"><td class="num">%d</td><td class="num">%s</td><td>%s</td>%s<td class="num">%s</td><td>%s</td><td>%s</td></tr>'
                            % (esc(e['key']), v['value'], v['value'], hx(v['value'], 2), esc(v['name']),
                               ''.join('<td>%s</td>' % esc((v.get('display') or {}).get(k, '')) for k in vend),
                               esc(v['number']) if 'number' in v else '', evidence_badge(v), esc(v.get('doc', ''))))
            body.append('<div class="tw"><table><thead><tr>%s</tr></thead><tbody>%s</tbody></table></div></section>' % (head, ''.join(rows)))
        nav.append('</nav>')
        self.write('enums.html', self.page('enums.html', 'Enums', ''.join(body), nav=''.join(nav)))

    # -- normalisation
    def normalisation_page(self):
        nd = self.m.norm
        nav = ['<nav class="nav"><h4>Conversion rules</h4><a href="#countries">ARS country tables</a>']
        body = ['<h1>Conversion rules</h1><p class="lead">Rules that turn an RT Systems document channel into a radio channel and back, derive the '
                'informational transmit frequency and give the nearest value a program accepts '
                '(spec/dictionary/normalisation.json). The data of each rule is in its parameters; the code implements the rules from them.</p>',
                '<h2 id="countries">ARS country tables</h2><p class="muted">The automatic repeater shift by receive frequency; both edges inclusive.</p>']
        for c in nd['countries']:
            rows = ''.join('<tr><td class="num">%s</td><td class="num">%s</td><td class="num">%s</td><td>%s</td></tr>'
                           % (format(e['low_hz'], ','), format(e['high_hz'], ','), format(e['offset_hz'], ','), esc(e['direction'])) for e in c['ars'])
            body.append('<section id="%s"><h3>%d &ndash; %s %s</h3><p>%s</p><div class="tw"><table><thead><tr><th>From Hz</th><th>To Hz</th><th>Offset Hz</th><th>Direction</th></tr></thead><tbody>%s</tbody></table></div></section>'
                        % (esc(c['key']), c['number'], esc(c['name']) + (' <small>(label %s)</small>' % esc(c['label']) if c.get('label') else ''),
                           evidence_badge(c), esc(c.get('doc', '')), rows))
        body.append('<h2 id="rules">Rules</h2>')
        for r in nd['rules']:
            nav.append('<a href="#rule-%s">%s</a>' % (esc(r['key']), esc(r['key'])))
            body.append('<section id="rule-%s"><h3>%s <small>%s</small></h3><p>%s %s</p><p>%s</p><pre>%s</pre></section>'
                        % (esc(r['key']), esc(r['key']), code(r['rule']), evidence_badge(r), '', esc(r.get('doc', '')),
                           esc(json.dumps(r['params'], indent=2, ensure_ascii=False))))
        nav.append('</nav>')
        self.write('normalisation.html', self.page('normalisation.html', 'Conversion rules', ''.join(body), nav=''.join(nav)))

    # -- check
    def use_link(self, u):
        """A `uses` entry of a check rule as a link to the page that documents the object (plain code when it is a pattern)."""
        m, label = self.m, '%s %s' % (u['kind'], u['key'])
        try:
            if u['key'] == '*':
                return '<code>%s: every %s the rule names</code>' % (esc(u['file']), esc(u['kind']))
            if u['file'] == 'normalisation.json':
                return '<a href="normalisation.html#rule-%s">normalisation rule %s</a>' % (esc(u['key']), esc(u['key']))
            if u['kind'] == 'format':
                return '<a href="formats/%s.html">format %s</a>' % (esc(u['key']), esc(u['key']))
            if u['kind'] in ('region', 'record', 'field'):
                return '<a href="%s#%s-%s">%s</a>' % (esc(m.page_of(u['kind'], u['key'])), u['kind'], esc(u['key']), esc(label))
            if u['kind'] == 'enum':
                return '<a href="enums.html#enum-%s">enum %s</a>' % (esc(u['key']), esc(u['key']))
        except KeyError:
            pass
        return '<code>%s</code>' % esc(label)

    def check_page(self):
        cj = self.m.check
        nav = ['<nav class="nav"><h4>Check codes</h4><a href="#conventions">Conventions</a><a href="#codes">Codes</a><a href="#rules">Rules</a>']
        body = ['<h1>Check codes</h1><p class="lead">What strict check mode (<code>jayt check</code>, SPEC R10) reports, from '
                'spec/dictionary/check.json. A finding has a code, a severity, an offset, a region and a message; each rule below says which spec '
                'data it reads, so an implementation takes the rules from the spec. The conformance mutants in <code>conformance/check/</code> '
                'carry the expected findings.</p>']
        body.append('<h2 id="conventions">Conventions</h2><table class="kv">%s</table>'
                    % ''.join('<tr><th>%s</th><td>%s</td></tr>' % (esc(k), esc(v)) for k, v in cj['conventions'].items()))
        body.append('<h2 id="codes">Codes</h2><div class="tw"><table><thead><tr><th>Code</th><th>Severity</th><th>Meaning</th><th>Evidence</th></tr></thead><tbody>')
        for c in cj['codes']:
            body.append('<tr id="code-%s"><td><code>%s</code></td><td>%s</td><td>%s<br><small class="muted">%s</small></td><td>%s</td></tr>'
                        % (esc(c['key']), esc(c['key']), esc(' / '.join(c['severities'])), esc(c['summary']), esc(c['doc']), evidence_badge(c)))
        body.append('</tbody></table></div><h2 id="rules">Rules</h2>')
        for r in cj['rules']:
            nav.append('<a class="sub" href="#rule-%s">%s</a>' % (esc(r['key']), esc(r['key'])))
            uses = ', '.join(self.use_link(u) for u in r['uses']) or '<span class="muted">none</span>'
            params = '<pre>%s</pre>' % esc(json.dumps(r['params'], indent=2, ensure_ascii=False)) if r.get('params') else ''
            body.append('<section id="rule-%s"><h3>%s <small><a href="#code-%s">%s</a> &middot; %s%s</small></h3><p>%s %s</p>'
                        '<table class="kv"><tr><th>formats</th><td>%s</td><th>input</th><td>%s</td></tr>'
                        '<tr><th>offset</th><td colspan="3">%s</td></tr><tr><th>uses</th><td colspan="3">%s</td></tr></table>%s</section>'
                        % (esc(r['key']), esc(r['key']), esc(r['code']), esc(r['code']), esc(r['severity']),
                           ' &middot; ends the check' if r['fatal'] else '', evidence_badge(r), esc(r['doc']),
                           esc(', '.join(r['formats'])), esc(r['input']), esc(r['offset']), uses, params))
        nav.append('</nav>')
        self.write('check.html', self.page('check.html', 'Check codes', ''.join(body), nav=''.join(nav)))

    # -- formats
    def layout_regions(self, fkey, layout):
        return [r for r in self.m.regions_by_format.get(fkey, []) if layout['name'] in r['layouts']]

    def eff_size(self, r, layout):
        return r['size'] or max(layout['size'] - r['offset'], 1)

    def region_item(self, r, layout, page):
        size = self.eff_size(r, layout)
        label = r['name']
        if r.get('count'):
            label += ' ×%d' % r['count']
        return {
            'anchor': r['key'], 'label': label, 'offset': r['offset'], 'size': size, 'kind': r['kind'],
            'href': link_to(page, page, 'region-' + r['key']),
            'title': '%s (%s) – %s, offset %s, %s bytes%s' % (r['name'], r['key'], r['kind'], hx(r['offset']), format(size, ','),
                                                                 ' (variable)' if not r['size'] else ''),
        }

    def coverage_table(self, lr, layout):
        """Share of the layout by region kind, counted on the leaf regions (a region with sub-regions is counted through them)."""
        parents = {r['parent'] for r in lr if r.get('parent')}
        by = {k: 0 for k in KINDS}
        for r in lr:
            if r['key'] not in parents:
                by[r['kind']] += self.eff_size(r, layout)
        tot = sum(by.values()) or 1
        cells = ''.join('<tr><td><svg width="18" height="12" viewBox="0 0 18 12"><rect class="cell k-%s" width="18" height="12"/></svg> %s</td>'
                        '<td class="num">%s</td><td class="num">%.1f %%</td></tr>' % (k, k, format(by[k], ','), 100.0 * by[k] / tot) for k in KINDS if by[k])
        decoded = by['decoded'] + by['structure'] + by['unused'] + by['zero']
        return ('<details class="mm" open><summary>Coverage of layout <code>%s</code>: <b>%.1f %%</b> of %s bytes understood, %s listed as unknown (every byte is tiled)</summary>'
                '<div class="tw"><table class="cov"><thead><tr><th>Kind</th><th>Bytes</th><th>Share</th></tr></thead><tbody>%s</tbody></table></div></details>'
                % (esc(layout['name']), 100.0 * decoded / tot, format(tot, ','), format(by['unknown'], ','), cells))

    def format_page(self, f):
        m = self.m
        page = 'formats/%s.html' % f['key']
        regions = sorted(m.regions_by_format.get(f['key'], []), key=lambda r: (r['offset'], 0 if not r.get('parent') else 1, r['key']))
        records = m.format_records(f['key'])
        nav = ['<nav class="nav"><h4>This page</h4><a href="#bytemap">Byte map</a><a href="#regions">Regions</a><a href="#records">Records</a>'
               '<details><summary>Regions (%d)</summary>' % len(regions)]
        for r in regions:
            nav.append('<a class="sub%s" href="#region-%s">%s</a>' % (' child' if r.get('parent') else '', esc(r['key']), esc(r['name'])))
        nav.append('</details><details><summary>Records (%d)</summary>' % len(records))
        for k in records:
            nav.append('<a href="#record-%s">%s</a>' % (esc(k), esc(m.records[k]['name'])))
        nav.append('</details></nav>')

        body = ['<h1>%s</h1>' % esc(f['name']),
                '<p class="lead">%s</p>' % esc(f.get('doc', '')),
                '<table class="kv"><tr><th>key</th><td>%s</td><th>radio</th><td>%s</td></tr>'
                '<tr><th>layouts</th><td>%s</td><th>evidence</th><td>%s</td></tr>'
                '<tr><th>.ksy</th><td>%s</td><th>embeds</th><td>%s</td></tr></table>'
                % (code(f['key']), esc(f['radio']),
                   '<br>'.join('<b>%s</b> %s B%s%s' % (esc(l['name']), format(l['size'], ','), ' (minimum)' if l.get('variable') else '',
                                                      ' <span class="muted">%s</span>' % esc(l['doc']) if l.get('doc') else '') for l in f['layouts']),
                   evidence_badge(f), code(f['ksy']),
                   ('<a href="%s">%s</a>' % (esc(link_to(page, 'formats/%s.html' % f['embeds'])), esc(f['embeds']))) if f.get('embeds') else '–')]

        body.extend(self.container_sections(f, page, nav))

        # byte maps
        body.append('<h2 id="bytemap">Byte map</h2>')
        body.append('<p class="muted">Upper strip: strictly to scale (a 3-byte region is under a pixel wide). Lower strip: every region gets a minimum width '
                    'plus a share of the remaining width proportional to its bytes, so small regions stay clickable; it is <b>not</b> to scale. '
                    'Sub-regions are shown under their parent. Each cell links to its table row.</p>')
        body.append(legend())
        for l in f['layouts']:
            lr = self.layout_regions(f['key'], l)
            top = [r for r in lr if not r.get('parent')]
            kids = {}
            for r in lr:
                if r.get('parent'):
                    kids.setdefault(r['parent'], []).append(r)
            items = [self.region_item(r, l, page) for r in sorted(top, key=lambda r: (r['offset'], r['key']))]
            children = {p: [self.region_item(r, l, page) for r in sorted(v, key=lambda r: (r['offset'], r['key']))] for p, v in kids.items()}
            body.append('<h3 id="layout-%s">Layout <code>%s</code> – %s bytes%s</h3><div class="mapwrap">%s</div>'
                        % (esc(l['name']), esc(l['name']), format(l['size'], ','), ' (minimum)' if l.get('variable') else '',
                           strip_svg(items, l['size'], page, children)))
            body.append(self.coverage_table(lr, l))

        # region table
        rrows = []
        for r in regions:
            rec = ''
            if r.get('record'):
                rec = '<a href="%s">%s</a>' % (esc(link_to(page, m.page_of('record', r['record']), 'record-' + r['record'])), esc(r['record']))
                if r.get('count'):
                    rec += ' ×%d' % r['count']
            size = format(r['size'], ',') if r['size'] else 'variable'
            if r.get('size_rule'):
                size += '<br><small class="muted">%s</small>' % esc(r['size_rule'])
            rrows.append('<tr id="region-%s"%s><td class="num">%s<br><small class="muted">%d</small></td><td class="num">%s</td><td>%s</td><td>%s</td><td>%s%s</td><td>%s</td><td>%s</td><td>%s</td><td>%s</td></tr>'
                         % (esc(r['key']), ' class="child"' if r.get('parent') else '', hx(r['offset']), r['offset'], size,
                            esc(', '.join(r['layouts'])), badge_kind(r['kind']), esc(r['name']),
                            ' <small class="muted">in <a href="#region-%s">%s</a></small>' % (esc(r['parent']), esc(r['parent'].split('.')[-1])) if r.get('parent') else '',
                            esc(r.get('vendor_name', '')), rec, evidence_badge(r), esc(r.get('doc', ''))
                            + (' <small class="muted">Copy of <a href="%s">%s</a>.</small>' % (
                                esc(link_to(page, m.page_of('region', r['copy_of']), 'region-' + r['copy_of'])), esc(r['copy_of']))
                               if r.get('copy_of') else '')
                            + (' <small class="muted"><b>Volatile</b> (changes between reads of an idle radio; %s): %s %s</small>' % (
                                esc('%s, %s' % (r['volatile']['evidence'], ', '.join(r['volatile']['source']))),
                                esc('; '.join('0x%X+%d %s' % (r['offset'] + g['offset'], g['size'], g['name']) for g in r['volatile']['ranges']) + '.'),
                                esc(r['volatile']['doc']))
                               if r.get('volatile') else '')))
        body.append('<h2 id="regions">Regions</h2><div class="tw"><table><thead><tr><th>Offset</th><th>Size</th><th>Layouts</th><th>Kind</th><th>Name</th><th>Vendor name</th><th>Record</th><th>Evidence</th><th>Doc</th></tr></thead><tbody>%s</tbody></table></div>' % ''.join(rrows))

        # records
        body.append('<h2 id="records">Records</h2>')
        for k in records:
            body.append(self.record_section(k, page))
        self.write(page, self.page(page, f['name'], ''.join(body), nav=''.join(nav)))

    def container_sections(self, f, page, nav):
        """Sections of a format page for the container rules a byte layout cannot state: the `codec` of a container with a
        banner, key and checksum, and the `assembly` of a body built from a radio image with the table of its copies."""
        m = self.m
        out = []

        def kv(rows):
            return '<table class="kv">%s</table>' % ''.join('<tr><th>%s</th><td>%s</td></tr>' % (esc(k), v) for k, v in rows)
        c = f.get('codec')
        if c:
            nav[0] = nav[0].replace('<details>', '<a href="#codec">Container codec</a><details>', 1)
            b, o, k, ver = c['banner'], c['obfuscation'], c['checksum'], c['version']
            key = bytes.fromhex(o['key_hex'])
            out.append('<h2 id="codec">Container codec</h2><p class="muted">What the byte layout (.ksy) cannot state: the banner template, the key of the body '
                       'and the checksum. An implementation takes these values from <code>formats[].codec</code> of fields.json.</p>')
            out.append('<h3>Banner</h3><p>%s %s</p>%s' % (evidence_badge(b), esc(b['doc']), kv([
                ('lines', '%d lines of %d characters, each ended by <code>%s</code> (%d bytes)' % (b['lines'], b['line_width'], esc(b['line_end_hex']), b['lines'] * (b['line_width'] + len(bytes.fromhex(b['line_end_hex']))))),
                ('blank lines', '%d, filled with <code>%s</code>' % (b['blank_lines'], esc(b['fill_hex']))),
                ('last line', code(b['template']) + ', padded with the fill byte to the line width'),
                ('version', '%s %d: %s' % (evidence_badge(ver), ver['value'], esc(ver['doc'])))])))
            out.append('<h3>Obfuscation</h3><p>%s %s</p>%s' % (evidence_badge(o), esc(o['doc']), kv([
                ('kind', code(o['kind'])), ('covers', esc(o['covers'])), ('key (%d bytes)' % len(key), '<code>%s</code>' % ' '.join('%02x' % x for x in key))])))
            out.append('<h3>Checksum</h3><p>%s %s</p>%s' % (evidence_badge(k), esc(k['doc']), kv([
                ('kind', code(k['kind'])), ('polynomial', '%s (%s)' % (code(k['polynomial']), 'reflected' if k['reflected'] else 'not reflected')),
                ('initial value / final xor', '%s / %s' % (code(k['init']), code(k['xorout']))), ('covers', esc(k['covers'])),
                ('appended bytes', '<code>%s</code>' % ' '.join('%02x' % x for x in bytes.fromhex(k['appended_hex']))), ('stored in', esc(k['stored_in']))])))
            rows = ''.join('<tr><td>%s</td><td>%s</td><td class="num">%d</td><td>%s</td><td>%s</td></tr>'
                           % (code(x['layout']), code(x['banner_name']), x['body_type'], evidence_badge(x), esc(x.get('doc', ''))) for x in c['kinds'])
            out.append('<h3>Kinds</h3><div class="tw"><table><thead><tr><th>Layout</th><th>Name in the banner</th><th>Body type word</th><th>Evidence</th><th>Doc</th></tr></thead><tbody>%s</tbody></table></div>' % rows)
        a = f.get('assembly')
        if a:
            nav[0] = nav[0].replace('<details>', '<a href="#assembly">Assembly from an image</a><details>', 1)
            out.append('<h2 id="assembly">Assembly from a radio image</h2><p>%s %s</p>' % (evidence_badge(a), esc(a['doc'])))
            out.append(kv([(k, '<pre>%s</pre>' % esc(json.dumps(a[k], indent=2))) for k in ('header', 'memlist', 'menu') if k in a]))
            for l in f['layouts']:
                rows = []
                for r in sorted((x for x in m.regions_by_format.get(f['key'], []) if l['name'] in x['layouts'] and x.get('copy_of')), key=lambda x: x['offset']):
                    tgt = m.region_by_key[r['copy_of']]
                    rows.append('<tr><td class="num">%s</td><td class="num">%s</td><td class="num">%s</td><td><a href="#region-%s">%s</a></td><td><a href="%s">%s</a></td></tr>'
                                % (hx(r['offset']), hx(r['offset'] + r['size'] - 1), hx(tgt['offset']), esc(r['key']), esc(r['name']),
                                   esc(link_to(page, m.page_of('region', r['copy_of']), 'region-' + r['copy_of'])), esc(r['copy_of'])))
                out.append('<h3>Copies in layout <code>%s</code></h3><div class="tw"><table><thead><tr><th>Body offset</th><th>Last byte</th><th>Image offset</th><th>Region</th><th>Copy of</th></tr></thead><tbody>%s</tbody></table></div>'
                           % (esc(l['name']), ''.join(rows)))
        return out

    def record_section(self, key, page):
        m = self.m
        rec = m.records[key]
        fields = m.fields_by_record.get(key, [])
        s = ['<section class="record"><h3 id="record-%s">%s <small>%s</small></h3>' % (esc(key), esc(rec['name']), code(key)),
             '<p>%s <span class="muted">%d bytes%s &middot; byte order %s &middot; </span>%s</p><p>%s</p>'
             % (evidence_badge(rec), rec['size'], ' (variable layout)' if rec.get('variable') else '', esc(rec.get('byte_order', '-')),
                code(rec['ksy']), esc(rec.get('doc', '')))]
        users = m.record_users.get(key)
        if users:
            s.append('<p class="muted">Used by: %s</p>' % ', '.join(
                '<a href="%s">%s</a>' % (esc(link_to(page, m.page_of(k, n), '%s-%s' % (k, n))), esc(n)) for k, n in sorted(users, key=lambda t: t[1])))
        real = [f for f in fields if not f.get('derived')]
        if rec.get('variable'):
            s.append('<p class="muted">Content-dependent layout: offsets are those of the canonical stream and fields may be alternatives; no diagram, the .ksy is the layout authority.</p>')
        elif rec['size'] <= MAX_GRID_BYTES:
            s.append('<div class="gridwrap">%s</div>' % grid_svg(rec, real))
            s.append('<details class="mm"><summary>Mermaid source (packet-beta)%s</summary><pre class="mermaid">%s</pre></details>'
                     % ('' if self.mermaid else ' <small class="muted">– rendered when built with --mermaid (just docs)</small>', esc(mermaid_packet(rec, real))))
        else:
            items = [{'anchor': f['key'], 'label': field_label(f), 'offset': f['offset'], 'size': f['size'], 'kind': f['kind'],
                      'href': '#field-' + f['key'],
                      'title': '%s – %s, offset %s, %d bytes' % (f['key'], f['kind'], hx(f['offset']), f['size'])} for f in real]
            s.append('<p class="muted">%d bytes: byte strip instead of a bit grid (upper strip to scale, lower strip with minimum widths); no Mermaid diagram.</p>' % rec['size'])
            s.append('<div class="mapwrap">%s</div>' % strip_svg(items, rec['size'], page))
        rows = []
        for f in fields:
            bits = '–'
            if 'mask' in f:
                m_ = int(f['mask'], 16)
                hi, lo = m_.bit_length() - 1, (m_ & -m_).bit_length() - 1
                bits = '%s <small class="muted">b%s</small>' % (esc(f['mask']), ('%d' % hi) if hi == lo else '%d..%d' % (hi, lo))
            typ = esc(f['type'])
            if f['type'] == 'record' and f.get('element'):
                typ = '<a href="%s">record %s</a>' % (esc(link_to(page, m.page_of('record', f['element']), 'record-' + f['element'])), esc(f['element']))
            if f.get('count'):
                typ += ' ×%d' % f['count']
            unit = esc(f.get('unit', ''))
            if 'scale' in f:
                unit += (' ' if unit else '') + '<small class="muted">×%s</small>' % esc(f['scale'])
            en = ''
            if f.get('enum'):
                en = '<a href="%s">%s</a>' % (esc(link_to(page, 'enums.html', 'enum-' + f['enum'])), esc(f['enum']))
            rg = ''
            if f.get('range'):
                rg = esc(', '.join('%s %s' % (k, v) for k, v in sorted(f['range'].items())))
            vn = '<br>'.join('%s: %s' % (esc(k), esc(v)) for k, v in sorted((f.get('vendor_names') or {}).items()))
            cells = ['<td class="num" title="%s">%s<br><small class="muted">%d</small></td>' % (esc(f['key']), hx(f['offset'], 2), f['offset']),
                     '<td>%s</td>' % bits, '<td class="num">%d</td>' % f['size'], '<td>%s</td>' % typ,
                     '<td>%s%s</td>' % (badge_kind(f['kind']), ' <small class="muted">derived</small>' if f.get('derived') else ''),
                     '<td>%s</td>' % unit, '<td>%s</td>' % en, '<td>%s</td>' % rg,
                     '<td>%s%s</td>' % (('<a href="%s">%s</a>' % (esc(link_to(page, 'relationships.html', anchor_id('dk-', f['doc_key']))), code(f['doc_key']))) if f.get('doc_key') else '',
                                        self.field_menu_links(f, page)),
                     '<td>%s</td>' % vn,
                     '<td>%s</td>' % evidence_badge(f), '<td>%s</td>' % esc(f.get('doc', ''))]
            rows.append('<tr id="field-%s"%s>%s</tr>' % (esc(f['key']), ' class="derived"' if f.get('derived') else '', ''.join(cells)))
        s.append('<div class="tw"><table><thead><tr><th>Offset</th><th>Bits / mask</th><th>Size</th><th>Type</th><th>Kind</th><th>Unit / scale</th><th>Enum</th><th>Range</th><th>Document key</th><th>Vendor names</th><th>Evidence</th><th>Doc</th></tr></thead><tbody>%s</tbody></table></div></section>' % ''.join(rows))
        return ''.join(s)

    # -- menus
    def menu_page(self, slug):
        m = self.m
        doc = m.menus[slug]
        page = 'menu/%s.html' % slug
        radio = doc['radio']
        sections = [(k, h, d) for k, h, d in MENU_SECTIONS if doc.get(k)]
        nav = ['<nav class="nav"><h4>This page</h4>']
        if doc.get('bases'):
            nav.append('<a href="#menu-%s-bases">Offset bases</a>' % slug)
        for k, h, _ in sections:
            nav.append('<a href="#menu-%s-sec-%s">%s (%d)</a>' % (slug, k, esc(h), len(doc[k])))
        for k, h, _ in sections:
            groups = self.menu_groups(doc[k])
            if len(groups) == 1 and groups[0][0] is None:
                continue
            nav.append('<details><summary>%s</summary>' % esc(h))
            for gi, (g, subs) in enumerate(groups):
                nav.append('<a href="#%s">%s</a>' % (self.group_id(slug, k, gi), esc(g)))
            nav.append('</details>')
        nav.append('</nav>')

        body = ['<h1>%s menu</h1>' % esc(radio),
                '<p class="lead">%d manual rows. Each item row has the anchor <code>menu-%s-&lt;key&gt;</code>; '
                'the image column links to the field that stores the value.</p>' % (doc['manual_rows'], slug),
                '<p class="muted">Programs: <b>rt</b> = RT Systems program, <b>adms19</b> = ADMS-19. '
                '<a href="#" class="tree-btn" data-act="expand">expand all</a> &middot; '
                '<a href="#" class="tree-btn" data-act="collapse">collapse all</a>. '
                'The filter box also filters these rows by key and name.</p>']
        if doc.get('radio_menu'):
            body.append('<p class="muted"><b>The radio\'s own menu table.</b> %s Value address offset <code>%s</code> %s</p>'
                        % (esc(doc['radio_menu']['doc']), esc(doc['radio_menu']['value_address_offset']), evidence_badge(doc['radio_menu'])))
        if doc.get('bases'):
            rows = []
            for bk, b in sorted(doc['bases'].items()):
                rows.append('<tr id="menu-%s-base-%s"><td><code>%s</code></td><td>%s</td><td class="num">%s</td><td class="num">%s</td><td>%s</td></tr>'
                            % (slug, esc(bk), esc(bk), esc(b.get('within', '')), hx(b['offset']) if 'offset' in b else '',
                               format(b['size'], ',') if 'size' in b else '', esc(b['doc'])))
            body.append('<h2 id="menu-%s-bases">Offset bases</h2><div class="tw"><table><thead><tr><th>Base</th><th>Within</th><th>Offset</th><th>Size</th><th>Doc</th></tr></thead><tbody>%s</tbody></table></div>'
                        % (slug, ''.join(rows)))
        for k, h, d in sections:
            items = doc[k]
            cols = self.menu_cols(items)
            body.append('<h2 id="menu-%s-sec-%s">%s <small>%d &middot; %s</small></h2>' % (slug, k, esc(h), len(items), esc(d)))
            groups = self.menu_groups(items)
            if len(groups) == 1 and groups[0][0] is None:
                body.append(self.menu_table(slug, groups[0][1][0][1], cols, page, doc))
                continue
            for gi, (g, subs) in enumerate(groups):
                n = sum(len(its) for _, its in subs)
                body.append('<details class="grp" id="%s"><summary><b>%s</b> <small>%d items</small></summary>' % (self.group_id(slug, k, gi), esc(g), n))
                for si, (sg, its) in enumerate(subs):
                    if sg is None:
                        body.append(self.menu_table(slug, its, cols, page, doc))
                        continue
                    body.append('<details class="grp sub" id="%s"><summary>%s <small>%d items</small></summary>%s</details>'
                                % (self.group_id(slug, k, gi, si), esc(sg), len(its), self.menu_table(slug, its, cols, page, doc)))
                body.append('</details>')
        self.write(page, self.page(page, '%s menu' % radio, ''.join(body), nav=''.join(nav)))

    @staticmethod
    def group_id(slug, sec, gi, si=None):
        return 'menu-%s-grp-%s-%d' % (slug, sec, gi + 1) + ('' if si is None else '-%d' % (si + 1))

    @staticmethod
    def menu_groups(items):
        """[(group, [(subgroup, [items])])] in order of first appearance; ungrouped items give [(None, [(None, items)])]."""
        if not any(it.get('group') for it in items):
            return [(None, [(None, list(items))])]
        groups = []
        gidx, sidx = {}, {}
        for it in items:
            g, sg = it.get('group') or '-', it.get('subgroup')
            if g not in gidx:
                gidx[g] = len(groups)
                groups.append((g, []))
            subs = groups[gidx[g]][1]
            if (g, sg) not in sidx:
                sidx[(g, sg)] = len(subs)
                subs.append((sg, []))
            subs[sidx[(g, sg)]][1].append(it)
        return groups

    @staticmethod
    def menu_cols(items):
        has = lambda k: any(it.get(k) not in (None, '', []) for it in items)  # noqa: E731
        cols = []
        if has('number'):
            cols.append('no')
        cols += ['key', 'name', 'value']
        for c, k in (('default', 'default'), ('digits', 'digits'), ('doc_key', 'doc_key'), ('programs', 'programs'),
                     ('numbering', 'numbering'), ('radio', 'radio'), ('storage', 'storage')):
            if has(k):
                cols.append(c)
        cols.append('evidence')
        return cols

    MENU_HEAD = {'no': 'No.', 'key': 'Key', 'name': 'Name', 'value': 'Value', 'default': 'Default', 'digits': 'Digits',
                 'doc_key': 'Document key', 'programs': 'Programs', 'numbering': 'Program numbering', 'radio': 'In the radio',
                 'storage': 'Storage (image / RT copy)', 'evidence': 'Evidence'}

    def menu_table(self, slug, items, cols, page, doc):
        head = ''.join('<th>%s</th>' % self.MENU_HEAD[c] for c in cols)
        rows = [self.menu_row(slug, it, cols, page, doc) for it in items]
        return '<div class="tw"><table class="menu"><thead><tr>%s</tr></thead><tbody>%s</tbody></table></div>' % (head, ''.join(rows))

    def menu_row(self, slug, it, cols, page, doc):
        cells = []
        for c in cols:
            if c == 'no':
                cells.append('<td class="num">%s</td>' % it.get('number', ''))
            elif c == 'key':
                lbl = ('EX ' + it['key']) if (slug == 'ftx1' and 'command' not in it) else it['key']
                cells.append('<td class="num"><code>%s</code>%s</td>' % (esc(lbl), ' <small class="muted">cmd %s</small>' % esc(it['command']) if it.get('command') else ''))
            elif c == 'name':
                x = ['<b>%s</b>' % esc(it['name'])]
                if it.get('function'):
                    x.append('<br><small class="muted">%s</small>' % esc(it['function']))
                if it.get('pages'):
                    x.append('<br><small class="muted">p. %s</small>' % esc(it['pages']))
                if it.get('doc'):
                    x.append('<br><small class="muted">%s</small>' % esc(it['doc']))
                cells.append('<td>%s</td>' % ''.join(x))
            elif c == 'value':
                cells.append('<td>%s</td>' % self.menu_value(it))
            elif c == 'default':
                cells.append('<td>%s</td>' % esc(it.get('default', '')))
            elif c == 'digits':
                dp = it.get('digits_programs') or {}
                x = esc(it['digits']) if 'digits' in it else ''
                if dp:
                    x += ' <small class="muted">%s</small>' % esc(' '.join('%s %d' % (k, v) for k, v in sorted(dp.items())))
                cells.append('<td class="num">%s</td>' % x)
            elif c == 'doc_key':
                cells.append('<td>%s</td>' % (('<a href="%s">%s</a>' % (esc(link_to(page, 'relationships.html', anchor_id('dk-', it['doc_key']))), code(it['doc_key']))) if it.get('doc_key') else ''))
            elif c == 'programs':
                p = it.get('programs') or {}
                x = ['%s %s' % (lbl, esc(', '.join(p[k]))) for k, lbl in (('carried_by', 'carried'), ('sent_by', 'sent'), ('read_by', 'read')) if p.get(k)]
                cells.append('<td><small>%s</small></td>' % '<br>'.join(x))
            elif c == 'numbering':
                n = it.get('numbering')
                cells.append('<td>%s</td>' % ('<code>%s</code> <small class="muted" title="which key the radio accepts">radio: %s</small> %s'
                                              % (esc(n['program_key']), esc(n['radio'].replace('_', ' ')),
                                                 evidence_badge({'evidence': n['radio_evidence']})) if n else ''))
            elif c == 'radio':
                rd = it.get('radio')
                x = []
                if rd:
                    if rd.get('key'):
                        x.append('key <code>%s</code>' % esc(rd['key']))
                    if rd.get('present'):
                        x.append('present: %s' % esc(rd['present']))
                    if 'cat_width' in rd:
                        x.append('width %d' % rd['cat_width'])
                    if rd.get('form'):
                        x.append(esc(rd['form']))
                    x.append(evidence_badge(rd))
                cells.append('<td><small>%s</small></td>' % '<br>'.join(x))
            elif c == 'storage':
                cells.append('<td>%s</td>' % self.menu_storage(slug, it, page))
            elif c == 'evidence':
                cells.append('<td>%s</td>' % evidence_badge(it))
        return '<tr id="menu-%s-%s">%s</tr>' % (slug, esc(it['key']), ''.join(cells))

    @staticmethod
    def num(x):
        return str(int(x)) if isinstance(x, float) and x.is_integer() else str(x)

    def menu_value(self, it):
        v = it.get('value')
        out = []
        if v:
            n = self.num
            t = v['type']
            if t == 'int':
                s = '%s..%s' % (n(v['min']), n(v['max']))
                if 'step' in v:
                    s += ' step %s' % n(v['step'])
                if 'unit_scale' in v:
                    s += ' &times; %s' % n(v['unit_scale'])
                if v.get('unit'):
                    s += ' ' + esc(v['unit'])
                out.append(s)
            elif t == 'enum':
                vals = ', '.join('<span class="num">%d</span>&nbsp;%s' % (e['code'], esc(e['value'])) for e in v['values'])
                if len(v['values']) > MAX_INLINE_VALUES:
                    out.append('<details><summary>enum, %d values</summary>%s</details>' % (len(v['values']), vals))
                else:
                    out.append(vals)
            elif t == 'code':
                sc = v.get('scale') or {}
                s = 'code'
                if 'min' in v:
                    s += ' %s..%s' % (n(v['min']), n(v['max']))
                parts = []
                if sc.get('zero') is not None:
                    parts.append('0 %s' % esc(sc['zero']))
                hi = n(v['max']) if 'max' in v else 'n'
                if sc:
                    parts.append('1-%s: %s + %s %s per step' % (hi, n(sc['first']), n(sc['step']), esc(sc['unit'])))
                out.append(s + (': ' + ', '.join(parts) if parts else ''))
            elif t == 'text':
                out.append('text, %d chars%s%s' % (v['chars'], ', ' + esc(v['charset']) if v.get('charset') else '',
                                                    ', pad ' + esc(v['padding']) if v.get('padding') else ''))
            elif t == 'pair':
                out.append('pair NN.MM, %s..%s' % (n(v['min']), n(v['max'])))
            elif t == 'text_list':
                out.append('%d &times; text, %d chars%s%s%s' % (v['count'], v['chars'], ', ' + esc(v['charset']) if v.get('charset') else '',
                                                               ', pad ' + esc(v['padding']) if v.get('padding') else '',
                                                               ', all zero = empty' if v.get('zero_is_empty') else ''))
            elif t == 'function_list':
                out.append('function list, %d slots%s' % (v['count'], ', %d chars' % v['chars'] if v.get('chars') else ''))
            else:
                out.append('<span class="muted">unspecified</span>')
                if it.get('manual'):
                    out.append('<br><small class="muted">%s</small>' % esc(it['manual']))
            if v.get('other_values') == 'raw':
                out.append('<br><small class="muted">other codes: raw number</small>')
        if it.get('kind', 'value') != 'value':
            out.append('%s<span class="kind">%s</span>' % ('<br>' if v else '', esc(it['kind'])))
        if it.get('channel_keys'):
            out.append(' <small class="muted">channel %s</small>' % esc(', '.join(it['channel_keys'])))
        return ''.join(out)

    def menu_storage(self, slug, it, page):
        st = it.get('storage') or {}
        refs = set(self.m.menu_refs.get((slug, it['key']), []))
        parts = []
        im = st.get('image')
        if im:
            lines = ['<b>image</b> %s' % esc(im['encoding'])]
            tr = im.get('transform')
            if tr:
                t = []
                if tr.get('remap'):
                    t.append('remap ' + ', '.join('%s&rarr;%s' % (esc(a), esc(b)) for a, b in sorted(tr['remap'].items(), key=lambda kv: int(kv[0]))))
                if 'mul' in tr:
                    t.append('&times;%s' % self.num(tr['mul']))
                if 'add' in tr:
                    t.append('%s%s' % ('+' if tr['add'] >= 0 else '&minus;', self.num(abs(tr['add']))))
                lines.append('<small class="muted">value =</small> %s%s' % (' '.join(t), (' ' + evidence_badge(tr)) if tr.get('evidence') else ''))
            lines += self.menu_cells(slug, im, page, refs)
            parts.append('<br>'.join(lines) + ' ' + evidence_badge(im))
        rt = st.get('rt_copy')
        if rt:
            parts.append('<b>RT copy</b><br>' + '<br>'.join(self.menu_cells(slug, rt, page, set())) + ' ' + evidence_badge(rt))
        left = sorted(refs)
        if left:
            parts.append('<small class="muted">fields:</small> ' + self.field_links(left, page))
        return '<hr class="sep">'.join(parts)

    def field_links(self, keys, page):
        return ', '.join('<a href="%s">%s</a>' % (esc(link_to(page, self.m.page_of('field', k), 'field-' + k)), esc(k)) for k in keys)

    def menu_cells(self, slug, st, page, refs):
        out = []
        base = st.get('base')
        for c in st['cells']:
            off = hx(c['offset'], 4)
            s = '<code title="offset %d">%s%s</code>+%d' % (c['offset'], (esc(base) + ' ') if base else '', off, c['size'])
            if c.get('mask'):
                s += ' &amp;<code>%s</code>' % esc(c['mask'])
            if c.get('encoding'):
                s += ' %s' % esc(c['encoding'])
            if c.get('padding'):
                s += ' pad %s' % esc(c['padding'])
            if c.get('field') and c['field'] in self.m.field_record_format:
                s += ' &rarr; ' + self.field_links([c['field']], page)
                refs.discard(c['field'])
            out.append(s)
        return out

    def field_menu_links(self, f, page):
        keys = self.m.field_menu_keys(f)
        if not keys:
            return ''
        parts = []
        for k in keys:
            slug = self.m.field_menu_radio(f, k)
            if slug:
                parts.append('<a href="%s">%s</a>' % (esc(link_to(page, 'menu/%s.html' % slug, 'menu-%s-%s' % (slug, k))), esc(k)))
            else:
                parts.append(esc(k))
        return '<br><small class="muted">menu %s</small>' % ', '.join(parts)


    # -- relationships and document keys
    def doc_key_index(self):
        """doc_key -> {'fields': {radio slug: [field keys]}, 'menu': [(slug, item key)]}."""
        m = self.m
        idx = {}
        for f in m.fields:
            if f.get('doc_key'):
                fmt = m.format_by_key.get(m.field_record_format.get(f['key']))
                slug = radio_slug(fmt['radio']) if fmt else '?'
                idx.setdefault(f['doc_key'], {'fields': {}, 'menu': []})['fields'].setdefault(slug, []).append(f['key'])
        for (slug, key), it in sorted(m.menu_items.items()):
            if it.get('doc_key'):
                idx.setdefault(it['doc_key'], {'fields': {}, 'menu': []})['menu'].append((slug, key))
        return idx

    def relationship_mermaid(self):
        m = self.m
        embedded = {f['embeds'] for f in m.formats if f.get('embeds')}
        lines = ['flowchart LR']
        for slug in sorted(m.protocols):
            radio = m.protocols[slug]['radio']
            lines.append('  subgraph %s["%s"]' % (slug, radio))
            lines.append('    radio_%s(("%s radio"))' % (slug, radio))
            lines.append('    doc_%s["radio document (JSON)"]' % slug)
            for f in m.formats:
                if radio_slug(f['radio']) == slug:
                    lines.append('    %s["%s<br/>%s"]' % (f['key'], f['key'], f['name'].replace('"', "'")))
            lines.append('  end')
        for f in m.formats:
            slug = radio_slug(f['radio'])
            if f['key'] in embedded and not f.get('embeds'):
                lines.append('  radio_%s <-->|"protocol: block read / write"| %s' % (slug, f['key']))
                lines.append('  %s <-->|"export / import"| doc_%s' % (f['key'], slug))
            if f.get('embeds'):
                lines.append('  %s -->|"embeds / assembled from"| %s' % (f['key'], f['embeds']))
            if f['key'].endswith('_body') and f['key'][:-5] in m.format_by_key:
                lines.append('  %s -->|"decoded body"| %s' % (f['key'][:-5], f['key']))
            if f['key'] == 'cat_block_frame':
                lines.append('  radio_%s -.->|"serial frames"| %s' % (slug, f['key']))
        slugs = sorted(m.protocols)
        if len(slugs) == 2:
            lines.append('  doc_%s <-->|"cross rules (conversion)"| doc_%s' % (slugs[0], slugs[1]))
        return '\n'.join(lines)

    def tables_section(self, page):
        """The lists of each radio document that an edit can add to, delete from or change: the tables of fields.json."""
        m = self.m
        radios = {radio_slug(f['radio']): f['radio'] for f in m.formats}
        by_radio = {}
        for t in m.fields_doc.get('tables', []):
            by_radio.setdefault(t['key'].split('.')[0], []).append(t)
        out = ['<h2 id="tables">Edit tables</h2><p class="muted">The lists of the radio document whose entries an edit can add, delete or change '
               '(<code>tables</code> of <code>fields.json</code>). <code>min_live</code> is the size of a fixed-size list: a delete is refused.</p>']
        for slug in sorted(by_radio):
            rows = []
            for t in by_radio[slug]:
                rec = t['record']
                link = ('<a href="%s">%s</a>' % (esc(link_to(page, m.page_of('record', rec), 'record-' + rec)), esc(rec))) if rec in m.record_format else esc(rec)
                rows.append('<tr id="%s"><td><code>%s</code></td><td><code>%s</code></td><td>%s</td><td>%s</td><td>%s</td><td>%s</td></tr>'
                            % (esc(anchor_id('table-', t['key'])), esc(t['key']), esc(t['path']), link, esc(t['identity']),
                               esc(str(t['min_live'])) if 'min_live' in t else '&ndash;', evidence_badge(t)))
            out.append('<h3>%s</h3><div class="tw"><table><thead><tr><th>Key</th><th>Path</th><th>Record</th><th>Identity</th><th>min_live</th><th>Evidence</th></tr></thead>'
                       '<tbody>%s</tbody></table></div>' % (esc(radios.get(slug, slug)), ''.join(rows)))
        return ''.join(out)

    def relationships_page(self):
        m = self.m
        page = 'relationships.html'
        idx = self.doc_key_index()
        nav = ['<nav class="nav"><h4>This page</h4><a href="#map">File, image, document, radio</a><a href="#formats">Formats</a>'
               '<a href="#tables">Edit tables</a><a href="#cross">Cross-radio rules</a><a href="#shared">Shared fields</a><a href="#doc-keys">Document keys</a></nav>']
        body = ['<h1>Relationships</h1><p class="lead">How a file, a radio image, the radio document and the radio relate, and which fields the two radios share. '
                'Generated from <code>fields.json</code> (<code>embeds</code>, <code>doc_key</code>), the protocol files and the cross rules of '
                '<code>normalisation.json</code>.</p>',
                '<h2 id="map">File &harr; image &harr; document &harr; radio</h2>',
                '<details class="mm" open><summary>Diagram (Mermaid flowchart)%s</summary><pre class="mermaid">%s</pre></details>'
                % ('' if self.mermaid else ' <small class="muted">– rendered when built with --mermaid (just docs)</small>', esc(self.relationship_mermaid()))]
        rows = []
        for f in m.formats:
            slug = radio_slug(f['radio'])
            rows.append('<tr><td><a href="formats/%s.html">%s</a><br><code>%s</code></td><td>%s</td><td>%s</td><td>%s</td></tr>'
                        % (esc(f['key']), esc(f['name']), esc(f['key']), esc(f['radio']),
                           ('<a href="formats/%s.html">%s</a>' % (esc(f['embeds']), esc(f['embeds']))) if f.get('embeds') else '&ndash;',
                           ('<a href="protocol/%s.html">%s protocol</a>' % (esc(slug), esc(f['radio']))) if slug in m.protocols else ''))
        body.append('<h2 id="formats">Formats</h2><div class="tw"><table><thead><tr><th>Format</th><th>Radio</th><th>Contains or is built from</th><th>Protocol</th></tr></thead>'
                    '<tbody>%s</tbody></table></div>' % ''.join(rows))
        body.append(self.tables_section(page))
        crow = []
        for r in (m.norm or {}).get('rules', []):
            if r['key'].startswith('cross_'):
                crow.append('<tr><td><a href="normalisation.html#rule-%s">%s</a></td><td>%s</td><td>%s</td><td>%s</td></tr>'
                            % (esc(r['key']), esc(r['key']), code(r['rule']), evidence_badge(r), esc(short(r.get('doc', ''), 160))))
        body.append('<h2 id="cross">Cross-radio rules</h2><p class="muted">FTX-1 &harr; FT-3185 conversion; the rule data is on the '
                    '<a href="normalisation.html">conversion rules</a> page.</p><div class="tw"><table><thead><tr><th>Rule</th><th>Kind</th><th>Evidence</th><th>Summary</th></tr></thead>'
                    '<tbody>%s</tbody></table></div>' % ''.join(crow))
        shared = [k for k, v in sorted(idx.items()) if len(v['fields']) > 1]
        body.append('<h2 id="shared">Shared fields <small>%d document keys in both radios</small></h2>'
                    '<p class="muted">A document key that fields of both radios carry: the same radio-document value stored in both formats.</p>' % len(shared))

        def flinks(keys):
            return ', '.join('<a href="%s">%s</a>' % (esc(link_to(page, m.page_of('field', k), 'field-' + k)), esc(k)) for k in keys)

        def key_row(k):
            v = idx[k]
            cols = ''.join('<td>%s</td>' % flinks(v['fields'].get(sl, [])) for sl in sorted(m.protocols))
            mn = ', '.join('<a href="menu/%s.html#menu-%s-%s">%s</a>' % (esc(sl), esc(sl), esc(ik), esc(ik)) for sl, ik in v['menu'])
            return '<tr id="%s"><td><code>%s</code></td>%s<td>%s</td></tr>' % (esc(anchor_id('dk-', k)), esc(k), cols, mn)
        head = '<thead><tr><th>Document key</th>%s<th>Menu items</th></tr></thead>' % ''.join('<th>%s fields</th>' % esc(m.protocols[sl]['radio']) for sl in sorted(m.protocols))
        body.append('<details class="grp" open><summary><b>Shared</b> <small>%d keys</small></summary><div class="tw"><table class="dk">%s<tbody>%s</tbody></table></div></details>'
                    % (len(shared), head, ''.join(key_row(k) for k in shared)))
        sset = set(shared)
        rest = [k for k in sorted(idx) if k not in sset]
        body.append('<h2 id="doc-keys">Document keys <small>%d, every key has an anchor</small></h2>'
                    '<p class="muted">The keys of the radio document (<code>spec/schema/radio.schema.json</code>) with the fields and menu items that store or edit them; '
                    'the shared keys are listed above.</p>'
                    '<details class="grp"><summary><b>Other keys</b> <small>%d keys</small></summary><div class="tw"><table class="dk">%s<tbody>%s</tbody></table></div></details>'
                    % (len(idx), len(rest), head, ''.join(key_row(k) for k in rest)))
        self.write(page, self.page(page, 'Relationships', ''.join(body), nav=''.join(nav)))

    # -- JSON Schemas
    OUTPUT_SCHEMAS = ('detect', 'check_report', 'diff', 'dump', 'info', 'build_result', 'convert', 'mcp_results', 'machine_results')

    def schemas_page(self):
        """Every JSON Schema of spec/schema/: first those of the JSON the commands and bindings emit, then those of
        the dictionaries and documents, each with its named definitions."""
        page = 'schemas.html'
        loaded = {}
        for p in sorted((SPEC / 'schema').glob('*.schema.json')):
            loaded[p.name[:-len('.schema.json')]] = json.loads(p.read_text(encoding='utf-8'))
        groups = [('outputs', 'Output schemas', 'The JSON that <code>jayt</code> and the bindings emit. Where the command line and the bindings '
                   'differ, the schema has one named definition for each.', [k for k in self.OUTPUT_SCHEMAS if k in loaded]),
                  ('documents', 'Document and dictionary schemas', 'The shapes of the radio document, the dictionaries and the conformance data.',
                   [k for k in sorted(loaded) if k not in self.OUTPUT_SCHEMAS])]
        nav = ['<nav class="nav"><h4>Schemas</h4>']
        body = ['<h1>JSON Schemas</h1>',
                '<p class="lead">The files of <code>spec/schema/</code> (JSON Schema draft 2020-12). The types of the JavaScript package are generated from them.</p>']
        for gid, title, intro, keys in groups:
            nav.append('<a href="#%s">%s</a>' % (gid, esc(title)))
            body.append('<h2 id="%s">%s</h2><p>%s</p>' % (gid, esc(title), intro))
            for k in keys:
                s = loaded[k]
                nav.append('<a class="sub" href="#schema-%s">%s</a>' % (esc(k), esc(k)))
                body.append('<h3 id="schema-%s"><code>%s.schema.json</code></h3>' % (esc(k), esc(k)))
                body.append('<p><b>%s</b></p>' % esc(s.get('title', '')))
                if s.get('description'):
                    body.append('<p>%s</p>' % esc(s['description']))
                defs = sorted(s.get('$defs', {}))
                if defs:
                    body.append('<p>Definitions: %s</p>' % ', '.join('<code>%s</code>' % esc(d) for d in defs))
        nav.append('</nav>')
        self.write(page, self.page(page, 'JSON Schemas', ''.join(body), nav=''.join(nav)))

    # -- search index
    def search_index(self):
        """Compact index for the client-side search: [label, kind, href relative to the site root, extra words]."""
        m = self.m
        ix = []

        def add(label, kind, href, extra=''):
            ix.append([label, kind, href, short(extra, 90) if extra else ''])
        add('Overview', 'page', 'index.html')
        add('Relationships', 'page', 'relationships.html', 'file image document radio shared fields cross')
        add('Enums', 'page', 'enums.html')
        add('JSON Schemas', 'page', 'schemas.html', 'detect check diff dump info build output schema')
        if m.norm:
            add('Conversion rules', 'page', 'normalisation.html')
        if m.check:
            add('Check codes', 'page', 'check.html')
        for f in m.formats:
            add(f['name'], 'format', 'formats/%s.html' % f['key'], f['key'])
        for r in m.regions:
            add(r['key'], 'region', '%s#region-%s' % (m.page_of('region', r['key']), r['key']), r['name'] + ' ' + r.get('vendor_name', ''))
        for k, r in sorted(m.records.items()):
            add(k, 'record', '%s#record-%s' % (m.page_of('record', k), k), r['name'])
        for f in m.fields:
            add(f['key'], 'field', '%s#field-%s' % (m.page_of('field', f['key']), f['key']),
                ' '.join(x for x in (f.get('doc_key'), f.get('doc')) if x))
        for e in m.enums:
            add(e['key'], 'enum', 'enums.html#enum-%s' % e['key'], e['name'])
            for v in e['values']:
                add('%s = %s' % (e['key'], v['name']), 'enum value', 'enums.html#enum-%s-%d' % (e['key'], v['value']), str(v['value']))
        for (slug, key), it in sorted(m.menu_items.items()):
            add(('EX ' + key) if (slug == 'ftx1' and 'command' not in it) else key, 'menu', 'menu/%s.html#menu-%s-%s' % (slug, slug, key),
                ' '.join(x for x in (it.get('name'), it.get('doc_key')) if x))
        for k in sorted(self.doc_key_index()):
            add(k, 'document key', 'relationships.html#' + anchor_id('dk-', k))
        for slug, d in sorted(m.protocols.items()):
            pg = 'protocol/%s.html' % slug
            for sec in ('read_allowlist', 'write_set', 'deny'):
                for e in d[sec]:
                    add(e['id'], 'protocol ' + sec.replace('_', ' '), '%s#%s' % (pg, e['id']), e.get('label', ''))
        for c in (m.check or {}).get('codes', []):
            add(c['key'], 'check code', 'check.html#code-%s' % c['key'], c['summary'])
        for r in (m.check or {}).get('rules', []):
            add(r['key'], 'check rule', 'check.html#rule-%s' % r['key'])
        for r in (m.norm or {}).get('rules', []):
            add(r['key'], 'conversion rule', 'normalisation.html#rule-%s' % r['key'])
        return ix

    def write(self, rel, text):
        p = self.out / rel
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_bytes(text.encode('utf-8'))

    def build(self):
        (self.out / 'assets').mkdir(parents=True, exist_ok=True)
        self.write('assets/style.css', CSS)
        self.write('assets/site.js', JS)
        self.mermaid = mermaid_available(self.out, self.mermaid_src)
        self.index()
        self.enums_page()
        self.schemas_page()
        if self.m.norm:
            self.normalisation_page()
        if self.m.check:
            self.check_page()
        for f in self.m.formats:
            self.format_page(f)
        for slug in sorted(self.m.menus):
            self.menu_page(slug)
        ProtocolDocs(self).build()
        self.relationships_page()
        self.write('assets/search-index.js', 'window.JAYT_INDEX=' + json.dumps(self.search_index(), ensure_ascii=False, separators=(',', ':')) + ';\n')


# ---------------------------------------------------------------------------------------------- protocols

def anchor_id(prefix, s):
    return prefix + re.sub(r'[^A-Za-z0-9_.-]', '_', str(s))


def hex_range(start, end):
    """`[start, end)` as an inclusive hex range with its byte count."""
    if end - start == 1:
        return '%s <small class="muted">(1 byte)</small>' % hx(start)
    return '%s&ndash;%s <small class="muted">(%s bytes)</small>' % (hx(start), hx(end - 1), format(end - start, ','))


def key_list(keys, label='keys'):
    """The keys themselves when few; a count and a <details> with all of them otherwise."""
    codes = ' '.join(code(k) for k in keys)
    if len(keys) <= 4:
        return codes
    return '%d %s <details class="keys"><summary>list</summary>%s</details>' % (len(keys), label, codes)


def val_html(v):
    """Generic rendering of a JSON value of a descriptive section."""
    if v is None:
        return ''
    if isinstance(v, bool):
        return '<b>%s</b>' % ('true' if v else 'false')
    if isinstance(v, (int, float, str)):
        return esc(v)
    if isinstance(v, list):
        if all(not isinstance(x, (dict, list)) for x in v):
            return ', '.join(val_html(x) for x in v)
        return '<ul>%s</ul>' % ''.join('<li>%s</li>' % val_html(x) for x in v)
    if isinstance(v, dict):
        return '<table class="kv">%s</table>' % ''.join('<tr><th>%s</th><td>%s</td></tr>' % (esc(k), val_html(x)) for k, x in v.items())
    return esc(v)


def mm_text(s, n=90):
    """Text safe inside a Mermaid sequenceDiagram line (`;` and `#` are special there)."""
    s = re.sub(r'[#;]', lambda m: '#%d;' % ord(m.group()), ' '.join(str(s).split()))
    return s if len(s) <= n else s[:n - 1] + '…'


KSY_SIZES = {'u1': 1, 's1': 1, 'u2': 2, 's2': 2, 'u4': 4, 's4': 4, 'u8': 8, 's8': 8, 'f4': 4, 'f8': 8}


def _ksy_type_size(types, name, depth=0):
    """Fixed byte size of a ksy type, or None when it depends on content."""
    if depth > 8 or name not in types:
        return None
    total = 0
    for it in types[name].get('seq', []):
        n = _ksy_item_size(types, it, depth)
        if n is None:
            return None
        total += n
    return total


def _ksy_item_size(types, it, depth=0):
    if it.get('repeat') or it.get('if'):
        return None
    if 'contents' in it:
        c = it['contents']
        return len(c) if isinstance(c, (list, str)) else None
    t = it.get('type')
    if isinstance(t, str):
        base = re.sub(r'(be|le)$', '', t)
        if t in KSY_SIZES or base in KSY_SIZES:
            return KSY_SIZES.get(t, KSY_SIZES.get(base))
        t = re.sub(r'\(.*\)$', '', t)
        if t in types:
            return _ksy_type_size(types, t, depth + 1)
        return None
    if isinstance(it.get('size'), int):
        return it['size']
    return None


def ksy_layout(ref):
    """Leading fixed-size items of a `stem::type` ksy reference as ([(id, bytes)], variable_tail).
    None when the .ksy is missing or unreadable or yaml is unavailable (a fallback; fields.json comes first)."""
    stem, _, tname = ref.partition('::')
    p = SPEC / 'ksy' / (stem + '.ksy')
    try:
        import yaml
        doc = yaml.safe_load(p.read_text(encoding='utf-8'))
        types = doc.get('types') or {}
        seq = (doc if tname in ('', stem) else types.get(tname) or {}).get('seq')
    except Exception:  # missing file, no yaml, bad yaml: the caller prints a note
        return None
    if seq is None:
        return None
    items, tail = [], False
    for it in seq:
        n = _ksy_item_size(types, it)
        if n is None:
            tail = True
            break
        items.append((str(it.get('id', '?')), n))
    return items, tail


def mermaid_packet_items(items):
    lines, pos = ['packet-beta'], 0
    for name, n in items:
        if n < 1:
            continue
        lines.append('%d-%d: "%s"' % (pos * 8, (pos + n) * 8 - 1, name.replace('"', "'")))
        pos += n
    return '\n'.join(lines)


STEP_KINDS = ('send', 'expect', 'wait', 'loop', 'note')
STEP_NOTE_KEYS = (('timeout_ms', 'timeout %s ms'), ('timeout', 'timeout %s'), ('delay_ms', 'delay %s ms'), ('timing', '%s'),
                  ('retry', 'retry: %s'), ('on_error', 'on error: %s'), ('error', 'error: %s'))


def step_kind(st):
    k = st.get('kind') or st.get('op') or st.get('type')
    if isinstance(k, str):
        return k
    for k in STEP_KINDS + ('sleep',):
        if k in st:
            return k
    return 'note'


def step_text(st, kind):
    v = st.get(kind)
    if isinstance(v, dict):
        st, v = v, None
    if isinstance(v, (str, int, float)) and not isinstance(v, bool):
        return str(v)
    for k in ('frame', 'command', 'label', 'name', 'text', 'what', 'summary'):
        if isinstance(st.get(k), str):
            return st[k]
    return ''


def step_notes(st):
    out = []
    for k, fmt in STEP_NOTE_KEYS:
        if st.get(k) not in (None, '', False):
            v = st[k]
            out.append(fmt % (json.dumps(v, ensure_ascii=False) if isinstance(v, (dict, list)) else v))
    return out


def sequence_mermaid(seq):
    """Mermaid sequenceDiagram of a sequence: send = host to radio, expect = radio to host, wait and timing as notes, loops as loop blocks."""
    lines = ['sequenceDiagram', '    participant host as Host', '    participant radio as Radio']

    def walk(steps, ind):
        pad = '    ' * ind
        for st in steps:
            if not isinstance(st, dict):
                lines.append('%sNote over host,radio: %s' % (pad, mm_text(st)))
                continue
            kind = step_kind(st)
            text = step_text(st, kind)
            notes = step_notes(st)
            if kind == 'send':
                lines.append('%shost->>radio: %s' % (pad, mm_text(text or 'send')))
            elif kind == 'expect':
                lines.append('%sradio-->>host: %s' % (pad, mm_text(text or 'answer')))
            elif kind in ('wait', 'sleep'):
                lines.append('%sNote over host,radio: wait %s' % (pad, mm_text(text or (notes.pop(0) if notes else ''))))
            elif kind == 'loop':
                label = st.get('repeat') or st.get('count') or st.get('until') or st.get('label') or text or 'repeat'
                lines.append('%sloop %s' % (pad, mm_text(label)))
                walk(st.get('steps') or [], ind + 1)
                lines.append('%send' % pad)
            else:
                lines.append('%sNote over host,radio: %s' % (pad, mm_text(text or st.get('doc', '') or kind)))
            for n in notes if kind != 'loop' else []:
                lines.append('%sNote right of radio: %s' % (pad, mm_text(n)))

    walk(seq.get('steps') or [], 1)
    return '\n'.join(lines)


class ProtocolDocs:
    """One page per spec/dictionary/protocol_<radio>.json: the safety lists first, then the protocol description.

    The descriptive sections (link, frames, commands, address_map, sequences) are rendered when present and skipped with a
    note when absent; their entries are rendered tolerantly (unknown keys appear in the tables), so the page works before and
    after those sections are filled."""

    def __init__(self, site):
        self.site = site
        self.m = site.m

    def mm_block(self, src, title):
        return ('<details class="mm" open><summary>%s%s</summary><pre class="mermaid">%s</pre></details>'
                % (title, '' if self.site.mermaid else ' <small class="muted">– rendered when built with --mermaid (just docs)</small>', esc(src)))

    # -- safety lists
    @staticmethod
    def optin_link(key):
        return '<a href="#%s">%s</a>' % (esc(anchor_id('optin-', key)), esc(key))

    def match_html(self, mt):
        k = mt['kind']
        if k == 'literal':
            return '<b>literal</b> %s' % ' '.join(code(f) for f in mt['frames'])
        if k == 'literal_hex':
            return '<b>bytes</b> %s' % ' '.join(code(f) for f in mt['frames'])
        if k == 'regex':
            return '<b>regex</b> %s' % code(mt['pattern'])
        if k == 'ex_read':
            return '<b>EX read</b> %s' % key_list(mt['keys'])
        if k == 'ex_set':
            s = '<b>EX set</b> %s<br><small class="muted">values: %s</small>' % (key_list(mt['keys']), esc(mt['value_rule']))
            for g in mt.get('gated_keys') or []:
                s += '<br><small>needs opt-in %s: %s</small>' % (self.optin_link(g['opt_in']), key_list(g['keys']))
            return s
        if k == 'block_read':
            return ('<b>block read</b> %s, frame %d bytes, length %d&ndash;%d, address + length &le; %s'
                    % (code(mt['command']), mt['frame_size'], mt['min_len'], mt['max_len'], hx(mt['end_limit'])))
        if k == 'block_write':
            rows = ''.join('<li>%s %s%s</li>' % (esc(r['name']), hex_range(r['start'], r['end']),
                                                  (' &middot; opt-in ' + self.optin_link(r['opt_in'])) if r.get('opt_in') else '')
                           for r in mt['regions'])
            return ('<b>block write</b> %s, frame padded to %d bytes, length %d&ndash;%d, block wholly inside one region:<ul>%s</ul>'
                    % (code(mt['command']), mt['frame_size'], mt['min_len'], mt['max_len'], rows))
        if k == 'set_forms':
            return '<b>set forms</b><ul>%s</ul>' % ''.join('<li>%s %s</li>' % (code(f['command']), code(f['pattern'])) for f in mt['forms'])
        if k == 'clone_data':
            rows = ''.join('<li>%s %s</li>' % (esc(r['name']), hex_range(r['start'], r['end'])) for r in mt['forbidden'])
            return ('<b>clone data</b> up to %d bytes, image %s bytes, %s<br><small class="muted">never touching:</small><ul>%s</ul>'
                    % (mt['max_len'], format(mt['image_size'], ','), 'carrying the target image bytes' if mt['equals_target'] else 'any bytes', rows))
        return '<pre>%s</pre>' % esc(json.dumps(mt, ensure_ascii=False))

    def entry_table(self, doc, sec, title, anchor):
        rows = []
        for e in doc[sec]:
            optin = self.optin_link(e['opt_in']) if e.get('opt_in') else '<span class="muted">always</span>'
            rows.append('<tr id="%s"><td><b>%s</b></td><td>%s</td><td>%s</td><td>%s</td><td>%s</td><td>%s</td><td>%s</td></tr>'
                        % (esc(e['id']), esc(e['id']), esc(e['label']), self.match_html(e['match']), optin,
                           esc(e['approved']), evidence_badge(e), esc(e.get('doc', ''))))
        return ('<h3 id="%s">%s <small>%d entries</small></h3><div class="tw"><table><thead><tr><th>Id</th><th>Label</th><th>Match</th><th>Opt-in</th>'
                '<th>Approved</th><th>Evidence</th><th>Doc</th></tr></thead><tbody>%s</tbody></table></div>' % (anchor, title, len(doc[sec]), ''.join(rows)))

    def deny_table(self, doc):
        rows = []
        for e in doc['deny']:
            exc = ', '.join('<a href="#%s">%s</a>' % (esc(x), esc(x)) for x in e.get('except') or []) or '<span class="muted">none</span>'
            rows.append('<tr id="%s"><td><b>%s</b></td><td>%s</td><td>%s</td><td>%s</td><td>%s</td><td>%s</td></tr>'
                        % (esc(e['id']), esc(e['id']), self.match_html(e['match']), esc(e['reason']), exc, esc(e['approved']), evidence_badge(e)))
        return ('<h3 id="deny">Deny list <small>%d entries</small></h3><p class="muted">Frames that are always refused; &ldquo;except&rdquo; names the '
                'write-set entries that admit a frame the pattern also matches.</p>'
                '<div class="tw"><table><thead><tr><th>Id</th><th>Match</th><th>Reason</th><th>Except</th><th>Approved</th><th>Evidence</th></tr></thead>'
                '<tbody>%s</tbody></table></div>' % (len(doc['deny']), ''.join(rows)))

    def optins_section(self, doc):
        used = {}
        for sec in ('read_allowlist', 'write_set'):
            for e in doc[sec]:
                mt = e['match']
                keys = [e.get('opt_in')] + [g['opt_in'] for g in mt.get('gated_keys') or []] + [r.get('opt_in') for r in mt.get('regions') or []]
                for k in keys:
                    if k:
                        used.setdefault(k, set()).add(e['id'])
        rows = []
        for o in doc.get('opt_ins') or []:
            u = ', '.join('<a href="#%s">%s</a>' % (esc(i), esc(i)) for i in sorted(used.get(o['key'], ())))
            rows.append('<tr id="%s"><td>%s</td><td>%s</td><td>%s</td><td>%s</td></tr>'
                        % (esc(anchor_id('optin-', o['key'])), code(o['key']), esc(o['doc']), u or '<span class="muted">none</span>', evidence_badge(o)))
        if not rows:
            return '<h3 id="opt-ins">Opt-ins</h3><p class="muted">None.</p>'
        return ('<h3 id="opt-ins">Opt-ins <small>%d</small></h3><p class="muted">An opt-in only enables an entry that is already listed; it never adds one.</p>'
                '<div class="tw"><table><thead><tr><th>Key</th><th>Doc</th><th>Enables</th><th>Evidence</th></tr></thead><tbody>%s</tbody></table></div>'
                % (len(rows), ''.join(rows)))

    def gates_section(self, doc):
        g = doc['gates']
        ident = ''.join('<tr><th>%s</th><td>%s</td></tr>' % (esc(k), val_html(v)) for k, v in g['identity'].items())
        ign = ''.join('<li>%s %s</li>' % (esc(r['name']), hex_range(r['start'], r['end'])) for r in g['read_back'].get('ignore') or [])
        return ('<h3 id="gates">Gates <small>every write passes all of them</small></h3><p>%s %s</p>'
                '<div class="tw"><table class="kv">'
                '<tr><th>dry run by default</th><td>%s</td></tr>'
                '<tr><th>live write needs</th><td>the explicit flag %s</td></tr>'
                '<tr><th>backup</th><td>directory the user names: %s; full read immediately before the write: %s</td></tr>'
                '<tr><th>identity</th><td><table class="kv">%s</table><small class="muted">a mismatch refuses the write before any write frame</small></td></tr>'
                '<tr><th>read-back</th><td>compare: %s%s</td></tr>'
                '<tr><th>approved</th><td>%s</td></tr></table></div>'
                % (evidence_badge(g), esc(g.get('doc', '')), val_html(g['dry_run_default']), code(g['live_opt_in']),
                   val_html(g['backup']['dir_outside_repository']), val_html(g['backup']['full_read_before_write']), ident,
                   esc(g['read_back']['compare']), ('<br>ignored:<ul>%s</ul>' % ign) if ign else '', esc(g['approved'])))

    # -- descriptive sections
    @staticmethod
    def absent(sec, fname):
        return '<p class="muted">Not yet described in the spec (<code>%s</code> has no <code>%s</code>).</p>' % (esc(fname), esc(sec))

    def link_section(self, doc, fname):
        if not doc.get('link'):
            return self.absent('link', fname)
        link = {k: v for k, v in doc['link'].items() if k not in ('evidence', 'source')}
        return '<p>%s</p>%s' % (evidence_badge(doc['link']), val_html(link))

    def frame_diagram(self, ref, page):
        """Packet diagram and field table for a ksy reference: from fields.json first, from the .ksy when fields.json has no such record."""
        m = self.m
        key = ref.replace('::', '.')
        rec = m.records.get(key)
        if rec is not None:
            fields = [f for f in m.fields_by_record.get(key, []) if not f.get('derived')]
            note = ''
            if rec.get('variable'):
                note = '<p class="muted">Content-dependent layout drawn at its canonical size (%d bytes); the .ksy is the layout authority.</p>' % rec['size']
            rows = ''.join('<tr><td class="num">%s</td><td class="num">%d</td><td><a href="%s">%s</a></td><td>%s</td><td>%s</td></tr>'
                           % (hx(f['offset'], 2), f['size'], esc(link_to(page, m.page_of('field', f['key']), 'field-' + f['key'])),
                              esc(field_label(f)), evidence_badge(f), esc(f.get('doc', ''))) for f in fields)
            return (note + self.mm_block(mermaid_packet(rec, fields), 'Packet diagram (Mermaid packet-beta)')
                    + '<div class="tw"><table><thead><tr><th>Offset</th><th>Size</th><th>Field</th><th>Evidence</th><th>Doc</th></tr></thead><tbody>%s</tbody></table></div>' % rows
                    + '<p class="muted">Record: <a href="%s">%s</a></p>' % (esc(link_to(page, m.page_of('record', key), 'record-' + key)), esc(key)))
        lay = ksy_layout(ref) if '::' in ref else None
        if lay and lay[0]:
            items, tail = lay
            return (self.mm_block(mermaid_packet_items(items), 'Packet diagram (Mermaid packet-beta)')
                    + ('<p class="muted">Drawn from <code>%s</code> up to the first content-dependent item; the rest of the frame is variable.</p>' if tail
                       else '<p class="muted">Drawn from <code>%s</code>.</p>') % esc(ref))
        return '<p class="muted">No byte layout available for <code>%s</code> (not in fields.json, .ksy missing, or content-dependent from the first byte).</p>' % esc(ref)

    def frames_section(self, doc, fname, page, nav):
        frames = doc.get('frames')
        if not frames:
            return self.absent('frames', fname)
        out, seen = [], set()
        for i, f in enumerate(frames):
            ref = f.get('ksy') or f.get('ref') or f.get('record') or ''
            key = f.get('key') or f.get('id') or ref or 'frame%d' % (i + 1)
            aid = anchor_id('frame-', key)
            while aid in seen:
                aid += '_'
            seen.add(aid)
            nav.append('<a class="sub" href="#%s">%s</a>' % (esc(aid), esc(key)))
            meta = ['%s %s' % (esc(k.replace('_', ' ')), code(f[k])) for k in ('direction', 'first_byte_hex') if f.get(k)]
            extra = {k: v for k, v in f.items() if k not in ('key', 'id', 'name', 'ksy', 'ref', 'record', 'direction', 'first_byte_hex', 'doc', 'evidence', 'source')}
            out.append('<section class="frame"><h3 id="%s">%s <small>%s</small></h3><p>%s %s</p><p>%s</p>%s%s</section>'
                       % (esc(aid), esc(f.get('name') or key), code(ref) if ref else '', evidence_badge(f),
                          '<span class="muted">%s</span>' % ' &middot; '.join(meta) if meta else '', esc(f.get('doc', '')),
                          val_html(extra) if extra else '', self.frame_diagram(ref, page) if ref else ''))
        return ''.join(out)

    @staticmethod
    def generic_table(rows, idkeys, prefix, hexkeys=('start', 'end', 'offset', 'address')):
        skip = set(idkeys) | {'doc', 'evidence', 'source', 'documented'}
        cols = []
        for r in rows:
            for k in r:
                if k not in skip and k not in cols:
                    cols.append(k)
        has_doc = any('documented' in r for r in rows)
        head = '<th>%s</th>%s%s<th>Evidence</th><th>Doc</th>' % (esc(idkeys[0]), '<th>Documented</th>' if has_doc else '', ''.join('<th>%s</th>' % esc(c) for c in cols))
        body, seen = [], set()
        for i, r in enumerate(rows):
            ident = next((r[k] for k in idkeys if r.get(k) not in (None, '')), '#%d' % (i + 1))
            aid = anchor_id(prefix, ident)
            while aid in seen:
                aid += '_'
            seen.add(aid)
            cells = []
            for c in cols:
                v = r.get(c)
                if c in hexkeys and isinstance(v, int) and not isinstance(v, bool):
                    cells.append('<td class="num">%s <small class="muted">%d</small></td>' % (hx(v), v))
                else:
                    cells.append('<td>%s</td>' % val_html(v))
            doc_cell = ('<td>%s</td>' % ('<b>yes</b>' if r.get('documented') else '<b>no</b> <small class="muted">undocumented</small>')) if has_doc else ''
            body.append('<tr id="%s"><td>%s</td>%s%s<td>%s</td><td>%s</td></tr>' % (esc(aid), code(ident), doc_cell, ''.join(cells), evidence_badge(r), esc(r.get('doc', ''))))
        return '<div class="tw"><table><thead><tr>%s</tr></thead><tbody>%s</tbody></table></div>' % (head, ''.join(body))

    def commands_section(self, doc, fname):
        cmds = doc.get('commands')
        if not cmds:
            return self.absent('commands', fname)
        n = sum(1 for c in cmds if not c.get('documented', True))
        return ('<p class="muted">%d commands: %d documented, %d undocumented (known from the vendor program or a capture only).</p>%s'
                % (len(cmds), len(cmds) - n, n, self.generic_table(cmds, ('command', 'key', 'id', 'name'), 'cmd-')))

    def address_section(self, doc, fname):
        am = doc.get('address_map')
        if not am:
            return self.absent('address_map', fname)
        return '<p class="muted">Offsets are image offsets, in hex and decimal.</p>' + self.generic_table(am, ('name', 'key', 'id'), 'addr-')

    def steps_list(self, steps):
        def li(st):
            if not isinstance(st, dict):
                return '<li>%s</li>' % esc(st)
            kind = step_kind(st)
            text = step_text(st, kind)
            notes = step_notes(st)
            s = '<li><span class="kind k-structure-bg">%s</span> %s%s%s' % (
                esc(kind), code(text) if text else '', (' <small class="muted">%s</small>' % esc('; '.join(notes))) if notes else '',
                (' ' + evidence_badge(st)) if st.get('evidence') else '')
            if st.get('doc'):
                s += '<br><small>%s</small>' % esc(st['doc'])
            if kind == 'loop' and st.get('steps'):
                s += '<ol>%s</ol>' % ''.join(li(x) for x in st['steps'])
            return s + '</li>'
        return '<details class="mm"><summary>Steps</summary><ol>%s</ol></details>' % ''.join(li(x) for x in steps)

    def sequences_section(self, doc, fname, nav):
        seqs = doc.get('sequences')
        if not seqs:
            return self.absent('sequences', fname)
        out, seen = [], set()
        for i, s in enumerate(seqs):
            key = s.get('key') or s.get('id') or s.get('name') or 'sequence%d' % (i + 1)
            aid = anchor_id('seq-', key)
            while aid in seen:
                aid += '_'
            seen.add(aid)
            nav.append('<a class="sub" href="#%s">%s</a>' % (esc(aid), esc(key)))
            steps = s.get('steps') or []
            extra = {k: v for k, v in s.items() if k not in ('key', 'id', 'name', 'doc', 'steps', 'evidence', 'source')}
            out.append('<section class="sequence"><h3 id="%s">%s <small>%s</small></h3><p>%s</p><p>%s</p>%s%s%s</section>'
                       % (esc(aid), esc(s.get('name') or key), code(key), evidence_badge(s), esc(s.get('doc', '')),
                          val_html(extra) if extra else '',
                          self.mm_block(sequence_mermaid(s), 'Sequence diagram (Mermaid sequenceDiagram)') if steps else '<p class="muted">No steps.</p>',
                          self.steps_list(steps) if steps else ''))
        return ''.join(out)

    # -- the page
    SECTIONS = [('safety', 'Safety lists', 0), ('read-allowlist', 'Read allowlist', 1), ('write-set', 'Write set', 1), ('deny', 'Deny list', 1),
                ('opt-ins', 'Opt-ins', 1), ('gates', 'Gates', 1), ('link', 'Link', 0), ('frames', 'Frames', 0), ('commands', 'Commands', 0),
                ('address-map', 'Address map', 0), ('sequences', 'Sequences', 0)]

    def page_for(self, slug):
        doc = self.m.protocols[slug]
        path = 'protocol/%s.html' % slug
        fname = 'protocol_%s.json' % slug
        frame_nav, seq_nav = [], []
        body = ['<h1>%s protocol</h1><p class="lead">Generated from <code>spec/dictionary/%s</code>. The safety lists come first: they are the only '
                'frames this tool may send, approved by the owner; no flag, configuration, client or environment variable widens them. '
                'Ranges are image offsets in hex, end inclusive.</p>' % (esc(doc['radio']), esc(fname)),
                '<h2 id="safety">Safety lists</h2>',
                self.entry_table(doc, 'read_allowlist', 'Read allowlist', 'read-allowlist'),
                self.entry_table(doc, 'write_set', 'Write set', 'write-set'),
                self.deny_table(doc), self.optins_section(doc), self.gates_section(doc),
                '<h2 id="link">Link</h2>', self.link_section(doc, fname),
                '<h2 id="frames">Frames</h2>', self.frames_section(doc, fname, path, frame_nav),
                '<h2 id="commands">Commands</h2>', self.commands_section(doc, fname),
                '<h2 id="address-map">Address map</h2>', self.address_section(doc, fname),
                '<h2 id="sequences">Sequences</h2>', self.sequences_section(doc, fname, seq_nav)]
        nav = ['<nav class="nav"><h4>%s protocol</h4>' % esc(doc['radio'])]
        for a, t, lvl in self.SECTIONS:
            nav.append('<a%s href="#%s">%s</a>' % (' class="sub"' if lvl else '', a, t))
            nav += frame_nav if a == 'frames' else seq_nav if a == 'sequences' else []
        nav.append('</nav>')
        self.site.write(path, self.site.page(path, '%s protocol' % doc['radio'], ''.join(body), nav=''.join(nav)))

    def build(self):
        for slug in sorted(self.m.protocols):
            self.page_for(slug)

    @classmethod
    def needed_anchors(cls, doc):
        ids = [a for a, _, _ in cls.SECTIONS]
        ids += [e['id'] for sec in ('read_allowlist', 'write_set', 'deny') for e in doc[sec]]
        ids += [anchor_id('optin-', o['key']) for o in doc.get('opt_ins') or []]
        return ids


# ---------------------------------------------------------------------------------------------- assets

CSS = """\
:root{--bg:#fafbfc;--fg:#1b2330;--muted:#5d6878;--line:#d6dbe3;--panel:#f0f3f7;--accent:#1d5fd1;
--ev-c:#1a7f43;--ev-e:#a86a00;--ev-q:#6b7280;
--c-structure:#a8c4f5;--c-decoded:#9bd8c6;--c-unused:#c4c9d2;--c-zero:#eceef2;--c-unknown:#e6ddcc;--hatch:#b3a78f;--svgtext:#1b2330;--stroke:#fafbfc}
@media (prefers-color-scheme:dark){:root:not([data-theme=light]){--bg:#14181f;--fg:#e4e9f0;--muted:#98a3b3;--line:#2c3441;--panel:#1c222b;--accent:#7aa7ff;
--ev-c:#47c07a;--ev-e:#e0a43a;--ev-q:#9aa3b2;
--c-structure:#2f4f86;--c-decoded:#1f6f5c;--c-unused:#4a505b;--c-zero:#2c3038;--c-unknown:#40392d;--hatch:#7a6e58;--svgtext:#e8ecf2;--stroke:#14181f}}
:root[data-theme=dark]{--bg:#14181f;--fg:#e4e9f0;--muted:#98a3b3;--line:#2c3441;--panel:#1c222b;--accent:#7aa7ff;
--ev-c:#47c07a;--ev-e:#e0a43a;--ev-q:#9aa3b2;
--c-structure:#2f4f86;--c-decoded:#1f6f5c;--c-unused:#4a505b;--c-zero:#2c3038;--c-unknown:#40392d;--hatch:#7a6e58;--svgtext:#e8ecf2;--stroke:#14181f}
*{box-sizing:border-box}
body{margin:0;background:var(--bg);color:var(--fg);font:14px/1.45 system-ui,-apple-system,"Segoe UI",Roboto,sans-serif}
a{color:var(--accent);text-decoration:none}a:hover{text-decoration:underline}
code,pre{font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;font-size:12.5px}
.shell{display:grid;grid-template-columns:250px minmax(0,1fr);min-height:100vh}
.side{position:sticky;top:0;align-self:start;height:100vh;overflow:auto;padding:12px;border-right:1px solid var(--line);background:var(--panel)}
.brand{font-weight:700;margin-bottom:8px;display:flex;gap:6px;align-items:baseline}.brand small{color:var(--muted);font-weight:400}
#theme{margin-left:auto;border:1px solid var(--line);background:var(--bg);color:var(--fg);border-radius:4px;cursor:pointer}
#q{width:100%;padding:4px 6px;margin-bottom:8px;border:1px solid var(--line);border-radius:4px;background:var(--bg);color:var(--fg)}
.nav h4{margin:12px 0 4px;font-size:11px;text-transform:uppercase;letter-spacing:.06em;color:var(--muted)}
.nav a{display:block;padding:1px 6px;border-radius:3px;font-size:13px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.nav a.cur{background:var(--accent);color:#fff}.nav a.child{padding-left:16px}
.nav summary{cursor:pointer;margin-top:8px;font-size:13px}
.main{padding:16px 24px 40px;min-width:0;max-width:1400px}
h1{margin:.2em 0}h2{margin:1.6em 0 .4em;border-bottom:1px solid var(--line);padding-bottom:2px}h3{margin:1.4em 0 .3em}
h2 small,h3 small{font-weight:400;color:var(--muted)}
.lead{font-size:15px;color:var(--muted)}.muted,small{color:var(--muted)}small{font-size:11.5px}
.tw{overflow-x:auto}
table{border-collapse:collapse;width:100%;font-size:13px}
th,td{border:1px solid var(--line);padding:3px 6px;text-align:left;vertical-align:top}
th{background:var(--panel);font-weight:600;white-space:nowrap}
td.num{font-variant-numeric:tabular-nums;white-space:nowrap;text-align:right}
.res{list-style:none;margin:0 0 8px;padding:0;max-height:40vh;overflow:auto;border:1px solid var(--line);border-radius:4px;background:var(--bg)}
.res li{padding:1px 6px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;font-size:12.5px}
table.cov{width:auto}
tr.child td:first-child{box-shadow:inset 3px 0 var(--accent)}tr.derived{opacity:.7}
tr:target td{background:color-mix(in srgb,var(--accent) 22%,transparent)}
table.kv th{width:1%}
.ev{display:inline-block;min-width:1.5em;text-align:center;border-radius:3px;color:#fff;font-weight:700;font-size:11px;padding:0 4px}
.ev-C{background:var(--ev-c)}.ev-E{background:var(--ev-e)}.ev-Q{background:var(--ev-q)}
.src{margin-left:4px}
.kind{display:inline-block;padding:0 5px;border-radius:3px;font-size:11.5px;border:1px solid var(--line);white-space:nowrap}
.k-structure-bg{background:var(--c-structure)}.k-decoded-bg{background:var(--c-decoded)}.k-unused-bg{background:var(--c-unused)}
.k-zero-bg{background:var(--c-zero)}.k-unknown-bg{background:var(--c-unknown)}
.kind{color:var(--svgtext)}
.legend{list-style:none;padding:0;margin:.4em 0;display:flex;flex-wrap:wrap;gap:4px 18px}.legend li{display:flex;align-items:center;gap:5px}
.two{display:grid;grid-template-columns:1fr 1fr;gap:20px}.two .legend{display:block}
svg.defs{position:absolute}
svg.map,svg.grid{width:100%;height:auto;display:block;font-family:system-ui,sans-serif}
.mapwrap,.gridwrap{overflow-x:auto;border:1px solid var(--line);border-radius:4px;background:var(--bg);padding:4px}
.gridwrap svg.grid{max-width:760px}
.cell{stroke:var(--stroke);stroke-width:1}
.k-structure{fill:var(--c-structure)}.k-decoded{fill:var(--c-decoded)}.k-unused{fill:var(--c-unused)}.k-zero{fill:var(--c-zero)}.k-unknown{fill:url(#hatch-unknown)}
.hatch-bg{fill:var(--c-unknown)}.hatch-line{stroke:var(--hatch);stroke-width:2}
a:hover .cell{stroke:var(--accent);stroke-width:2}
.lbl{fill:var(--svgtext);font-size:11px;pointer-events:none}
.axis{fill:var(--muted);font-size:10.5px}
.guide{stroke:var(--muted);stroke-opacity:.35;stroke-width:.7}
details.mm{margin:6px 0 10px}details.mm summary{cursor:pointer;color:var(--muted)}
pre{background:var(--panel);padding:8px;border-radius:4px;overflow:auto}
footer{margin-top:40px;padding-top:8px;border-top:1px solid var(--line);color:var(--muted);font-size:12px}
section.record{border-top:1px dashed var(--line)}
details.grp{margin:6px 0;border:1px solid var(--line);border-radius:4px;padding:2px 8px}
details.grp>summary{cursor:pointer;padding:3px 0}details.grp.sub{margin:4px 0 8px 12px;border-style:dashed}
details.grp[open]>summary{border-bottom:1px solid var(--line);margin-bottom:4px}
table.menu td code{overflow-wrap:anywhere}table.menu td details summary{cursor:pointer;color:var(--muted)}
hr.sep{border:0;border-top:1px dotted var(--line);margin:3px 0}
.tree-btn{cursor:pointer}
@media (max-width:820px){.shell{grid-template-columns:1fr}.side{position:static;height:auto}.two{grid-template-columns:1fr}.main{padding:12px}}
"""

JS = """\
(function () {
  var root = document.documentElement;
  try { var t = localStorage.getItem('jayt-theme'); if (t) root.setAttribute('data-theme', t); } catch (e) {}
  var btn = document.getElementById('theme');
  if (btn) btn.addEventListener('click', function () {
    var dark = root.getAttribute('data-theme') === 'dark' ||
      (!root.getAttribute('data-theme') && window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches);
    var next = dark ? 'light' : 'dark';
    root.setAttribute('data-theme', next);
    try { localStorage.setItem('jayt-theme', next); } catch (e) {}
  });
  var base = document.currentScript ? document.currentScript.src.slice(0, document.currentScript.src.lastIndexOf('/') + 1) : '';
  var res = document.getElementById('res'), idx = null, loading = false;
  function find(v) {
    var w = v.split(' ').filter(Boolean), out = [];
    for (var i = 0; i < idx.length && out.length < 40; i++) {
      var h = (idx[i][0] + ' ' + idx[i][1] + ' ' + idx[i][3]).toLowerCase(), ok = true;
      for (var j = 0; j < w.length; j++) if (h.indexOf(w[j]) < 0) { ok = false; break; }
      if (ok) out.push(idx[i]);
    }
    return out;
  }
  function show(v) {
    if (!res) return;
    res.textContent = '';
    if (v.length < 2) { res.hidden = true; return; }
    if (!idx) {
      if (!loading) {
        loading = true;
        var s = document.createElement('script');
        s.src = base + 'search-index.js';
        s.onload = function () { idx = window.JAYT_INDEX; show(q.value.toLowerCase()); };
        document.head.appendChild(s);
      }
      return;
    }
    var hits = find(v);
    for (var i = 0; i < hits.length; i++) {
      var li = document.createElement('li'), a = document.createElement('a'), k = document.createElement('small');
      a.href = base.slice(0, -7) + hits[i][2];
      a.textContent = hits[i][0];
      k.textContent = ' ' + hits[i][1];
      li.appendChild(a); li.appendChild(k); res.appendChild(li);
    }
    res.hidden = !hits.length;
  }
  var q = document.getElementById('q');
  if (q) q.addEventListener('input', function () {
    var v = q.value.toLowerCase();
    show(v);
    var links = document.querySelectorAll('.nav a');
    for (var i = 0; i < links.length; i++) links[i].hidden = v && links[i].textContent.toLowerCase().indexOf(v) < 0;
    if (v) { var d = document.querySelectorAll('.nav details'); for (var k = 0; k < d.length; k++) d[k].open = true; }
    var rows = document.querySelectorAll('.main tbody tr');
    for (var j = 0; j < rows.length; j++) rows[j].hidden = v && rows[j].textContent.toLowerCase().indexOf(v) < 0;
    var g = document.querySelectorAll('.main details.grp');
    for (var m = g.length - 1; m >= 0; m--) {
      var any = !v || g[m].querySelector('tbody tr:not([hidden])');
      g[m].hidden = !any;
      if (v) g[m].open = !!any;
    }
  });
  function reveal() {
    var id = decodeURIComponent(location.hash.slice(1));
    var el = id && document.getElementById(id);
    if (!el) return;
    for (var p = el.parentElement; p; p = p.parentElement) if (p.tagName === 'DETAILS') p.open = true;
    el.scrollIntoView();
  }
  window.addEventListener('hashchange', reveal);
  reveal();
  document.addEventListener('click', function (e) {
    var b = e.target.closest ? e.target.closest('.tree-btn') : null;
    if (!b) return;
    e.preventDefault();
    var d = document.querySelectorAll('.main details.grp');
    for (var i = 0; i < d.length; i++) d[i].open = b.getAttribute('data-act') === 'expand';
  });
})();
"""


# ---------------------------------------------------------------------------------------------- link check

class _Collect(HTMLParser):
    def __init__(self):
        super().__init__()
        self.ids, self.hrefs, self.dups = set(), [], []

    def handle_starttag(self, tag, attrs):
        a = dict(attrs)
        if 'id' in a:
            if a['id'] in self.ids:
                self.dups.append(a['id'])
            self.ids.add(a['id'])
        if tag == 'a' and 'href' in a:
            self.hrefs.append(a['href'])


def check_links(out, model):
    errors = []
    pages = {}
    for p in sorted(out.rglob('*.html')):
        c = _Collect()
        c.feed(p.read_text(encoding='utf-8'))
        pages[p.relative_to(out).as_posix()] = c
        for d in c.dups:
            errors.append('%s: duplicate id %r' % (p.relative_to(out), d))
    all_ids = set()
    for rel, c in pages.items():
        all_ids |= c.ids
        for h in c.hrefs:
            if re.match(r'^[a-z][a-z0-9+.-]*:', h) or h in ('#', ''):
                continue
            path, _, frag = h.partition('#')
            if path:
                target = (out / rel).parent.joinpath(path).resolve()
                try:
                    trel = target.relative_to(out.resolve()).as_posix()
                except ValueError:
                    errors.append('%s: link leaves the site: %s' % (rel, h))
                    continue
                if trel not in pages:
                    errors.append('%s: missing page %s' % (rel, h))
                    continue
            else:
                trel = rel
            if frag and frag not in pages[trel].ids:
                errors.append('%s: broken anchor %s' % (rel, h))
    need = []
    need += ['region-' + r['key'] for r in model.regions]
    need += ['record-' + k for k in model.records]
    need += ['field-' + f['key'] for f in model.fields]
    for e in model.enums:
        need.append('enum-' + e['key'])
        need += ['enum-%s-%d' % (e['key'], v['value']) for v in e['values']]
    for (slug, key), it in sorted(model.menu_items.items()):
        need.append('menu-%s-%s' % (slug, key))
    for f in model.fields:
        for k in model.field_menu_keys(f):
            slug = model.field_menu_radio(f, k)
            if not slug:
                errors.append('field %s: menu item %s not found' % (f['key'], k))
            elif 'menu-%s-%s' % (slug, k) not in all_ids:
                errors.append('field %s: no anchor for menu item %s' % (f['key'], k))
    for slug, d in sorted(model.protocols.items()):
        have = pages['protocol/%s.html' % slug].ids if 'protocol/%s.html' % slug in pages else set()
        errors += ['missing anchor: protocol/%s.html#%s' % (slug, n) for n in ProtocolDocs.needed_anchors(d) if n not in have]
    for n in need:
        if n not in all_ids:
            errors.append('missing anchor: %s' % n)
    return errors


def build(out, mermaid=None):
    out = pathlib.Path(out)
    model = Model()
    Site(model, out, mermaid).build()
    return model


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('-o', '--out', default='site', help='output directory (default: site/)')
    ap.add_argument('--check-links', action='store_true', help='verify internal links and anchor coverage after building')
    ap.add_argument('--mermaid', metavar='FILE', help='pinned mermaid.min.js (uv run tools/fetch_build_deps.py --path mermaid)')
    args = ap.parse_args(argv)
    out = pathlib.Path(args.out)
    model = build(out, args.mermaid)
    n = sum(1 for _ in out.rglob('*') if _.is_file())
    print('spec docs: wrote %d files to %s' % (n, out))
    if args.check_links:
        errs = check_links(out.resolve(), model)
        if errs:
            for e in errs:
                print('LINK ERROR: ' + e, file=sys.stderr)
            print('spec docs: %d link error(s)' % len(errs), file=sys.stderr)
            return 1
        print('spec docs: links ok')
    return 0


if __name__ == '__main__':
    sys.exit(main())
