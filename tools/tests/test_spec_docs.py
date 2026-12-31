"""Unit tier for tools/spec_docs.py: builds the real spec into tmp_path (fast, data-free)."""
import html
import json
import pathlib
import re
import sys

import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import spec_docs  # noqa: E402

REAL = pathlib.Path(__file__).resolve().parents[2]


@pytest.fixture(scope='module')
def site(tmp_path_factory):
    out = tmp_path_factory.mktemp('site')
    model = spec_docs.build(out)
    return out, model


def test_check_links_passes(site):
    out, model = site
    assert spec_docs.check_links(out.resolve(), model) == []


def test_expected_files(site):
    out, _ = site
    for rel in ['index.html', 'enums.html', 'formats/ftx1_image.html', 'formats/ftx1_adms.html', 'formats/ftx1_rt.html', 'formats/ftx1_sd.html', 'formats/ftx1_sd_body.html', 'normalisation.html', 'check.html',
                'assets/style.css', 'assets/site.js']:
        assert (out / rel).is_file(), rel


def test_build_is_deterministic(site, tmp_path):
    out, _ = site
    spec_docs.build(tmp_path)
    a = {p.relative_to(out): p.read_bytes() for p in out.rglob('*') if p.is_file()}
    b = {p.relative_to(tmp_path): p.read_bytes() for p in tmp_path.rglob('*') if p.is_file()}
    assert a == b


def test_every_field_has_anchor(site):
    out, _ = site
    text = ''.join(p.read_text(encoding='utf-8') for p in out.rglob('*.html'))
    fields = json.loads((REAL / 'spec/dictionary/fields.json').read_text(encoding='utf-8'))['fields']
    for f in fields:
        assert 'id="field-%s"' % f['key'] in text, f['key']


def test_no_mermaid_script_without_mermaid_option(site):
    out, _ = site
    assert 'mermaid.min.js' not in (out / 'formats/ftx1_image.html').read_text(encoding='utf-8')


def test_mermaid_option_rejects_unpinned_file(tmp_path):
    fake = tmp_path / 'mermaid.min.js'
    fake.write_text('not the pinned file', encoding='utf-8')
    with pytest.raises(SystemExit):
        spec_docs.build(tmp_path / 'site', mermaid=fake)


def test_mermaid_channel_record_covers_all_bits_once(site):
    out, model = site
    page = (out / 'formats/ftx1_image.html').read_text(encoding='utf-8')
    sect = page[page.index('id="record-ftx1.channel_record"'):]
    sect = sect[:sect.index('</section>')]
    src = html.unescape(re.search(r'<pre class="mermaid">(.*?)</pre>', sect, re.S).group(1))
    lines = src.splitlines()
    assert lines[0] == 'packet-beta'
    covered = []
    for line in lines[1:]:
        m = re.match(r'^(\d+)(?:-(\d+))?: "', line)
        assert m, line
        s = int(m.group(1))
        e = int(m.group(2) or s)
        assert e >= s
        covered.extend(range(s, e + 1))
    size = model.records['ftx1.channel_record']['size']
    assert covered == list(range(size * 8))
    assert size * 8 - 1 == 711


def _menu_pages(out):
    return {s: (out / 'menu' / ('%s.html' % s)).read_text(encoding='utf-8') for s in ('ftx1', 'ft3185')}


def test_menu_pages_exist_and_are_linked(site):
    out, _ = site
    for slug in ('ftx1', 'ft3185'):
        assert (out / 'menu' / ('%s.html' % slug)).is_file()
        assert 'menu/%s.html' % slug in (out / 'index.html').read_text(encoding='utf-8')
        assert '../menu/%s.html' % slug in (out / 'formats/ftx1_image.html').read_text(encoding='utf-8')


def test_every_menu_item_has_anchor(site):
    out, _ = site
    pages = _menu_pages(out)
    for slug in ('ftx1', 'ft3185'):
        doc = json.loads((REAL / ('spec/dictionary/menu_%s.json' % slug)).read_text(encoding='utf-8'))
        n = 0
        for sec in ('items', 'vendor_items', 'function_items', 'other_items'):
            for it in doc.get(sec, []):
                assert '<tr id="menu-%s-%s">' % (slug, it['key']) in pages[slug], (slug, it['key'])
                n += 1
        assert n >= doc['manual_rows']


def test_field_menu_links_resolve_both_ways(site):
    out, model = site
    pages = _menu_pages(out)
    fmt = (out / 'formats/ftx1_image.html').read_text(encoding='utf-8')
    fields = json.loads((REAL / 'spec/dictionary/fields.json').read_text(encoding='utf-8'))['fields']
    with_menu = [f for f in fields if f.get('menu')]
    assert with_menu
    for f in with_menu:
        keys = [f['menu']] if isinstance(f['menu'], str) else f['menu']
        row = fmt[fmt.index('<tr id="field-%s"' % f['key']):]
        row = row[:row.index('</tr>')]
        for k in keys:
            assert 'menu/ftx1.html#menu-ftx1-%s"' % k in row, (f['key'], k)
            assert 'id="menu-ftx1-%s"' % k in pages['ftx1']
        # back link: the menu row names the field
        assert 'field-%s"' % f['key'] in pages['ftx1'], f['key']


def test_normalisation_page_lists_every_country_and_rule(site):
    out, _ = site
    page = (out / 'normalisation.html').read_text(encoding='utf-8')
    nd = json.loads((REAL / 'spec' / 'dictionary' / 'normalisation.json').read_text(encoding='utf-8'))
    for c in nd['countries']:
        assert 'id="%s"' % c['key'] in page
    for r in nd['rules']:
        assert 'id="rule-%s"' % r['key'] in page
    assert '438,200,000' in page


def test_check_page_lists_every_code_and_rule_with_links(site):
    out, _ = site
    page = (out / 'check.html').read_text(encoding='utf-8')
    cj = json.loads((REAL / 'spec' / 'dictionary' / 'check.json').read_text(encoding='utf-8'))
    for c in cj['codes']:
        assert 'id="code-%s"' % c['key'] in page
    for r in cj['rules']:
        assert 'id="rule-%s"' % r['key'] in page
    assert 'href="formats/ftx1_rt.html#region-ftx1_rt.common"' in page
    assert 'href="normalisation.html#rule-rt_country"' in page
    assert 'missing-country' in page and 'ends the check' in page
    nav = (out / 'index.html').read_text(encoding='utf-8')
    assert 'href="check.html"' in nav


def test_sd_pages_show_the_codec_and_the_image_copies(site):
    out, _ = site
    fl = json.loads((REAL / 'spec/dictionary/fields.json').read_text(encoding='utf-8'))
    codec = next(f for f in fl['formats'] if f['key'] == 'ftx1_sd')['codec']
    page = (out / 'formats' / 'ftx1_sd.html').read_text(encoding='utf-8')
    assert 'id="codec"' in page and 'href="#codec"' in page
    assert ' '.join(codec['obfuscation']['key_hex'][i:i + 2] for i in range(0, len(codec['obfuscation']['key_hex']), 2)) in page
    assert '8f 93 c6 35' in page and '{checksum}' in page and 'MemList' in page and 'Menu' in page
    body = (out / 'formats' / 'ftx1_sd_body.html').read_text(encoding='utf-8')
    assert 'id="assembly"' in body and 'Copies in layout <code>memlist</code>' in body and 'Copies in layout <code>menu</code>' in body
    assert 'href="../formats/ftx1_image.html#region-ftx1_image.mem_ch_info"' in body and '0x70D6' in body and '0x2C3D' in body
    assert 'id="codec"' not in (out / 'formats' / 'ftx1_image.html').read_text(encoding='utf-8')


def test_image_page_marks_the_volatile_ranges(site):
    out, _ = site
    page = (out / 'formats' / 'ftx1_image.html').read_text(encoding='utf-8')
    assert page.count('<b>Volatile</b>') == 2 and '0x6+3 event counter' in page and '0x3D94+89 MAIN working-channel record' in page


# ---------------------------------------------------------------------------------------------- protocol pages

def test_protocol_pages_exist_and_have_safety_anchors(site):
    out, model = site
    for slug, doc in model.protocols.items():
        text = (out / 'protocol' / ('%s.html' % slug)).read_text(encoding='utf-8')
        for sec in ('read_allowlist', 'write_set', 'deny'):
            for e in doc[sec]:
                assert 'id="%s"' % e['id'] in text, (slug, e['id'])
        for o in doc.get('opt_ins') or []:
            assert 'id="optin-%s"' % o['key'] in text
        # safety lists come before the protocol description
        assert text.index('id="read-allowlist"') < text.index('id="gates"') < text.index('id="frames"') < text.index('id="sequences"')
    index = (out / 'index.html').read_text(encoding='utf-8')
    assert 'protocol/ft3185.html' in index and 'protocol/ftx1.html' in index


def test_protocol_ex_keys_collapsed(site):
    out, _ = site
    text = (out / 'protocol/ftx1.html').read_text(encoding='utf-8')
    assert '<details class="keys">' in text


def test_mermaid_sequence_text_is_safe():
    assert spec_docs.mm_text('PS9;') == 'PS9#59;'
    assert spec_docs.mm_text('a#b') == 'a#35;b'


SYNTH = {
    'spec_version': '0.0.0', 'radio': 'FT-3185',
    'read_allowlist': [{'id': 'R1', 'label': 'ack', 'match': {'kind': 'literal_hex', 'frames': ['06 01 07']}, 'approved': '2026-01-01', 'evidence': 'C', 'source': ['capture']}],
    'write_set': [{'id': 'W1', 'label': 'ack', 'match': {'kind': 'literal', 'frames': ['PS9;']}, 'opt_in': 'extra', 'approved': '2026-01-01', 'evidence': 'C', 'source': ['capture']}],
    'deny': [{'id': 'D1', 'match': {'kind': 'regex', 'pattern': '.*'}, 'except': ['W1'], 'reason': 'all', 'approved': '2026-01-01', 'evidence': 'C', 'source': ['capture']}],
    'opt_ins': [{'key': 'extra', 'doc': 'x', 'evidence': 'E', 'source': ['radio']}],
    'gates': {'dry_run_default': True, 'live_opt_in': 'live', 'backup': {'dir_outside_repository': True, 'full_read_before_write': True},
              'identity': {'model_code': 'X'}, 'read_back': {'compare': 'all'}, 'approved': '2026-01-01', 'evidence': 'C', 'source': ['radio']},
    'link': {'baud': 115200, 'evidence': 'C', 'source': ['capture'], 'flow': 'none'},
    'frames': [{'key': 'data', 'name': 'Data', 'ksy': 'ft3185_wire::data_frame', 'direction': 'radio_to_host', 'evidence': 'C', 'source': ['capture']},
               {'key': 'fixed', 'ksy': 'zz_frame::zz_frame', 'evidence': 'E', 'source': ['radio']}],
    'commands': [{'command': 'PS', 'documented': True, 'evidence': 'C', 'source': ['operating-manual'], 'form': 'PS9;'},
                 {'command': 'A0', 'documented': False, 'evidence': 'C', 'source': ['vendor-program']}],
    'address_map': [{'name': 'home', 'start': 8283, 'end': 9307, 'read_by': 'both', 'evidence': 'E', 'source': ['capture']}],
    'sequences': [{'key': 'write', 'name': 'Write', 'doc': 'd', 'evidence': 'E', 'source': ['capture'], 'steps': [
        {'send': 'ID;'}, {'expect': 'ID0840;', 'timeout_ms': 500, 'on_error': 'abort'},
        {'loop': True, 'repeat': 'per chunk', 'steps': [{'send': 'A0W..'}, {'expect': 'ACK'}, {'wait': '100 ms'}]},
        {'note': 'no answer for PS9;'}]}],
}

ZZ_KSY = """meta:
  id: zz_frame
  endian: be
seq:
  - id: magic
    contents: [0x53, 0x03]
  - id: count
    type: u2
  - id: rest
    size-eos: true
"""


def test_protocol_descriptive_sections_render(tmp_path, monkeypatch):
    import shutil
    fake = tmp_path / 'spec'
    shutil.copytree(REAL / 'spec' / 'dictionary', fake / 'dictionary')
    (fake / 'ksy').mkdir()
    (fake / 'ksy' / 'zz_frame.ksy').write_text(ZZ_KSY, encoding='utf-8')
    (fake / 'dictionary' / 'protocol_zz.json').write_text(json.dumps(SYNTH), encoding='utf-8')
    monkeypatch.setattr(spec_docs, 'SPEC', fake)
    out = tmp_path / 'site'
    model = spec_docs.build(out)
    assert spec_docs.check_links(out.resolve(), model) == []
    text = (out / 'protocol/zz.html').read_text(encoding='utf-8')
    pk = [html.unescape(x) for x in re.findall(r'<pre class="mermaid">(.*?)</pre>', text, re.S)]
    packets = [x for x in pk if x.startswith('packet-beta')]
    assert len(packets) == 2
    assert '0-7: "length"' in packets[0]
    assert packets[1].splitlines()[1:] == ['0-15: "magic"', '16-31: "count"']  # variable tail dropped
    seq = next(x for x in pk if x.startswith('sequenceDiagram'))
    assert 'host->>radio: ID#59;' in seq and 'radio-->>host: ID0840#59;' in seq
    assert 'loop per chunk' in seq and seq.count('\n    end') == 1
    assert 'Note right of radio: timeout 500 ms' in seq and 'on error: abort' in seq
    assert 'Note over host,radio: wait 100 ms' in seq
    assert 'undocumented' in text and 'id="cmd-A0"' in text and '0x205B' in text
    assert 'id="optin-extra"' in text and 'href="#W1"' in text


def test_protocol_descriptive_sections_absent_note(site):
    out, model = site
    for slug, doc in model.protocols.items():
        text = (out / 'protocol' / ('%s.html' % slug)).read_text(encoding='utf-8')
        for sec in ('link', 'frames', 'commands', 'address_map', 'sequences'):
            if not doc.get(sec):
                assert 'has no <code>%s</code>' % sec in text


# ---- R7 acceptance: anchors, byte maps, relationships, search ------------------------------------------------

def _ids_of(p):
    return {html.unescape(i) for i in re.findall(r'\sid="([^"]+)"', p.read_text(encoding='utf-8'))}


def _ids(out):
    ids = set()
    for p in out.rglob('*.html'):
        ids |= _ids_of(p)
    return ids


def test_every_region_record_field_enum_and_menu_item_has_an_anchor(site):
    out, model = site
    ids = _ids(out)
    need = ['region-' + r['key'] for r in model.regions] + ['record-' + k for k in model.records] + ['field-' + f['key'] for f in model.fields]
    need += ['menu-%s-%s' % key for key in model.menu_items]
    need += ['enum-' + e['key'] for e in model.enums]
    assert len(model.menu_items) > 0 and len(model.regions) > 0
    assert not [n for n in need if n not in ids]


def test_every_internal_link_resolves_and_a_broken_one_is_caught(site, tmp_path):
    out, model = site
    assert spec_docs.check_links(out.resolve(), model) == []
    spec_docs.build(tmp_path)
    p = tmp_path / 'index.html'
    p.write_text(p.read_text(encoding='utf-8').replace('</main>', '<a href="formats/ftx1_image.html#no-such-anchor">x</a></main>'), encoding='utf-8')
    assert any('no-such-anchor' in e for e in spec_docs.check_links(tmp_path.resolve(), model))


def test_byte_map_per_format_with_legend_and_coverage(site):
    out, model = site
    for f in model.formats:
        text = (out / 'formats' / ('%s.html' % f['key'])).read_text(encoding='utf-8')
        assert text.count('<svg class="map"') >= len(f['layouts']), f['key']
        assert 'class="legend"' in text, f['key']
        assert text.count('Coverage of layout') == len(f['layouts']), f['key']


def test_coverage_shares_sum_to_the_layout(site):
    out, _ = site
    text = (out / 'formats/ftx1_image.html').read_text(encoding='utf-8')
    tables = re.findall(r'<table class="cov">.*?</table>', text, re.S)
    assert tables
    for t in tables:
        shares = [float(x) for x in re.findall(r'([\d.]+) %</td>', t)]
        assert abs(sum(shares) - 100.0) < 0.3


def test_relationship_page(site):
    out, model = site
    text = (out / 'relationships.html').read_text(encoding='utf-8')
    assert 'flowchart LR' in text and 'cross rules' in text
    for f in model.formats:
        assert 'formats/%s.html' % f['key'] in text
    assert 'normalisation.html#rule-cross_ftx1_to_ft3185' in text
    ids = _ids(out)
    keys = {f['doc_key'] for f in model.fields if f.get('doc_key')}
    assert keys and all(spec_docs.anchor_id('dk-', k) in ids for k in keys)
    shared = re.search(r'Shared fields <small>(\d+)', text)
    assert shared and int(shared.group(1)) > 0
    assert 'relationships.html' in (out / 'index.html').read_text(encoding='utf-8')


def test_search_index_resolves_and_loads_without_a_server(site):
    out, model = site
    raw = (out / 'assets/search-index.js').read_text(encoding='utf-8')
    assert raw.startswith('window.JAYT_INDEX=')
    ix = json.loads(raw[len('window.JAYT_INDEX='):].strip().rstrip(';'))
    assert all(len(e) == 4 for e in ix)
    kinds = {e[1] for e in ix}
    assert {'region', 'record', 'field', 'menu', 'enum', 'document key'} <= kinds
    ids = {p.relative_to(out).as_posix(): _ids_of(p) for p in out.rglob('*.html')}
    for e in ix:
        page, _, frag = e[2].partition('#')
        assert page in ids and (not frag or frag in ids[page]), e[2]
    hrefs = {e[2] for e in ix}
    for f in model.fields:
        assert '%s#field-%s' % (model.page_of('field', f['key']), f['key']) in hrefs
    page = (out / 'index.html').read_text(encoding='utf-8')
    assert 'id="q"' in page and 'id="res"' in page and 'assets/site.js' in page
    js = (out / 'assets/site.js').read_text(encoding='utf-8')
    assert 'search-index.js' in js and 'fetch(' not in js  # a script tag works from file://


def test_relationship_page_lists_the_tables_of_each_radio(site):
    out, model = site
    text = (out / 'relationships.html').read_text(encoding='utf-8')
    tables = model.fields_doc['tables']
    assert tables and 'id="tables"' in text
    ids = _ids(out)
    for t in tables:
        assert spec_docs.anchor_id('table-', t['key']) in ids
        assert '<code>%s</code>' % t['key'] in text and '<code>%s</code>' % t['path'] in text
    # a fixed-size list shows its min_live
    row = re.search(r'id="%s">(.*?)</tr>' % spec_docs.anchor_id('table-', 'ftx1.qmb'), text, re.S)
    assert row and '<td>10</td>' in row.group(1) and '<td>position</td>' in row.group(1)
    assert 'FTX-1' in text and 'FT-3185' in text
