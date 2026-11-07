"""Unit tier for the descriptive sections of spec/dictionary/protocol_*.json (link, frames, commands, address_map, sequences).

Data-free and fast. The matcher below is a test-side implementation of SPEC R5's matching rules, written only to prove that the
sequences describe nothing the safety lists would refuse; the real gate is a separate module. It never reads anything but the
dictionary files.
"""
import json
import pathlib
import re

import pytest

ROOT = pathlib.Path(__file__).resolve().parents[2]
RADIOS = ['ftx1', 'ft3185']


def load(radio):
    return json.loads((ROOT / 'spec' / 'dictionary' / ('protocol_%s.json' % radio)).read_text(encoding='utf-8'))


# ---------------------------------------------------------------- test-side matcher
def unkey(frame, start, n, key):
    return [(b - key) & 255 for b in frame[start:start + n]]


def block_frame(letter, addr, length, key, padded):
    """A0R request (padded False) or A0W request (padded True: data zero-padded to 1024 before keying)."""
    payload = [(addr >> 16) & 255, (addr >> 8) & 255, addr & 255, (length >> 8) & 255, length & 255]
    if padded:
        payload += [0] * 1024
    body = b'A0' + letter.encode() + bytes([key]) + bytes((b + key) & 255 for b in payload)
    return body + bytes([sum(body) & 255]) + b';'


def example_bytes(match, ex):
    if isinstance(ex, dict):
        return block_frame('R' if match['kind'] == 'block_read' else 'W', ex['addr'], ex['len'], ex['key'], match['kind'] == 'block_write')
    if match['kind'] in ('literal_hex', 'clone_data'):
        return bytes.fromhex(ex)
    return ex.encode('latin-1')


def in_regions(regions, addr, length, opt_ins):
    for r in regions:
        if r.get('opt_in') and r['opt_in'] not in opt_ins:
            continue
        if r['start'] <= addr and addr + length <= r['end']:
            return True
    return False


def admits(match, frame, opt_ins=()):
    """True when the entry's match admits the whole frame (exact; a prefix, a trailing byte or a second frame is refused)."""
    k = match['kind']
    text = frame.decode('latin-1')
    if k == 'literal':
        return text in match['frames']
    if k == 'literal_hex':
        return frame in [bytes.fromhex(f) for f in match['frames']]
    if k == 'regex':
        return re.fullmatch(match['pattern'], text) is not None
    if k == 'ex_read':
        mm = re.fullmatch(r'EX(\d\d)(\d\d)(\d\d);', text)
        return bool(mm) and '-'.join(mm.groups()) in match['keys']
    if k == 'ex_set':
        mm = re.fullmatch(r'EX(\d\d)(\d\d)(\d\d)([^;]+);', text, re.S)
        if not mm:
            return False
        key = '-'.join(mm.groups()[:3])
        if key not in match['keys']:
            return False
        for g in match.get('gated_keys', []):
            if key in g['keys'] and g['opt_in'] not in opt_ins:
                return False
        return True
    if k == 'set_forms':
        return any(re.fullmatch(f['pattern'], text) for f in match['forms'])
    if k in ('block_read', 'block_write'):
        if len(frame) != match['frame_size'] or frame[:3] != b'A0' + (b'R' if k == 'block_read' else b'W') or frame[-1:] != b';':
            return False
        if sum(frame[:-2]) & 255 != frame[-2]:
            return False
        key = frame[3]
        a = unkey(frame, 4, 5, key)
        addr, length = (a[0] << 16) | (a[1] << 8) | a[2], (a[3] << 8) | a[4]
        if not match['min_len'] <= length <= match['max_len']:
            return False
        if k == 'block_read':
            return addr + length <= match['end_limit']
        return in_regions(match['regions'], addr, length, opt_ins)
    if k == 'clone_data':
        if len(frame) < 6 or frame[0] != 0x52 or frame[1] != len(frame) - 2 or sum(frame[:-1]) & 255 != frame[-1]:
            return False
        n = len(frame) - 5
        addr = (frame[2] << 8) | frame[3]
        if not 1 <= n <= match['max_len'] or addr + n > match['image_size']:
            return False
        return not any(addr < f['end'] and f['start'] < addr + n for f in match['forbidden'])
    raise AssertionError('unknown match kind %r' % k)


# ---------------------------------------------------------------- walking the sequences
def walk(steps):
    for s in steps:
        yield s
        if 'repeat' in s:
            yield from walk(s['repeat']['steps'])


def entries(d):
    return {e['id']: e for e in d['read_allowlist'] + d['write_set']}


@pytest.fixture(scope='module', params=RADIOS)
def proto(request):
    return load(request.param)


def test_shape(proto):
    assert proto['link'] and proto['frames'] and proto['commands'] and proto['address_map'] and proto['sequences']
    assert len({c['code'] for c in proto['commands']}) == len(proto['commands'])
    assert len({s['key'] for s in proto['sequences']}) == len(proto['sequences'])
    assert len({f['key'] for f in proto['frames']}) == len(proto['frames'])


def test_every_sequence_command_is_in_the_command_table(proto):
    codes = {c['code'] for c in proto['commands']}
    for seq in proto['sequences']:
        for st in walk(seq['steps']):
            for op in ('send', 'expect'):
                if op in st:
                    assert st[op]['command'] in codes, (seq['key'], st[op]['command'])


def test_command_entry_references_exist(proto):
    ents = entries(proto)
    deny = {e['id'] for e in proto['deny']}
    for c in proto['commands']:
        for r in c.get('read_entries', []):
            assert r in {i for i in ents if i[0] == 'R'}, (c['code'], r)
        for w in c.get('write_entries', []):
            assert w in {i for i in ents if i[0] == 'W'}, (c['code'], w)
        for x in c.get('deny_entries', []):
            assert x in deny, (c['code'], x)
    for row in proto['address_map']:
        assert row['start'] < row['end']
        if 'write_entry' in row:
            assert row['write_entry'] in ents


def test_documented_commands_are_flagged(proto):
    cmds = proto['commands']
    if proto['radio'] == 'FTX-1':
        doc = [c for c in cmds if c['documented']]
        assert len(doc) == 89 and all('flags' in c for c in doc)
        for code in ('A0R', 'A0W', 'A1', 'A2', 'PS9', 'DGDP'):
            assert not next(c for c in cmds if c['code'] == code)['documented']
        assert next(c for c in cmds if c['code'] == 'PS')['documented']


def test_jayt_sends_only_admitted_frames(proto):
    ents = entries(proto)
    checked = 0
    for seq in proto['sequences']:
        if seq['program'] != 'jayt':
            continue
        table = {c['code']: c for c in proto['commands']}
        for st in walk(seq['steps']):
            if 'send' not in st:
                continue
            s = st['send']
            assert 'entry' in s and s.get('examples'), (seq['key'], s['command'])
            e = ents[s['entry']]
            if seq['direction'] == 'read':
                assert s['entry'].startswith('R'), (seq['key'], s['entry'], 'a read sequence sends only read_allowlist frames')
            # the command is the one the entry belongs to
            listed = table[s['command']].get('read_entries', []) + table[s['command']].get('write_entries', [])
            assert s['entry'] in listed, (seq['key'], s['command'], s['entry'])
            # the step's opt-in is the entry's
            assert s.get('opt_in') == e.get('opt_in'), (seq['key'], s['entry'])
            opt = {s['opt_in']} if s.get('opt_in') else set()
            for ex in s['examples']:
                frame = example_bytes(e['match'], ex)
                assert admits(e['match'], frame, opt), (seq['key'], s['entry'], ex if isinstance(ex, dict) else ex[:40])
                checked += 1
    assert checked >= 5


def test_matcher_refuses_neighbours():
    d = load('ftx1')
    e = entries(d)
    for frame in (b'ID;;', b'ID', b'id;', b'VE6;', b'VE0 ;', b'PS9;', b'FA;', b'A1;', b'', b'EX0102031;', b'EX010203', b'EX050101;', b'DA;'):
        assert not admits(e['R1']['match'], frame) or frame == b'ID;'
        assert not admits(e['R2']['match'], frame) or frame in (b'VE0;',)
    assert not admits(e['R5']['match'], b'EX050101;')
    assert admits(e['R7']['match'], b'EX050101;') and not admits(e['R7']['match'], b'EX050301;')
    assert not admits(e['R4']['match'], block_frame('R', 0x1F800, 1, 48, False))
    assert not admits(e['R4']['match'], block_frame('R', 0, 1025, 48, False))
    assert not admits(e['R4']['match'], block_frame('R', 0, 0, 48, False))
    assert admits(e['R4']['match'], block_frame('R', 0x1F400, 1024, 48, False))
    bad = bytearray(block_frame('R', 0, 1024, 48, False))
    bad[-2] ^= 1
    assert not admits(e['R4']['match'], bytes(bad))
    assert admits(e['W1']['match'], block_frame('W', 28886, 1024, 7, True))
    assert not admits(e['W1']['match'], block_frame('W', 0, 1024, 7, True))
    assert not admits(e['W1']['match'], block_frame('W', 10400, 1024, 7, True))       # straddles two regions
    assert not admits(e['W1']['match'], block_frame('W', 8283, 30, 7, True))           # rt_extra without its opt-in
    assert admits(e['W1']['match'], block_frame('W', 8283, 30, 7, True), {'rt_extra'})
    assert not admits(e['W3']['match'], b'EX0501011;')
    assert not admits(e['W3']['match'], b'EX0301051;')
    assert admits(e['W3']['match'], b'EX0301051;', {'link_change'})
    assert not admits(e['W4']['match'], b'VX1;') and not admits(e['W4']['match'], b'PL000;') and not admits(e['W4']['match'], b'KM1;')
    c = load('ft3185')
    w = entries(c)
    assert not admits(w['W2']['match'], bytes.fromhex('52 08 00 10 00 01 02 03 04 6c'))   # touches the never-transferred bytes
    assert not admits(w['R1']['match'], b'\x06\x01\x07\x00')


def test_block_example_keys_vary():
    # the examples exercise more than one key, including the radio-style random ones
    d = load('ftx1')
    keys = set()
    for seq in d['sequences']:
        for st in walk(seq['steps']):
            for ex in st.get('send', {}).get('examples', []):
                if isinstance(ex, dict):
                    keys.add(ex['key'])
    assert len(keys) >= 3
