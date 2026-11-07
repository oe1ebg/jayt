"""Unit tier for tools/sd_fixtures.py: the microSD container codec, the body assembly and the fixture cases. Data-free."""
import json
import pathlib
import random
import sys
import zlib

import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import make_fixtures as mf  # noqa: E402
import sd_fixtures as sf  # noqa: E402

REAL = pathlib.Path(__file__).resolve().parents[2]
FILES = REAL / 'conformance' / 'files'


@pytest.fixture(scope='module')
def sd():
    return sf.Sd()


@pytest.fixture(scope='module')
def built(sd):
    out = {}
    for make in sf.CASES:
        c = make()
        out[c.name] = (c,) + sd.build_case(c)
    return out


# ------------------------------------------------------------------ byte runs

def test_zlib_runs_is_a_valid_zlib_stream():
    rnd = random.Random(1)
    samples = [b'', b'a', bytes(1000), b'\xff' * 5000 + b'abc' + bytes(300) + b'\x01\x02\x02\x02\x02\x02', bytes(range(256)) * 3,
               bytes(rnd.randrange(256) for _ in range(2000)), b'x' * 258, b'x' * 259, b'x' * 260, b'x' * 3, b'x' * 4]
    for raw in samples:
        assert zlib.decompress(sf.zlib_runs(raw)) == raw
        assert sf.zlib_runs(raw) == sf.zlib_runs(raw)


def test_zlib_runs_is_small_for_runs():
    assert len(sf.zlib_runs(b'\xff' * 96805)) < 1000


def test_sd_bytes_forms_and_verification():
    assert sf.sd_bytes(bytes(177)) == {'length': 177, 'zero': True}
    d = sf.sd_bytes(b'\x00\x01\x02' * 5)
    assert sf.bytes_of(d) == b'\x00\x01\x02' * 5 and set(d) == {'length', 'sha256', 'b64z'}
    assert sf.bytes_of({'length': 4, 'zero': True}) == bytes(4)
    bad = dict(d, length=14)
    with pytest.raises(sf.SdError):
        sf.bytes_of(bad)


# ------------------------------------------------------------------ the codec

def test_crc_from_the_spec_data_is_the_standard_crc32(sd):
    rnd = random.Random(2)
    for n in (0, 1, 100, 5000):
        raw = bytes(rnd.randrange(256) for _ in range(n))
        assert sd.codec.crc(raw) == zlib.crc32(raw + sd.codec.salt) & 0xFFFFFFFF
    assert sd.codec.crc(b'') == zlib.crc32(sd.codec.salt) & 0xFFFFFFFF


def test_key_is_additive_and_inverse(sd):
    c = sd.codec
    assert len(c.key) == 43 and sorted(c.key) == list(range(1, 44))
    plain = bytes(range(256)) * 3
    enc = c.encrypt(plain)
    assert c.decrypt(enc) == plain and enc[:3] == bytes([(0 + c.key[0]) & 255, (1 + c.key[1]) & 255, (2 + c.key[2]) & 255])
    assert c.encrypt(bytes(43)) == c.key and c.encrypt(bytes(86)) == c.key * 2


def test_banner_layout(sd):
    c = sd.codec
    for kind, name in (('memlist', b'MemList'), ('menu', b'Menu')):
        b = c.banner(name.decode(), 80, 0xABCDEF)
        assert len(b) == 576
        assert b[:512] == (b' ' * 62 + b'\r\n') * 8
        assert b[512:] == name + b'  80  00ABCDEF' + b' ' * (62 - len(name) - 14) + b'\r\n'
        assert c.parse_banner(b) == (name.decode(), 80, 0xABCDEF, True)


def test_banner_parse_rejects_and_flags(sd):
    c = sd.codec
    good = c.banner('Menu', 80, 5)
    with pytest.raises(sf.SdError):
        c.parse_banner(good[:500])
    with pytest.raises(sf.SdError, match='line end'):
        c.parse_banner(good[:-2] + b'  ')
    with pytest.raises(sf.SdError, match='name version checksum'):
        c.parse_banner(good[:512] + b'Menu 80'.ljust(62) + b'\r\n')
    with pytest.raises(sf.SdError, match='hexadecimal'):
        c.parse_banner(good[:512] + b'Menu 80 XYZ'.ljust(62) + b'\r\n')
    # three words but not the canonical spacing: accepted by the reader, flagged
    odd = good[:512] + b'Menu 80 00000005'.ljust(62) + b'\r\n'
    assert c.parse_banner(odd) == ('Menu', 80, 5, False)
    assert c.parse_banner(good)[3] is True
    with pytest.raises(sf.SdError):
        c.banner('X' * 60, 80, 1)


def test_parse_file_refusals(sd):
    c = sd.codec
    body = bytes(c.body_size)
    data = c.build_file('menu', body)
    assert c.parse_file(data)['body'] == body
    with pytest.raises(sf.SdError):
        c.parse_file(data[:-1])
    with pytest.raises(sf.SdError):
        c.parse_file(data + b'\0')
    flipped = bytearray(data)
    flipped[600] ^= 1
    with pytest.raises(sf.SdError, match='checksum'):
        c.parse_file(bytes(flipped))
    assert c.parse_file(bytes(flipped), check_crc=False)['computed'] != c.parse_file(data)['crc']
    renamed = c.banner('Other', 80, c.crc(data[576:])) + data[576:]
    with pytest.raises(sf.SdError, match='known kind'):
        c.parse_file(renamed)
    with pytest.raises(sf.SdError):
        c.build_file('menu', body[:-1])


# ------------------------------------------------------------------ the corpus

def test_decode_encode_is_the_identity_for_every_fixture(sd):
    files = sorted(FILES.glob('synthetic_ftx1_sd_*.dat'))
    assert len(files) == len(sf.CASES)
    for p in files:
        data = p.read_bytes()
        f = sd.codec.parse_file(data)
        assert f['canonical'] and len(data) == 101592
        assert sd.codec.build_file(f['kind'], f['body'], f['version']) == data, p.name


def test_documents_of_the_corpus_are_what_the_reader_gives(sd):
    for p in sorted(FILES.glob('synthetic_ftx1_sd_*.dat')):
        data = p.read_bytes()
        doc = sd.document(data)
        assert json.loads(p.with_suffix('.json').read_text(encoding='utf-8')) == doc, p.name
        assert json.loads(p.with_suffix('.lossless.json').read_text(encoding='utf-8')) == doc, p.name


def test_body_from_image_reproduces_the_fixture_bodies(sd, built):
    for name, (c, data, doc, lossless, info) in built.items():
        if c.body_patches or c.prefix or c.tail not in ('memlist', 'zero'):
            continue
        body = sd.body_from_image(c.kind, sd.build_image(c), tail=c.tail)
        assert sd.codec.build_file(c.kind, body) == data, name


def test_menu_tail_options(sd, built):
    c = built['menu_settings'][0]
    image = sd.build_image(c)
    t = sd.region['ftx1_sd_body.tail']
    ml = sd.body_from_image('memlist', image)
    assert sd.body_from_image('menu', image)[t['offset']:] == ml[t['offset']:]
    assert not any(sd.body_from_image('menu', image, tail='zero')[t['offset']:])
    mine = bytes(range(256)) * 400
    mine = mine[:t['size']]
    assert sd.body_from_image('menu', image, tail=mine)[t['offset']:] == mine
    with pytest.raises(sf.SdError):
        sd.body_from_image('menu', image, tail=b'short')
    with pytest.raises(sf.SdError):
        sd.body_from_image('menu', image, prefix=b'\x01')
    with pytest.raises(sf.SdError):
        sd.body_from_image('memlist', image[:100])


def test_header_and_pad_values_come_from_the_assembly_rule(sd, built):
    body = sd.codec.parse_file(built['memlist_empty'][1])['body']
    assert body[:16] == (0).to_bytes(4, 'little') + (80).to_bytes(4, 'little') + bytes(8)
    assert not any(body[sd.region['ftx1_sd_body.pad']['offset']:])
    mbody = sd.codec.parse_file(built['menu_empty'][1])['body']
    assert mbody[:16] == (1).to_bytes(4, 'little') + (80).to_bytes(4, 'little') + bytes(8)
    assert mbody[16:18] == bytes.fromhex('83a9')


def test_body_regions_tile_the_payload_and_copy_whole_image_regions(sd):
    for kind in sf.KINDS:
        pos = 16
        regs = sorted((r for r in sd.region.values() if r['format'] == 'ftx1_sd_body' and kind in r['layouts'] and r.get('parent') == 'ftx1_sd_body.payload'),
                      key=lambda r: r['offset'])
        for r in regs:
            assert r['offset'] == pos, r['key']
            pos += r['size']
            if r.get('copy_of'):
                assert sd.region[r['copy_of']]['size'] == r['size']
        assert pos == 101016


def test_image_copies_are_contiguous_in_the_image(sd):
    """The body copies adjacent image regions one after the other: no image bytes between the copies of a kind."""
    for kind, expect in (('memlist', [(0x2079, 3012), (0x70D6, 97811)]), ('menu', [(0x2C3D, 4193)])):
        spans = []
        for r in sd.copies[kind]:
            io = sd.image_offset(r)
            if spans and spans[-1][0] + spans[-1][1] == io:
                spans[-1][1] += r['size']
            else:
                spans.append([io, r['size']])
        assert [tuple(s) for s in spans] == expect


# ------------------------------------------------------------------ the documents

def test_memlist_categories_lists_only_slots_in_the_file(built):
    doc = built['memlist_categories'][2]
    assert [e['slot'] for e in doc['channels']] == [0, 998] and [e['slot'] for e in doc['pms']] == [999, 1098]
    extra = doc['vendor']['sd_memlist']['mem_ch_info']['extra_bits']
    assert extra['used'] == [1099, 1113, 1114, 1115, 1124, 1125, 1127]
    assert 'special' not in doc and 'settings' not in doc
    assert sum(r['count'] for r in doc['vendor']['sd_memlist']['unused_slot_records']) == 1099 - 4


def test_memlist_unknown_bits_keeps_pad_and_reserved(built):
    v = built['memlist_unknown_bits'][2]['vendor']['sd_memlist']
    assert v['container']['reserved_hex'] == '0102030405060708'
    assert not v['pad'].get('zero') and sf.bytes_of(v['pad'])[5:8] == bytes([0xA5, 0x5A, 0x01])
    assert any(e['name'] == 'pmg' and e.get('unknown_hex') == '11' for e in built['memlist_unknown_bits'][2]['unknown_hex'])


def test_menu_documents(built):
    doc = built['menu_settings'][2]
    v = doc['vendor']['sd_menu']
    assert set(doc) == {'radio', 'layout', 'source', 'settings', 'qmb', 'other', 'vendor', 'unknown_hex'}
    assert v['prefix_hex'] == '83a9' and not v['tail'].get('zero') and set(v['settings_raw']) | set(v.get('function_raw', {}))
    assert doc['settings']['function']
    assert built['menu_empty'][2]['vendor']['sd_menu']['tail'] == {'length': 96805, 'zero': True}
    assert built['menu_unknown_bits'][2]['vendor']['sd_menu']['prefix_hex'] == '1234'
    assert built['menu_blocks'][2]['qmb'][1]['name'] == 'QMB 1' and built['menu_blocks'][2]['other']


def test_menu_tail_of_the_default_is_the_memlist_body(sd, built):
    data = built['menu_settings'][1]
    body = sd.codec.parse_file(data)['body']
    t = sd.region['ftx1_sd_body.tail']
    ml = sd.body_from_image('memlist', sd.build_image(built['menu_settings'][0]))
    assert body[t['offset']:] == ml[t['offset']:]


def test_unknown_hex_entries_use_image_offsets_and_region_names(built):
    unk = built['menu_unknown_bits'][2]['unknown_hex']
    assert [u['offset'] for u in unk] == sorted(u['offset'] for u in unk)
    names = {u['name'] for u in unk}
    assert {'qmb', 'text', 'tuner', 'band-select', 'menu-radio'} <= names
    assert all(u['offset'] >= 0x2C3D for u in unk)
    mem = built['memlist_empty'][2]['unknown_hex']
    assert all(0x2079 <= u['offset'] < 0x2C3D for u in mem)


def test_info_files(built):
    info = built['memlist_basic'][4]
    assert info['kind'] == 'memlist' and info['slots_used'] == {'normal': 3, 'pms': 2} and info['banner']['name'] == 'MemList'
    assert info['body'] == {'offset': 576, 'length': 101016, 'type': 0, 'version': 80}
    assert built['menu_empty'][4]['tail_zero'] is True and built['menu_settings'][4]['items_shown'] > 300


def test_case_text_is_made_up():
    c = sf.case_memlist_basic()
    c.mf.ch(7, 'ab1cd', 7000000)
    with pytest.raises(mf.GeneratorError):
        sf.Sd().build_case(c)


def test_unknown_menu_item_and_field_are_refused(sd):
    c = sf.case_menu_empty()
    c.settings['99-99-99'] = 1
    with pytest.raises(sf.SdError):
        sd.build_case(c)
    c = sf.case_menu_empty()
    c.other['other.nothing.here'] = 1
    with pytest.raises(sf.SdError):
        sd.build_case(c)


def test_menu_length_field_is_always_written(sd, built):
    for name in ('menu_empty', 'menu_settings', 'menu_blocks', 'menu_firmware', 'menu_unknown_bits'):
        c, data, doc = built[name][:3]
        assert doc['vendor']['sd_menu']['length_field_hex'] == '00001063', name
        lf = sd.region['ftx1_sd_body.length_field']
        body = sd.codec.parse_file(data)['body']
        assert body[lf['offset']:lf['offset'] + 4] == bytes.fromhex('00001063')
    # the source image held something else: the builder said so; the bytes are not listed as undecoded
    c = built['menu_firmware'][0]
    assert c.notes == ['length field: the image holds 12345678, written as 00001063']
    ranges = [(u['offset'], u['offset'] + u['length']) for u in built['menu_firmware'][2]['unknown_hex']]
    assert not any(a < 15405 and b > 15401 for a, b in ranges)
    assert any(a <= 15391 < b for a, b in ranges)                     # the older firmware's bytes stay listed


def test_menu_prefix_follows_the_model_word_of_the_image(sd, built):
    assert built['menu_firmware'][2]['vendor']['sd_menu']['prefix_hex'] == '6b5a'
    assert built['menu_settings'][2]['vendor']['sd_menu']['prefix_hex'] == '83a9'      # no model word in the image: the fallback
    img = bytearray(sd.image_size)
    assert sd.model_prefix(img) == bytes.fromhex('83a9')
    img[265], img[266] = 0xFF, 0x00
    assert sd.model_prefix(img) == bytes.fromhex('83a9')
    img[265], img[266] = 0xA9, 0x83
    assert sd.model_prefix(img) == bytes.fromhex('83a9')
    img[265], img[266] = 0x01, 0x02
    assert sd.model_prefix(img) == bytes([2, 1])
    assert sd.body_from_image('menu', bytes(img), prefix=b'\x07\x08')[16:18] == b'\x07\x08'
