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
