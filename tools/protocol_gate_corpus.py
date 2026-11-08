"""Differential corpus for the protocol gate (SPEC R22): a fixed-seed set of random and mutated frames with the decision of
the reference gate (tools/protocol_gate.py) for each of them under several gate configurations.

`generate()` returns the bytes of conformance/protocol/gate_decisions.json. The Rust gate (crates/jayt-core, protocol::gate)
must make the same admit/refuse decision, and name the same admitting entry, for every frame and every configuration; the
integration test `protocol_gate` of jayt-core replays the file. tools/protocol_fixtures.py puts the file into the corpus, so
tools/make_fixtures.py regenerates and checks it like every other fixture.

Everything here is synthetic: the frames are built from the spec dictionary (command letters, keys, value rules) with made-up
data. Deterministic: only `random.Random(SEED)` methods that are stable across Python versions are used.
"""
from __future__ import annotations

import json
import random

import protocol_frames as pf
import protocol_gate as pg

SEED = 20261108
FTX1_FRAMES = 3600
FT3185_FRAMES = 1400
RAMP = 'ramp_7_3'     # the FT-3185 target image: byte i is (i * 7 + 3) mod 256


def target_image(size):
    return bytes((i * 7 + 3) & 0xFF for i in range(size))


# the gate configurations the corpus is evaluated under: (radio, path, opt-ins, has_target)
FTX1_CONFIGS = [
    ('ftx1', 'read', (), False),
    ('ftx1', 'read', ('cat_settings',), False),
    ('ftx1', 'read', ('p105',), False),
    ('ftx1', 'read', ('cat_settings', 'link_change', 'p105', 'rt_extra'), False),
    ('ftx1', 'write', (), False),
    ('ftx1', 'write', ('cat_settings',), False),
    ('ftx1', 'write', ('link_change',), False),
    ('ftx1', 'write', ('rt_extra',), False),
    ('ftx1', 'write', ('p105',), False),
    ('ftx1', 'write', ('cat_settings', 'link_change', 'p105', 'rt_extra'), False),
]
FT3185_CONFIGS = [
    ('ft3185', 'read', (), False),
    ('ft3185', 'read', (), True),
    ('ft3185', 'write', (), False),
    ('ft3185', 'write', (), True),
]


def _value_samples(item, rng):
    """A few valid and invalid value texts of one menu item (bytes)."""
    value, width = item['value'], pg._radio_width(item)
    out = []
    kind = value['type']
    if kind in ('int', 'code'):
        lo, hi = value['min'], value['max']
        fmt = ('%%+0%dd' if lo < 0 else '%%0%dd') % width
        out += [fmt % lo, fmt % hi, fmt % rng.randrange(lo, hi + 1), fmt % (hi + 1), fmt % (lo - 1), str(rng.randrange(0, 10 ** width))]
    elif kind == 'enum':
        codes = [v['code'] for v in value['values']]
        out += ['%0*d' % (width, c) for c in codes[:3]] + ['%0*d' % (width, rng.randrange(0, 10 ** width))]
    else:
        out += ['A' * width, 'A' * (width + 1), '\x00' * width, 'AB;C', 'ab' + '\x00' * max(0, width - 2)]
    return [v.encode('latin-1') for v in out]


def _mutate(rng, frame):
    b = bytearray(frame)
    for _ in range(rng.randrange(1, 4)):
        op = rng.randrange(7)
        if op == 0 and b:
            b[rng.randrange(len(b))] = rng.randrange(256)
        elif op == 1:
            b.insert(rng.randrange(len(b) + 1), rng.randrange(256))
        elif op == 2 and b:
            del b[rng.randrange(len(b))]
        elif op == 3 and b:
            b[rng.randrange(len(b))] ^= 1 << rng.randrange(8)
        elif op == 4:
            b = b[:rng.randrange(len(b) + 1)]
        elif op == 5:
            b += bytes(rng.randrange(256) for _ in range(rng.randrange(1, 4)))
        elif op == 6 and len(b) > 3:
            i = rng.randrange(len(b) - 1)
            b[i], b[i + 1] = b[i + 1], b[i]
    return bytes(b)


def _fix_sum(frame, drop=1):
    """The frame with its last byte (drop=1) or the BCC before the terminator (drop=2) made right."""
    b = bytearray(frame)
    if len(b) > drop:
        b[-drop] = sum(b[:-drop]) & 0xFF
    return bytes(b)


def ftx1_seeds(rng):
    sp = pf.Ftx1Spec()
    d = sp.doc
    entry = {e['id']: e for e in d['read_allowlist'] + d['write_set']}
    menu = json.loads((pg.SPEC_DIR / 'menu_ftx1.json').read_text(encoding='utf-8'))
    items = {pg._radio_key(i): i for i in menu['items'] + menu.get('vendor_items', [])}
    seeds = [b'ID;', b'PS9;', b'DGDP;', b'VX1;', b'TX1;', sp.a1_request, sp.a2_request]
    seeds += [('VE%d;' % u).encode() for u in range(7)]
    seeds += [f.encode('latin-1') for f in entry['R6']['match']['frames']]
    seeds += [b'PS0;', b'MW001;', b'FA014250000;', b'PL000;', b'PR10;', b'KM1;', b'KM1N0CALL;']
    seeds += [s.encode() for s in ('DA00101810;', 'PL001;', 'AO100;', 'KR1;', 'KS030;', 'KP40;', 'SD10;', 'SS0050000;', 'SS03A0000;',
                                   'SS0620000;', 'VX0;', 'VG050;', 'VD08;', 'KM4 some text;')]
    keys = sorted(entry['R5']['match']['keys']) + sorted(sp.p105_keys)
    for k in keys:
        seeds.append(('EX%s;' % k.replace('-', '')).encode())
    for k in sorted(sp.w3_keys):
        item = items.get(k)
        if item is None:
            continue
        for v in _value_samples(item, rng)[:3]:
            seeds.append(('EX%s' % k.replace('-', '')).encode() + v + b';')
    for k in ('05-01-01', '05-03-01', '06-01-09', '08-04-07', '08-06-03', '03-01-05', '03-01-06', '03-01-07'):
        for v in (b'', b'1', b'+010', b'0', b'ABC'):
            seeds.append(('EX%s' % k.replace('-', '')).encode() + v + b';')
    for addr, n, key in ((0, 1024, 0x30), (0x70D6, 1024, 0xEE), (0x1F400, 1024, 0x30), (0x1F7FF, 1, 0xFF), (5, 1, 0), (0x1F800, 1, 0x30),
                         (0, 0, 0x30), (0, 1025, 0x30), (0xFFFFFF, 1, 1)):
        seeds.append(sp.a0r_request(addr, n, key))
    for region in sp.regions.values():
        for addr in (region['start'], region['end'] - 1, region['start'] - 1, region['end'] - 2):
            for n in (1, 2, 16):
                seeds.append(sp.a0w_request(addr, bytes(rng.randrange(256) for _ in range(n)), rng.randrange(256)))
    seeds.append(sp.a0w_request(0x70D6, bytes(1024), 0x31))
    seeds.append(sp.a0w_request(0x70D6, bytes(5), 0x31)[:-1])
    seeds.append(pf.keyed_frame(sp.a0w, 0x31, (0x70D6).to_bytes(3, 'big') + (5).to_bytes(2, 'big') + bytes(5) + b'\x01' + bytes(1018)))
    seeds.append(pf.keyed_frame(sp.a0w, 0x31, (0x70D6).to_bytes(3, 'big') + (1025).to_bytes(2, 'big') + bytes(1024)))
    seeds.append(sp.a0w_ack(0x30))
    return seeds


def frames_ftx1(rng):
    seeds = ftx1_seeds(rng)
    frames = list(seeds)
    long_frames = 0
    while len(frames) < FTX1_FRAMES:
        r = rng.random()
        if r < 0.08:
            frames.append(bytes(rng.randrange(256) for _ in range(rng.randrange(0, 16))))
            continue
        seed = seeds[rng.randrange(len(seeds))]
        if len(seed) > 100:
            long_frames += 1
            if long_frames > 140:
                continue
        frame = _mutate(rng, seed)
        if frame[:2] == b'A0' and rng.random() < 0.3:     # often restore the BCC, so that the mutation reaches the block rules
            frame = _fix_sum(frame, 2)
        frames.append(frame)
    return frames


def frames_ft3185(rng, size):
    t = target_image(size)
    ft = pf.Ft3185Spec()

    def hd(addr, n):
        return ft.host_data(addr, t[addr:addr + n])
    seeds = [ft.ack, ft.start, ft.end, ft.request(0x30, 0x20), pf.Ft3185Spec.data_frame(0x30, t[0x30:0x40]), ft.ack + ft.ack]
    for addr, n in ((0, 16), (0x30, 32), (0x30, 64), (0x30, 1), (0x0F, 1), (0x10, 16), (0x20, 16), (0x2F, 1), (0x2E, 2), (0x30, 65),
                    (size - 1, 1), (size - 7, 7), (size - 64, 64), (0x1000, 24)):
        seeds.append(hd(addr, n))
    seeds.append(ft.host_data(0x30, bytes(32)))
    seeds.append(ft.host_data(size, b'\x00'))
    seeds.append(ft.host_data(size - 1, t[size - 1:] + b'\x00'))
    seeds.append(ft.host_data(0x30, b''))
    seeds.append(ft.host_data(0xFFFF, b'\x00'))
    frames = list(seeds)
    while len(frames) < FT3185_FRAMES:
        r = rng.random()
        if r < 0.1:
            frames.append(bytes(rng.randrange(256) for _ in range(rng.randrange(0, 12))))
        elif r < 0.5:                  # a data frame of random address and length, data from the target or not
            addr = rng.randrange(0, size + 8)
            n = rng.randrange(0, 80)
            data = t[addr:addr + n] if rng.random() < 0.7 else bytes(rng.randrange(256) for _ in range(n))
            frames.append(ft.host_data(addr, data))
        else:
            frame = _mutate(rng, seeds[rng.randrange(len(seeds))])
            if rng.random() < 0.5:
                frame = _fix_sum(frame)
            frames.append(frame)
    return frames


def decisions(radio, frames, configs, size=None):
    gates = []
    for r, path, opts, has_target in configs:
        target = target_image(size) if has_target else None
        gates.append(pg.Gate.load(r, path, frozenset(opts), target))
    out = []
    for f in frames:
        row = []
        for g in gates:
            try:
                row.append(g.check(f))
            except pg.Refused:
                row.append(None)
        out.append(row)
    return out


def config_doc(configs):
    return [{'path': path, 'opt_ins': list(opts), 'target': RAMP if has_target else None} for _, path, opts, has_target in configs]


def generate():
    rng = random.Random(SEED)
    ft = pf.Ft3185Spec()
    ftx1_frames = frames_ftx1(rng)
    ft_frames = frames_ft3185(rng, ft.image_size)
    sections = {}
    for radio, frames, configs, size in (('ftx1', ftx1_frames, FTX1_CONFIGS, None), ('ft3185', ft_frames, FT3185_CONFIGS, ft.image_size)):
        sections[radio] = {'configs': config_doc(configs), 'frames': [{'hex': f.hex(), 'admit': row}
                                                                      for f, row in zip(frames, decisions(radio, frames, configs, size))]}
    head = {
        'doc': 'Differential corpus of the protocol gate: fixed-seed random and mutated frames with the id of the entry the reference '
               'gate (tools/protocol_gate.py) admits each of them under, or null, for every configuration of the radio. A target '
               'named ramp_7_3 is the image whose byte i is (i * 7 + 3) mod 256. Generated by tools/protocol_gate_corpus.py.',
        'seed': SEED,
        'target_recipe': {RAMP: 'byte i = (i * 7 + 3) mod 256, image size of the radio'},
    }
    lines = ['{']
    for k, v in head.items():
        lines.append('  %s: %s,' % (json.dumps(k), json.dumps(v)))
    for n, (radio, sec) in enumerate(sections.items()):
        lines.append('  %s: {' % json.dumps(radio))
        lines.append('    "configs": %s,' % json.dumps(sec['configs']))
        lines.append('    "frames": [')
        lines.append(',\n'.join('      ' + json.dumps(f) for f in sec['frames']))
        lines.append('    ]')
        lines.append('  }' + (',' if n == 0 else ''))
    lines.append('}')
    return ('\n'.join(lines) + '\n').encode('utf-8')
