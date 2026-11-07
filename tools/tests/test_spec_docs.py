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
    for rel in ['index.html', 'enums.html', 'formats/ftx1_image.html', 'formats/ftx1_adms.html',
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
    fields = json.loads((REAL / 'spec/dictionary/fields.json').read_text())['fields']
    for f in fields:
        assert 'id="field-%s"' % f['key'] in text, f['key']


def test_no_mermaid_script_without_mermaid_option(site):
    out, _ = site
    assert 'mermaid.min.js' not in (out / 'formats/ftx1_image.html').read_text(encoding='utf-8')


def test_mermaid_option_rejects_unpinned_file(tmp_path):
    fake = tmp_path / 'mermaid.min.js'
    fake.write_text('not the pinned file')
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
