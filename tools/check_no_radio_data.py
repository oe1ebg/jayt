#!/usr/bin/env python3
"""Block a commit that adds real radio data to THIS repository (AGENTS.md, "Data policy").

A staged file is refused when its CONTENT is a radio file or image (never by name or extension): FTX-1 image, ADMS-19
container, RT Systems document, microSD MEM LIST / MENU file; FT-3185 image, RT Systems document, clone stream; or a
JSON / YAML radio document (a top-level `radio` key naming a radio, with a `source`, as radio.schema.json requires).
Files under conformance/ are skipped: their MANIFEST check covers them (they are synthetic).

The detection is driven by the spec (spec/dictionary): sizes and layouts of fields.json, the marker rules of
normalisation.json, the library and model-code rules of check.json, the banner and start-frame facts of the formats.
This tool is about our repository only: users of `jayt` may keep radio data wherever they like.

    check_no_radio_data.py --staged        the files in the git index (the pre-commit hook)
    check_no_radio_data.py --tracked       every tracked file (a one-off audit)
    check_no_radio_data.py FILE...         the named files
"""
import json
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
SKIP_PREFIXES = ('conformance/',)
MAX_DOCUMENT_BYTES = 64 * 1024 * 1024   # larger files are not parsed as JSON / YAML


class Spec:
    """The facts of spec/dictionary the detection needs."""

    def __init__(self, root=ROOT):
        d = pathlib.Path(root) / 'spec' / 'dictionary'
        load = lambda n: json.loads((d / n).read_text(encoding='utf-8'))
        fields = load('fields.json')
        self.formats = {f['key']: f for f in fields['formats']}
        self.regions = {r['key']: r for r in fields['regions']}
        self.fields = {f['key']: f for f in fields['fields']}
        self.records = {r['key']: r for r in fields['records']}
        self.norm_rules = {r['key']: r for r in load('normalisation.json')['rules']}
        self.check_rules = {r['key']: r for r in load('check.json')['rules']}
        common = json.loads((pathlib.Path(root) / 'spec' / 'schema' / 'common.schema.json').read_text(encoding='utf-8'))
        self.radios = set(common['$defs']['radio']['enum'])

    def layouts(self, fmt):
        return self.formats[fmt]['layouts']

    def offset_of(self, region, *chain):
        return self.regions[region]['offset'] + sum(self.fields.get(k, self.records.get(k))['offset'] for k in chain)


def _hex(s):
    return bytes.fromhex(s)


def _fixed_sizes(spec, fmt):
    return {l['size']: l['name'] for l in spec.layouts(fmt) if not l.get('variable')}


def _ftx1_image(spec, data):
    return _fixed_sizes(spec, 'ftx1_image').get(len(data)) and 'ftx1_image'


def _ft3185_image(spec, data):
    if len(data) not in _fixed_sizes(spec, 'ft3185_image'):
        return None
    want = spec.check_rules['ft3185_image_model_code']['params']['model_code'].encode('ascii')
    at = spec.offset_of('ft3185_image.header', 'ft3185.header.model_code')
    return 'ft3185_image' if data[at:at + len(want)] == want else None


def _adms(spec, data):
    known = spec.check_rules['adms_library']['params']['known'][0].split(',')[0].encode('ascii')
    at = spec.offset_of('ftx1_adms.prefix', 'ftx1_adms.prefix.library', 'ftx1_adms.library_record.library_name')
    if at >= len(data) or data[at] & 0x80:
        return None
    return 'ftx1_adms' if data[at + 1:at + 1 + data[at]].startswith(known) else None


def _ftx1_rt(spec, data):
    rule = spec.norm_rules['rt_layout_detection']['params']
    markers = {m.encode('ascii') for m in rule['markers']}
    for layout in spec.layouts('ftx1_rt'):
        region = spec.regions[rule['marker_regions'][layout['name']]]
        if len(data) >= layout['size'] and data[region['offset']:region['offset'] + region['size']] in markers:
            return 'ftx1_rt'
    return None


def _ft3185_rt(spec, data):
    p = spec.norm_rules['ft3185_rt_layout_detection']['params']
    if len(data) != p['size'] or data[p['header_size_byte']['offset']] != p['header_size_byte']['value']:
        return None
    return 'ft3185_rt' if data[p['name_prefix']['offset']:].startswith(p['name_prefix']['text'].encode('ascii')) else None


def _sd(spec, data):
    fmt = spec.formats['ftx1_sd']
    banner = fmt['codec']['banner']
    if len(data) not in _fixed_sizes(spec, 'ftx1_sd'):
        return None
    end = _hex(banner['line_end_hex'])
    line_len = banner['line_width'] + len(end)
    line = data[(banner['lines'] - 1) * line_len:banner['lines'] * line_len]
    if len(line) != line_len or not line.endswith(end) or not line[:-len(end)].isascii():
        return None
    words = line[:-len(end)].decode('ascii').split()
    if len(words) != 3 or not words[1].isdigit() or not all(c in '0123456789abcdefABCDEF' for c in words[2]):
        return None
    names = {k['banner_name'] for k in fmt['codec']['kinds']}
    return 'ftx1_sd' if words[0] in names else None


def _wire(spec, data):
    fmt = spec.formats['ft3185_wire']
    if len(data) < fmt['layouts'][0]['size']:
        return None
    for rule in fmt['detect']['rules']:
        if rule['kind'] != 'bytes_at':
            continue
        want = _hex(rule['hex'])
        at = len(data) - rule['offset'] if rule.get('from_end') else rule['offset']
        if data[at:at + len(want)] != want:
            return None
    return 'ft3185_wire'


BINARY_DETECTORS = (_wire, _adms, _ftx1_rt, _ft3185_rt, _sd, _ftx1_image, _ft3185_image)


def detect_binary(data, spec):
    """Format key of a radio file or image by content, or None."""
    for detector in BINARY_DETECTORS:
        found = detector(spec, data)
        if found:
            return found
    return None


def detect_document(data, spec):
    """'json' or 'yaml' when `data` is a radio document (top-level `radio` naming a radio, plus `source`), else None."""
    if len(data) > MAX_DOCUMENT_BYTES or b'radio' not in data:
        return None
    try:
        text = data.decode('utf-8')
    except UnicodeDecodeError:
        return None
    parsers = []
    if text.lstrip().startswith(('{', '[')):
        parsers.append(('json', json.loads))
    try:
        import yaml
        parsers.append(('yaml', yaml.safe_load))
    except ImportError:  # pragma: no cover - pyyaml is a dependency of the tools
        pass
    for kind, parse in parsers:
        try:
            doc = parse(text)
        except Exception:  # not that language
            continue
        if isinstance(doc, dict) and doc.get('radio') in spec.radios and 'source' in doc:
            return kind
    return None


def classify(data, spec):
    """What the content is, as text, or None for an ordinary file."""
    binary = detect_binary(data, spec)
    if binary:
        return binary
    document = detect_document(data, spec)
    return 'radio %s document' % document if document else None


def check_files(items, spec):
    """items: (name, bytes). Returns the lines to print for the refused ones."""
    hits = []
    for name, data in items:
        if name.startswith(SKIP_PREFIXES):
            continue
        what = classify(data, spec)
        if what:
            hits.append('%s: %s (real radio data must not be committed to this repository)' % (name, what))
    return hits


def _git(*args):
    return subprocess.run(['git', *args], check=True, capture_output=True, cwd=ROOT).stdout


def staged_items():
    names = _git('diff', '--cached', '--name-only', '--diff-filter=ACM', '-z').decode('utf-8').split('\0')
    return [(n, _git('show', ':' + n)) for n in names if n]


def tracked_items():
    names = _git('ls-files', '-z').decode('utf-8').split('\0')
    items = []
    for n in names:
        try:
            items.append((n, (ROOT / n).read_bytes()))
        except OSError:
            pass
    return items


def main(argv):
    spec = Spec()
    if argv == ['--staged']:
        items = staged_items()
    elif argv == ['--tracked']:
        items = tracked_items()
    elif argv and not argv[0].startswith('--'):
        items = [(a, pathlib.Path(a).read_bytes()) for a in argv]
    else:
        print(__doc__, file=sys.stderr)
        return 2
    hits = check_files(items, spec)
    for h in hits:
        print(h)
    print('radio data: %d file(s) refused of %d checked' % (len(hits), len(items)))
    return 1 if hits else 0


if __name__ == '__main__':
    sys.exit(main(sys.argv[1:]))
