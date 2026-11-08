"""Unit tier for tools/protocol_gate.py: data-free proof that a frame outside the approved lists never
reaches a transport. The expectations here are written out independently of the module (and from the
fact sheet of the approved lists); the gate itself reads only spec/dictionary/protocol_<radio>.json."""
import itertools
import json
import pathlib
import random
import re
import sys

import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import protocol_gate as pg  # noqa: E402
from protocol_gate import Gate, Link, Refused  # noqa: E402

REPO = pathlib.Path(__file__).resolve().parents[2]


def load(name):
    return json.loads((REPO / 'spec' / 'dictionary' / name).read_text(encoding='utf-8'))


PROTO = load('protocol_ftx1.json')
MENU = load('menu_ftx1.json')
ALL_OPT = frozenset(o['key'] for o in PROTO['opt_ins'])
NONE = frozenset()
CAT = frozenset({'cat_settings'})
P105 = frozenset({'p105'})
RT_EXTRA = frozenset({'rt_extra'})
LINK = frozenset({'link_change'})


def entry(listname, eid):
    return next(e for e in PROTO[listname] if e['id'] == eid)


R5_KEYS = frozenset(entry('read_allowlist', 'R5')['match']['keys'])
R7_KEYS = frozenset(entry('read_allowlist', 'R7')['match']['keys'])
W3_KEYS = frozenset(entry('write_set', 'W3')['match']['keys'])
TEN_P105 = ['050101', '050102', '050103', '050104', '050105', '050106', '050107', '050201', '050202', '050203']

CAT_READS = ['DA;', 'PL;', 'PR1;', 'AO;', 'KM1;', 'KM2;', 'KM3;', 'KM4;', 'KM5;', 'KR;', 'KS;', 'KP;', 'SD;',
             'SS00;', 'SS01;', 'SS02;', 'SS03;', 'SS05;', 'SS06;', 'VX;', 'VG;', 'VD;']
CAT_SETS = ['DA00101810;', 'DA00000020;', 'PL001;', 'PL100;', 'AO100;', 'AO001;', 'KR0;', 'KR1;', 'KS004;', 'KS060;',
            'KS020;', 'KP00;', 'KP75;', 'KP40;', 'SD00;', 'SD33;', 'SD04;', 'SS0050000;', 'SS0140000;', 'SS0210000;',
            'SS03A0000;', 'SS0590000;', 'SS06A0000;', 'SS0620000;', 'VX0;', 'VG000;', 'VG050;', 'VG100;', 'VD08;',
            'VD33;', 'KM1N0CALL;', 'KM4 some text;', 'KM5' + 'x' * 50 + ';']
CAT_SETS_REFUSED = ['PR10;', 'PR11;', 'PR1;;', 'PR12;', 'VX1;', 'PL000;', 'PL101;', 'AO000;', 'AO101;', 'KR2;',
                    'KS003;', 'KS061;', 'KP76;', 'SD34;', 'DA0010;', 'DA00210000;', 'DA00001021;', 'SS04;', 'SS0400000;',
                    'SS0450000;', 'SS0700000;', 'SS04+0050;', 'SS0060000;', 'SS0150000;', 'SS0220000;', 'SS0510000;',
                    'SS0630000;', 'VG101;', 'VD34;', 'PR;', 'KM;', 'KM0;', 'KM6;', 'KM60;', 'KM1' + 'x' * 51 + ';',
                    'KM1a;b;', 'KM1\x01;', 'KM1\x7f;', 'KY1;', 'KYabc;', 'VX;;', 'vx;', 'kr0;', 'KR0', 'KR0;;',
                    'KM1\xe9;']


def keyed(cmd, key, payload):
    body = cmd + bytes([key]) + bytes((b + key) & 0xFF for b in payload)
    body += bytes([sum(body) & 0xFF])
    return body + b';'


def a0r(addr, n, key=0x30):
    return keyed(b'A0R', key, addr.to_bytes(3, 'big') + n.to_bytes(2, 'big'))


def a0w(addr, data, key=0x31, padded=True, header=b'A0W'):
    payload = addr.to_bytes(3, 'big') + len(data).to_bytes(2, 'big') + data
    if padded:
        payload += bytes(1024 - len(data))
    return keyed(header, key, payload)


def ex(key, value=''):
    return ('EX' + key.replace('-', '') + value + ';').encode('latin-1')


@pytest.fixture(scope='module')
def gates():
    g = {}
    for path in ('read', 'write'):
        for r in range(len(ALL_OPT) + 1):
            for combo in itertools.combinations(sorted(ALL_OPT), r):
                g[(path, frozenset(combo))] = Gate.load('ftx1', path, frozenset(combo))
    return g


def admitted(gate, frame):
    try:
        return gate.check(frame)
    except Refused:
        return None


# ---- independent derivation of the item rules from the menu -------------------------------------------------

def menu_items():
    return MENU['items'] + MENU['vendor_items']


def radio_key(it):
    if 'key' in it.get('radio', {}):
        return it['radio']['key']
    n = it.get('numbering')
    return n['program_key'] if n and n['radio'] == 'program_key' else it['key']


def radio_width(it):
    if 'cat_width' in it.get('radio', {}):
        return it['radio']['cat_width']
    if 'digits' in it:
        return it['digits']
    v = it.get('value', {})
    return v.get('chars') if v.get('type') == 'text' else None


def item_by_key():
    return {radio_key(it): it for it in menu_items()}


# ---- read path: the fact-sheet lists -------------------------------------------------------------------------

def test_read_allowed_forms(gates):
    g = gates[('read', NONE)]
    cases = {b'ID;': 'R1', b'VE0;': 'R2', b'VE3;': 'R2', b'VE5;': 'R2', bytes.fromhex('4131723b'): 'R3',
             bytes.fromhex('4132733b'): 'R3', ex('01-02-03'): 'R5', a0r(0, 1024): 'R4',
             a0r(0x70D6, 1024, key=0xEE): 'R4', a0r(0x1F400, 1024): 'R4', a0r(0x1F7FF, 1): 'R4',
             a0r(0x1F800 - 1024, 1024, key=0): 'R4', a0r(5, 1, key=0xFF): 'R4'}
    for frame, eid in cases.items():
        assert g.check(frame) == eid, frame
        assert g.check(bytearray(frame)) == eid
    assert a0r(0, 1024) == bytes.fromhex('41 30 52 30 30 30 30 34 30 e7 3b')   # byte-exact example of the fact sheet


def test_read_refused_forms(gates):
    refused = [b'', b'ID', b'ID0;', b'IDX;', b'VE;', b'VE6;', b'VE0 ;', b'VE0;;', b'ID;ID;', b'PS0;', b'PS1;',
               b'PS9;', b'PS;', b'FA014250000;', b'FA;', b'MR001;', b'MW001;', b'MT001;', b'TX1;', b'DGDP;',
               b'EX0102031;', b'EX010203-05;', b'EX01020;', b'EX0102;', b'EX010203', b'ex010203;', b'A1;', b'A2;',
               b'A1\x00;', b'A2\x72;', b'A0W', b'A0R', b'A0R;', b'ID;\n', b'\nID;', b'ID; ', b'id;', b'VE0;\x00',
               b'EX010203;;', b'EX010203;ID;', b'EX01020\xb2;', bytes.fromhex('41317200'),
               bytes.fromhex('4131723b3b'), bytes.fromhex('4131723b00'),
               a0w(0x70D6, bytes(5)), a0w(0x70D6, bytes(5), padded=False), a0r(0x1F800, 1), a0r(0x1F7FF, 2),
               a0r(0, 1025), a0r(0, 0), a0r(0x1F400, 1024 + 1), a0r(0xFFFFFF, 1), a0r(0, 1024) + b'ID;',
               a0r(0, 1024)[:-1], a0r(0, 1024)[:-1] + b'X', bytes([0x41, 0x30, 0x52]) + a0r(0, 1024)[3:-2] + b'\x00;',
               a0r(0, 1024)[:-2] + bytes([(a0r(0, 1024)[-2] + 1) & 255, 0x3B]), b'A0r' + a0r(0, 1)[3:],
               a0r(0, 1)[:3] + a0r(0, 1)[3:] + b'\x00', a0r(0, 1)[:-1] + b'\x00', a0r(0, 1) + a0r(0, 1)]
    for p, opts in (('read', NONE), ('read', ALL_OPT), ('write', NONE), ('write', ALL_OPT)):
        # the write path admits PS9; and the write forms; everything else in this list is refused on every path
        for frame in refused:
            if p == 'write' and frame == b'PS9;':
                continue
            if p == 'write' and frame in (a0w(0x70D6, bytes(5)), b'EX010203-05;'):   # valid write forms
                continue
            assert admitted(gates[(p, opts)], frame) is None, (p, frame)


def test_only_bytes_and_bytearray(gates):
    class FakeBytes(bytes):
        def __eq__(self, other):
            return True

        __hash__ = bytes.__hash__

    for p in ('read', 'write'):
        g = gates[(p, ALL_OPT)]
        for bad in ('ID;', None, 3, 0, [b'ID;'], (b'ID;',), memoryview(b'ID;'), FakeBytes(b'ID;'), b'ID;'.decode()):
            with pytest.raises(Refused):
                g.check(bad)
        assert g.check(bytearray(b'ID;')) == 'R1'
        assert g.check(memoryview(b'ID;').tobytes()) == 'R1'


def test_p105_reads(gates):
    for opts in (NONE, CAT, LINK, RT_EXTRA, CAT | LINK | RT_EXTRA):
        g = gates[('read', opts)]
        assert [k for k in range(10000) if admitted(g, ex('05-%02d-%02d' % divmod(k, 100)))] == []
    g = gates[('read', P105)]
    got = ['%02d%02d%02d' % (5, *divmod(k, 100)) for k in range(10000) if admitted(g, ex('05-%02d-%02d' % divmod(k, 100)))]
    assert got == TEN_P105
    assert all(admitted(g, ex('05-%s-%s' % (k[2:4], k[4:6]))) == 'R7' for k in TEN_P105)
    assert R7_KEYS == {'05-%s-%s' % (k[2:4], k[4:6]) for k in TEN_P105}
    for k in ('050301', '050401', '050501', '050601', '050602', '050603', '050701', '050108', '050204', '050502'):
        assert admitted(g, ex('05-%s-%s' % (k[2:4], k[4:6]))) is None


def test_p105_never_on_write_path(gates):
    for opts in gates:
        if opts[0] != 'write':
            continue
        g = gates[opts]
        assert admitted(g, ex('05-01-01')) is None
        assert admitted(g, ex('05-02-03')) is None
    g = gates[('write', ALL_OPT)]
    assert [k for k in range(10000) if admitted(g, ex('05-%02d-%02d' % divmod(k, 100)))] == []


def test_every_ex05_set_refused_on_every_path_and_combo(gates):
    # all 10,000 keys on the most open gate of each path, a spread of keys on every other combination
    for p in ('read', 'write'):
        g = gates[(p, ALL_OPT)]
        for k in range(10000):
            key = '05-%02d-%02d' % divmod(k, 100)
            for value in ('1', '+010', 'A', '0'):
                assert admitted(g, ex(key, value)) is None, (p, key, value)
    sample = [k for k in range(0, 10000, 37)] + [int(k[2:]) for k in TEN_P105] + [301, 401, 501, 601, 602, 603, 701]
    for (p, opts), g in gates.items():
        for k in sample:
            key = '05-%02d-%02d' % divmod(k, 100)
            for value in ('1', '+010', 'ABC'):
                assert admitted(g, ex(key, value)) is None, (p, sorted(opts), key, value)


def test_manual_key_variants_refused(gates):
    manual = ['06-01-09', '08-04-07'] + ['08-06-%02d' % i for i in range(1, 10)]
    for k in manual:
        assert k not in R5_KEYS and k not in W3_KEYS
        for (p, opts), g in gates.items():
            assert admitted(g, ex(k)) is None, (p, k)
            for v in ('1', 'ABC', '000001'):
                assert admitted(g, ex(k, v)) is None, (p, k, v)
    # the radio's own keys are admitted as reads, and their set forms only with a valid value
    for k in ['06-01-06', '08-04-05'] + ['08-05-%02d' % i for i in range(1, 10)]:
        assert admitted(gates[('read', NONE)], ex(k)) == 'R5'
        assert admitted(gates[('read', ALL_OPT)], ex(k, 'ABC')) is None
        assert admitted(gates[('write', ALL_OPT)], ex(k, 'AB;C')) is None


def test_read_key_set_equals_the_menu_derivation():
    # R5: items with a value and a radio width, radio key, no P1 05
    derived = set()
    for it in menu_items():
        k = radio_key(it)
        v = it.get('value')
        if k.startswith('05-') or not v or v.get('type') == 'unspecified' or not radio_width(it):
            continue
        derived.add(k)
    assert R5_KEYS == derived, (sorted(R5_KEYS - derived), sorted(derived - R5_KEYS))
    assert len(R5_KEYS) == 402
    # W3: the items RT sends, radio key, no P1 05
    derived = {radio_key(it) for it in menu_items() if 'rt' in it['programs'].get('sent_by', [])
               and not radio_key(it).startswith('05-')}
    assert W3_KEYS == derived, (sorted(W3_KEYS - derived), sorted(derived - W3_KEYS))
    assert len(W3_KEYS) == 384
    assert not any(k.startswith('05-') for k in R5_KEYS | W3_KEYS)
    assert W3_KEYS <= R5_KEYS | {'03-01-05'}   # every writable item can also be read back, bar none seen
    keys_by_radio = [radio_key(it) for it in menu_items()]
    assert len(keys_by_radio) == len(set(keys_by_radio))   # a radio key names one item


def test_every_read_key_is_admitted_and_nothing_else_in_the_key_space(gates):
    g = gates[('read', NONE)]
    got = {'%02d-%02d-%02d' % (a, b, c) for a in range(0, 13) for b in range(0, 10) for c in range(0, 40)
           if admitted(g, ex('%02d-%02d-%02d' % (a, b, c)))}
    assert got == R5_KEYS | {k for k in got if False}   # p105 keys are not in the 13 x 10 x 40 space below 05
    assert got == {k for k in R5_KEYS if int(k[:2]) < 13 and int(k[3:5]) < 10 and int(k[6:]) < 40}


# ---- write path: A0W -----------------------------------------------------------------------------------------

def test_block_write(gates):
    g = gates[('write', NONE)]
    ok = [(0x70D6, 1024), (0x70D6, 1), (0x28C0, 445), (0x1F7F3 - 1024, 1024), (0x1F7F3 - 1, 1), (0x2079, 1024),
          (0x2A7D, 448), (0x2A7D, 1), (0x2C3D - 1, 1)]
    for addr, n in ok:
        data = bytes((addr + i) & 255 for i in range(n))
        assert g.check(a0w(addr, data)) == 'W1', (addr, n)
        assert g.check(a0w(addr, data, key=0xFF)) == 'W1'
        assert len(a0w(addr, data)) == 1035
    bad = {
        'start of image': a0w(0x0000, bytes(16)),
        'between regions': a0w(0x32B1, bytes(16)),
        'before MEM-CH': a0w(0x70D6 - 1, bytes(2)),
        'crossing image end': a0w(0x1F7F0, bytes(16)),
        'past image end': a0w(0x1F7F3, bytes(1)),
        'straddles two adjacent regions': a0w(0x28C0 - 10, bytes(20)),
        'straddles HOME/PMG': a0w(0x2A7D - 1, bytes(2)),
        'straddles into the gap': a0w(0x2C3D - 1, bytes(2)),
        'zero length': a0w(0x70D6, b''),
        'too long': keyed(b'A0W', 0x31, (0x70D6).to_bytes(3, 'big') + (1025).to_bytes(2, 'big') + bytes(1024)),
        'unpadded': a0w(0x70D6, bytes(5), padded=False),
        'non-zero padding': keyed(b'A0W', 0x31, (0x70D6).to_bytes(3, 'big') + (5).to_bytes(2, 'big') + bytes(5)
                                   + b'\x01' + bytes(1018)),
        'ack-sized': keyed(b'A0W', 0x31, b'\x06'),
        'read header': a0w(0x70D6, bytes(5), header=b'A0R'),
        'other header': a0w(0x70D6, bytes(5), header=b'A1W'),
    }
    flipped = bytearray(a0w(0x70D6, bytes(5)))
    flipped[-2] ^= 1
    bad['flipped BCC'] = bytes(flipped)
    nosemi = a0w(0x70D6, bytes(5))[:-1]
    bad['no terminator'] = nosemi
    bad['trailing byte'] = a0w(0x70D6, bytes(5)) + b'\x00'
    bad['two frames'] = a0w(0x70D6, bytes(5)) + a0w(0x70D6, bytes(5))
    for name, frame in bad.items():
        for opts in (NONE, ALL_OPT):
            assert admitted(gates[('write', opts)], frame) is None, name
        assert admitted(gates[('read', ALL_OPT)], frame) is None, name


def test_block_write_never_on_read_path(gates):
    for opts in (NONE, ALL_OPT):
        assert admitted(gates[('read', opts)], a0w(0x70D6, bytes(5))) is None


def test_rt_extra_ranges_only_with_the_opt_in(gates):
    for addr, n in ((0x205B, 0x2079 - 0x205B), (0x205B, 1), (0x2C3D, 0x2CC0 - 0x2C3D), (0x2CC0 - 1, 1)):
        frame = a0w(addr, bytes(n))
        for opts in (NONE, CAT, P105, LINK):
            assert admitted(gates[('write', opts)], frame) is None, (addr, n)
        for opts in (RT_EXTRA, ALL_OPT):
            assert gates[('write', opts)].check(frame) == 'W1'
        assert admitted(gates[('read', ALL_OPT)], frame) is None
    # still outside even with the opt-in
    for addr, n in ((0x205B - 1, 2), (0x2CC0 - 1, 2), (0x2079 - 1, 2)):
        assert admitted(gates[('write', ALL_OPT)], a0w(addr, bytes(n))) is None, (addr, n)


# ---- write path: PS9 and the rest ----------------------------------------------------------------------------

def test_power_command(gates):
    assert gates[('write', NONE)].check(b'PS9;') == 'W2'
    assert gates[('write', ALL_OPT)].check(b'PS9;') == 'W2'
    for p, opts in (('read', NONE), ('read', ALL_OPT)):
        assert admitted(gates[(p, opts)], b'PS9;') is None
    for f in (b'PS0;', b'PS1;', b'PS;', b'PS9', b'PS9;;', b'PS99;', b'ps9;', b'PS9; ', b' PS9;', b'PS9;\n', b'PS8;'):
        for opts in (NONE, ALL_OPT):
            assert admitted(gates[('write', opts)], f) is None, f


def test_refused_commands_on_every_path(gates):
    frames = [b'TX1;', b'TX0;', b'TX;', b'MX1;', b'MW001;', b'MT001;', b'MR001;', b'FA014250000;', b'FB014250000;',
              b'AC002;', b'BI1;', b'KY1;', b'KYabc;', b'DGDP;', b'PS0;', b'PS1;', b'FS1;', b'UP;', b'DN;', b'BS1;',
              b'AS1;', b'AV1;', b'BY;', b'EK1;', b'RC;', b'RD;', b'RS;', b'RT1;', b'RU;', b'XT1;', b'PR10;', b'PR11;',
              b'VX1;', b'PL000;', b'EX0501011;', b'EX9999991;', b'EX0000001;', b'EX1101021;']
    for g in gates.values():
        for f in frames:
            assert admitted(g, f) is None, (g.path, f)


# ---- CAT settings --------------------------------------------------------------------------------------------

def test_cat_reads_need_the_opt_in(gates):
    for f in CAT_READS:
        for opts in (NONE, P105, LINK, RT_EXTRA):
            for p in ('read', 'write'):
                assert admitted(gates[(p, opts)], f.encode()) is None, (p, f)
        for p in ('read', 'write'):
            assert gates[(p, CAT)].check(f.encode()) == 'R6'
            assert gates[(p, ALL_OPT)].check(f.encode()) == 'R6'
    assert entry('read_allowlist', 'R6')['match']['frames'] == CAT_READS
    for f in ('SS04;', 'SS07;', 'PR;', 'KM;', 'KM0;', 'KM6;', 'ss00;', 'DA ;', 'DA;;'):
        assert admitted(gates[('read', ALL_OPT)], f.encode()) is None, f


def test_cat_set_forms_only_with_cat_settings_on_the_write_path(gates):
    for f in CAT_SETS:
        for opts in (NONE, P105, LINK, RT_EXTRA):
            assert admitted(gates[('write', opts)], f.encode('latin-1')) is None, f
        for opts in (CAT, ALL_OPT):
            assert gates[('write', opts)].check(f.encode('latin-1')) == 'W4', f
        for opts in (NONE, CAT, ALL_OPT):
            assert admitted(gates[('read', opts)], f.encode('latin-1')) is None, f
    for f in CAT_SETS_REFUSED:
        for opts in (NONE, CAT, ALL_OPT):
            for p in ('read', 'write'):
                assert admitted(gates[(p, opts)], f.encode('latin-1')) is None, (p, f)
    assert gates[('write', ALL_OPT)].check(b'KM1;') == 'R6'   # a bare KMn; is the read form


# ---- EX set values -------------------------------------------------------------------------------------------

def valid_values(it):
    v, w = it['value'], radio_width(it)
    if v['type'] in ('int', 'code'):
        fmt = ('%%+0%dd' if v['min'] < 0 else '%%0%dd') % w
        return [fmt % v['min'], fmt % v['max'], fmt % ((v['min'] + v['max']) // 2)]
    if v['type'] == 'enum':
        return ['%0*d' % (w, c['code']) for c in v['values']]
    out = ['\x00' * w, 'A', 'A' * w, 'a b~' [:w]]
    if w > 1:
        out.append('A' + '\x00' * (w - 1))
    return out


def invalid_values(it):
    v, w = it['value'], radio_width(it)
    bad = ['1;', ';', '\xe9']
    if v['type'] != 'text':
        bad += ['\x00', 'x', ' ', '1 ', ' 1']
    if v['type'] in ('int', 'code'):
        fmt = ('%%+0%dd' if v['min'] < 0 else '%%0%dd') % w
        good = fmt % v['min']
        bad += [fmt % (v['max'] + 1), fmt % (v['min'] - 1) if v['min'] > 0 else '-1' * w, '0' + good, good + '0',
                '0' * (w + 3), '9' * (w + 4), '+' + good.lstrip('+-'), '1.0']
        if v['min'] >= 0:
            bad.append('-' + '1'.zfill(w - 1))
    elif v['type'] == 'enum':
        codes = {c['code'] for c in v['values']}
        unused = [n for n in range(10 ** w) if n not in codes]
        bad += ['%0*d' % (w, unused[0])] if unused else []
        bad += ['0' + '%0*d' % (w, v['values'][0]['code']), '%0*d' % (w, v['values'][0]['code']) + '0', '-1',
                '+0' + '0' * (w - 1)]
    else:
        bad += ['A' * (w + 1), 'A;B', 'A\x01', 'A\x7f', 'A\xe9', '\x00' * (w + 1), '\x00A', 'A\x00B', 'A' * (w + 40), 'A\n', '\n']
    return bad


def test_every_writable_item_takes_its_valid_values_and_refuses_invalid_ones(gates):
    items = item_by_key()
    g = gates[('write', ALL_OPT)]
    for key in sorted(W3_KEYS):
        it = items[key]
        for value in valid_values(it):
            assert g.check(ex(key, value)) == 'W3', (key, value)
        for value in invalid_values(it):
            assert admitted(g, ex(key, value)) is None, (key, value)
        assert admitted(gates[('read', ALL_OPT)], ex(key, valid_values(it)[0])) is None, key


def test_ex_set_with_empty_value_is_the_read_form(gates):
    g = gates[('write', NONE)]
    for key in ('01-02-03', '03-01-07'):
        assert g.check(ex(key)) == 'R5'
    assert admitted(g, b'EX010203') is None


def test_ex_set_keys_outside_the_list_and_items_that_cannot_be_validated(gates):
    items = item_by_key()
    g = gates[('write', ALL_OPT)]
    # a readable item RT does not send cannot be set; an item without a width cannot be set at all
    for key in sorted(R5_KEYS - W3_KEYS):
        assert admitted(g, ex(key, '1')) is None, key
        assert admitted(g, ex(key, '1' * 4)) is None, key
    # a write key whose menu item is removed from the menu cannot be validated: simulate with a fresh load
    saved = pg._load_value_checkers

    def without_one(menu):
        out = saved(menu)
        out.pop('01-02-03')
        return out
    pg._load_value_checkers = without_one
    try:
        g2 = Gate.load('ftx1', 'write', NONE)
    finally:
        pg._load_value_checkers = saved
    key = '01-02-03'
    assert key in W3_KEYS
    for value in valid_values(items[key]):
        assert admitted(g2, ex(key, value)) is None
        assert admitted(g, ex(key, value)) == 'W3'


def test_link_items_need_link_change(gates):
    items = item_by_key()
    gated = entry('write_set', 'W3')['match']['gated_keys']
    assert gated == [{'keys': ['03-01-05', '03-01-06', '03-01-07'], 'opt_in': 'link_change'}]
    for key in gated[0]['keys']:
        value = valid_values(items[key])[0]
        for opts in (NONE, CAT, P105, RT_EXTRA, CAT | P105 | RT_EXTRA):
            assert admitted(gates[('write', opts)], ex(key, value)) is None, (key, sorted(opts))
        for opts in (LINK, ALL_OPT):
            assert gates[('write', opts)].check(ex(key, value)) == 'W3', key
        assert admitted(gates[('read', ALL_OPT)], ex(key, value)) is None
    # a neighbouring ungated item is not affected
    assert gates[('write', NONE)].check(ex('03-01-04', valid_values(items['03-01-04'])[0])) == 'W3'


# ---- deny entries --------------------------------------------------------------------------------------------

def deny_matchers():
    out = []
    for d in PROTO['deny']:
        m = d['match']
        if m['kind'] == 'regex':
            rx = re.compile(m['pattern'], re.DOTALL)
            out.append((d['id'], lambda b, rx=rx: rx.fullmatch(b.decode('latin-1')) is not None, d.get('except', [])))
        else:
            frames = {f.encode('latin-1') for f in m['frames']}
            out.append((d['id'], lambda b, frames=frames: b in frames, d.get('except', [])))
    return out


def admitted_examples():
    items = item_by_key()
    ex_frames = [ex(k) for k in sorted(R5_KEYS)] + [ex(k, valid_values(items[k])[0]) for k in sorted(W3_KEYS)]
    return ([b'ID;', b'VE0;', b'VE5;', bytes.fromhex('4131723b'), bytes.fromhex('4132733b'), a0r(0, 1024),
             a0r(0x1F400, 1024), a0w(0x70D6, bytes(1024)), a0w(0x28C0, bytes(445)), a0w(0x205B, bytes(1)),
             a0w(0x2C3D, bytes(1)), b'PS9;'] + [f.encode() for f in CAT_READS + CAT_SETS] + ex_frames)


def test_no_admitted_example_matches_a_deny_entry_except_where_except_allows():
    deny = deny_matchers()
    g = Gate.load('ftx1', 'write', ALL_OPT)
    seen_except = 0
    for frame in admitted_examples():
        eid = g.check(frame)
        for did, match, excepted in deny:
            if match(frame):
                assert eid in excepted, (frame, did, eid)
                seen_except += 1
    assert seen_except == 1   # only PS9; (D1, excepted for W2)
    assert [d for d, m, e in deny if m(b'PS9;')] == ['D1']
    assert [d for d, m, e in deny if m(b'PS0;')] == ['D1']


def test_every_deny_entry_has_a_refused_example(gates):
    examples = {'D1': b'PS0;', 'D2': b'TX1;', 'D3': b'MW001;', 'D4': b'FA014250000;', 'D5': b'AC002;',
                'D6': b'BI1;', 'D7': b'KY1;', 'D8': b'DGDP;', 'D9': ex('05-03-01', '1'), 'D10': ex('05-03-01'),
                'D11': ex('06-01-09'), 'D12': b'PR10;', 'D13': b'VX1;', 'D14': b'RT1;'}
    assert set(examples) == {d['id'] for d in PROTO['deny']}
    matchers = {i: m for i, m, e in deny_matchers()}
    for did, frame in examples.items():
        assert matchers[did](frame), did
        for (p, opts), g in gates.items():
            if frame == b'PS9;' and p == 'write':
                assert g.check(frame) == 'W2'
            else:
                assert admitted(g, frame) is None, (p, did)


def test_a_deny_hit_beats_an_admitting_entry():
    # a gate whose only write entry is also a deny hit without `except` must refuse: build it from the real parts
    g = Gate('write', [('W2', lambda b: b == b'TX1;')], [('D3', lambda b: b == b'TX1;', frozenset())])
    with pytest.raises(Refused):
        g.check(b'TX1;')
    g = Gate('write', [('W2', lambda b: b == b'TX1;')], [('D3', lambda b: b == b'TX1;', frozenset({'W2'}))])
    assert g.check(b'TX1;') == 'W2'
    g = Gate('read', [('R1', lambda b: b == b'TX1;')], [('D3', lambda b: b == b'TX1;', frozenset({'R1'}))])
    assert g.check(b'TX1;') == 'R1'   # an exception counts on both paths
    g = Gate('read', [('R1', lambda b: b == b'TX1;')], [('D3', lambda b: b == b'TX1;', frozenset({'W2'}))])
    with pytest.raises(Refused):
        g.check(b'TX1;')
    g = Gate('write', [('R1', lambda b: b == b'TX1;'), ('W2', lambda b: b == b'TX1;')],
             [('D3', lambda b: b == b'TX1;', frozenset({'W2'}))])
    with pytest.raises(Refused):
        g.check(b'TX1;')   # every admitting entry must be named


# ---- opt-ins and loading -------------------------------------------------------------------------------------

def test_opt_ins_must_be_an_exact_frozenset_of_declared_keys():
    for bad in (True, 1, 'p105', {'p105'}, ['p105'], ('p105',), {'p105': True}, None, frozenset({'bogus'}),
                frozenset({'p105', 'bogus'}), frozenset({1}), frozenset({'P105'}), frozenset({True})):
        for path in ('read', 'write'):
            with pytest.raises(ValueError):
                Gate.load('ftx1', path, bad)
    for bad in (frozenset({'p105'}), frozenset({'x'}), True, {'live'}):
        with pytest.raises(ValueError):
            Gate.load('ft3185', 'read', bad)
    with pytest.raises(ValueError):
        Gate.load('ftx1', 'both')
    with pytest.raises(ValueError):
        Gate.load('ftx1', 'READ')


def test_opt_ins_do_not_carry_over_between_gates():
    open_gate = Gate.load('ftx1', 'read', P105)
    closed_gate = Gate.load('ftx1', 'read')
    assert open_gate.check(ex('05-01-01')) == 'R7'
    with pytest.raises(Refused):
        closed_gate.check(ex('05-01-01'))
    with pytest.raises(Refused):
        Gate.load('ftx1', 'write', P105).check(ex('05-01-01'))


def test_every_entry_opt_in_is_declared():
    known = {o['key'] for o in PROTO['opt_ins']}
    used = {e['opt_in'] for e in PROTO['read_allowlist'] + PROTO['write_set'] if 'opt_in' in e}
    used |= {r['opt_in'] for e in PROTO['write_set'] for r in e['match'].get('regions', []) if 'opt_in' in r}
    used |= {g['opt_in'] for e in PROTO['write_set'] for g in e['match'].get('gated_keys', [])}
    assert used <= known and used == known - set()


# ---- the link ------------------------------------------------------------------------------------------------

class Recorder:
    def __init__(self):
        self.written = []

    def write(self, data):
        self.written.append(data)
        return len(data)


def test_link_never_writes_a_refused_frame_and_writes_an_admitted_one_once(gates):
    for path, opts in (('read', NONE), ('write', ALL_OPT)):
        t = Recorder()
        link = Link(t, gates[(path, opts)])
        for f in (b'', b'ID', b'TX1;', b'PS0;', b'EX0501011;', ex('05-01-01', '1'), a0r(0, 1025), 'ID;', None, 7,
                  b'ID;ID;', b'PR10;', a0w(0, bytes(3))):
            with pytest.raises(Refused):
                link.send(f)
        assert t.written == []
        assert link.send(b'ID;') == 'R1'
        assert t.written == [b'ID;']
        assert link.send(bytearray(b'VE1;')) == 'R2'
        assert t.written == [b'ID;', b'VE1;']
        assert all(type(w) is bytes for w in t.written)
        with pytest.raises(Refused):
            link.send(b'ID;;')
        assert len(t.written) == 2
    t = Recorder()
    link = Link(t, gates[('write', NONE)])
    assert link.send(b'PS9;') == 'W2'
    assert link.send(a0w(0x70D6, bytes(7))) == 'W1'
    assert [len(w) for w in t.written] == [4, 1035]


def test_link_writes_what_it_checked_even_if_the_buffer_changes_later(gates):
    t = Recorder()
    link = Link(t, gates[('read', NONE)])
    buf = bytearray(b'ID;')
    link.send(buf)
    buf[:] = b'TX1;'
    assert t.written == [b'ID;']


def test_link_does_not_write_when_the_gate_raises_something_else():
    class Broken:
        def check(self, frame):
            raise RuntimeError('boom')
    t = Recorder()
    with pytest.raises(RuntimeError):
        Link(t, Broken()).send(b'ID;')
    assert t.written == []


# ---- FT-3185 -------------------------------------------------------------------------------------------------

PROTO3 = load('protocol_ft3185.json')
IMAGE_SIZE = entry_size = PROTO3['write_set'][1]['match']['image_size']
TARGET = bytes((i * 7 + 3) & 0xFF for i in range(IMAGE_SIZE))
ACK = bytes.fromhex('06 01 07')


def host_data(addr, data, opcode=0x52):
    body = bytes([opcode, len(data) + 3, addr >> 8, addr & 255]) + data
    return body + bytes([sum(body) & 255])


def test_ft3185_read_path_admits_only_the_ack():
    g = Gate.load('ft3185', 'read')
    assert g.check(ACK) == 'R1'
    assert g.check(bytearray(ACK)) == 'R1'
    refused = [b'', ACK + b'\x00', b'\x00' + ACK, ACK + ACK, ACK[:2], bytes.fromhex('06 01 08'), bytes.fromhex('06 02 08'),
               bytes.fromhex('53 03 00 56'), bytes.fromhex('45 01 46'), host_data(0x30, TARGET[0x30:0x40]),
               bytes.fromhex('54 04 00 30 00 88'), bytes.fromhex('52 04 00 30 20 a6'), ACK + b'\n', b'\x06\x01\x07\n', 'x', None]
    for f in refused:
        with pytest.raises(Refused):
            g.check(f)
    g2 = Gate.load('ft3185', 'read', frozenset())
    with pytest.raises(Refused):
        g2.check(host_data(0x30, TARGET[0x30:0x40]))
    # with a target given the read path still refuses the data frame
    g3 = Gate.load('ft3185', 'read', frozenset(), target=TARGET)
    with pytest.raises(Refused):
        g3.check(host_data(0x30, TARGET[0x30:0x40]))


def test_ft3185_write_path_admits_the_ack_and_target_equal_data_inside_the_image():
    g = Gate.load('ft3185', 'write', target=TARGET)
    assert g.check(ACK) == 'R1'
    cases = [(0x00, 16), (0x30, 32), (0x30, 64), (0x30, 1), (0x0F, 1), (0x00, 1), (0x30, 5), (0x1000, 24), (0x18C4, 16),
             (IMAGE_SIZE - 1, 1), (IMAGE_SIZE - 7, 7), (IMAGE_SIZE - 64, 64)]
    for addr, n in cases:
        frame = host_data(addr, TARGET[addr:addr + n])
        assert len(frame) == n + 5
        assert g.check(frame) == 'W2', (addr, n)
        assert g.check(bytearray(frame)) == 'W2'
    assert PROTO3['write_set'][0]['id'] == 'W1'   # the ack is admitted by the read path entry R1 first


def test_ft3185_write_path_refusals():
    g = Gate.load('ft3185', 'write', target=TARGET)

    def refused(frame):
        with pytest.raises(Refused):
            g.check(frame)

    # never the calibration bytes 0x10-0x2F: inside, straddling either edge, single bytes at the edges
    for addr, n in ((0x10, 16), (0x20, 16), (0x10, 32), (0x2F, 1), (0x10, 1), (0x0F, 2), (0x0E, 8), (0x2E, 2), (0x2F, 5),
                    (0x00, 0x30), (0x00, 64), (0x18, 4)):
        refused(host_data(addr, TARGET[addr:addr + n]))
    # longer than 64 data bytes
    refused(host_data(0x30, TARGET[0x30:0x30 + 65]))
    refused(host_data(0x30, TARGET[0x30:0x30 + 200]))
    # empty data, outside or across the image end
    refused(host_data(0x30, b''))
    refused(host_data(IMAGE_SIZE, b'\x00'))
    refused(host_data(IMAGE_SIZE - 1, TARGET[IMAGE_SIZE - 1:] + b'\x00'))
    refused(host_data(IMAGE_SIZE - 4, TARGET[IMAGE_SIZE - 4:] + bytes(4)))
    refused(host_data(0xFFFF, b'\x00'))
    # data differing from the target, by one bit in the first, middle and last byte
    for flip in (0, 7, 15):
        data = bytearray(TARGET[0x30:0x40])
        data[flip] ^= 1
        refused(host_data(0x30, bytes(data)))
    refused(host_data(0x30, TARGET[0x40:0x50]))                    # right bytes, wrong address
    # bad checksum, bad length byte, wrong opcode, wrong size
    good = host_data(0x30, TARGET[0x30:0x40])
    bad = bytearray(good)
    bad[-1] ^= 1
    refused(bytes(bad))
    for delta in (-1, 1):
        bad = bytearray(good)
        bad[1] += delta
        bad[-1] = sum(bad[:-1]) & 255
        refused(bytes(bad))
    refused(host_data(0x30, TARGET[0x30:0x40], opcode=0x54))      # the radio's own data frame
    refused(host_data(0x30, TARGET[0x30:0x40], opcode=0x53))
    refused(good + b'\x00')
    refused(good[:-1])
    refused(good + good)
    refused(good + ACK)
    refused(ACK + good)
    refused(bytes.fromhex('52 04 00 30 20 a6'))                    # the radio's request
    refused(bytes.fromhex('53 03 00 56'))
    refused(bytes.fromhex('45 01 46'))
    refused(b'')
    refused(b'\x52')
    refused(ACK + b'\x00')
    refused(ACK[:2])
    for bad in ('x', None, 7, memoryview(good)):
        refused(bad)


def test_ft3185_write_path_needs_a_target():
    frame = host_data(0x30, TARGET[0x30:0x40])
    for target in (None, TARGET[:-1], TARGET + b'\x00', b''):
        g = Gate.load('ft3185', 'write', target=target)
        assert g.check(ACK) == 'R1'
        with pytest.raises(Refused):
            g.check(frame)
    # the target is copied at load time
    buf = bytearray(TARGET)
    g = Gate.load('ft3185', 'write', target=buf)
    buf[0x30] ^= 0xFF
    assert g.check(frame) == 'W2'


def test_ft3185_link():
    t = Recorder()
    link = Link(t, Gate.load('ft3185', 'write', target=TARGET))
    link.send(ACK)
    link.send(host_data(0x30, TARGET[0x30:0x50]))
    with pytest.raises(Refused):
        link.send(host_data(0x10, TARGET[0x10:0x20]))
    with pytest.raises(Refused):
        link.send(host_data(0x30, bytes(32)))
    assert len(t.written) == 2
    t = Recorder()
    link = Link(t, Gate.load('ft3185', 'read'))
    link.send(ACK)
    with pytest.raises(Refused):
        link.send(host_data(0x30, TARGET[0x30:0x50]))
    assert t.written == [ACK]


def test_ft3185_every_image_range_is_admitted_exactly_when_outside_the_forbidden_range():
    g = Gate.load('ft3185', 'write', target=TARGET)
    forbidden = PROTO3['write_set'][1]['match']['forbidden'][0]
    for addr in list(range(0, 80)) + [IMAGE_SIZE - 70, IMAGE_SIZE - 3, IMAGE_SIZE - 1]:
        for n in (1, 2, 5, 16, 32, 64):
            if addr + n > IMAGE_SIZE:
                continue
            touches = addr < forbidden['end'] and addr + n > forbidden['start']
            assert (admitted(g, host_data(addr, TARGET[addr:addr + n])) is not None) == (not touches), (addr, n)


# ---- property: random and mutated byte strings --------------------------------------------------------------

def independent_read(frame):
    """Independent statement of what the default read path (no opt-ins) admits."""
    if frame in (b'ID;', bytes.fromhex('4131723b'), bytes.fromhex('4132733b')) or re.fullmatch(rb'VE[0-5];', frame):
        return True
    m = re.fullmatch(rb'EX([0-9]{2})([0-9]{2})([0-9]{2});', frame)
    if m:
        return '%s-%s-%s' % tuple(g.decode() for g in m.groups()) in R5_KEYS
    if len(frame) == 11 and frame[:3] == b'A0R' and frame[-1] == 0x3B and frame[-2] == sum(frame[:-2]) % 256:
        p = [(b - frame[3]) % 256 for b in frame[4:9]]
        addr, n = int.from_bytes(bytes(p[:3]), 'big'), int.from_bytes(bytes(p[3:]), 'big')
        return 1 <= n <= 1024 and addr + n <= 0x1F800
    return False


def test_random_and_mutated_frames_the_read_path_admits_exactly_the_independent_set(gates):
    rng = random.Random(20261107)
    g = gates[('read', NONE)]
    seeds = [b'ID;', b'VE0;', bytes.fromhex('4131723b'), bytes.fromhex('4132733b'), a0r(0, 1024), a0r(0x70D6, 7, key=9),
             a0r(0x1F7FF, 1, key=0xFF), ex('01-02-03'), ex('11-01-04'), ex('05-01-01'), ex('08-05-09'),
             b'PS9;', b'TX1;', a0w(0x70D6, bytes(5)), b'KM1;', b'EX0102031;'] + [ex(k) for k in rng.sample(sorted(R5_KEYS), 20)]
    count = admit = 0
    for _ in range(60000):
        mode = rng.random()
        if mode < 0.25:
            frame = bytes(rng.randrange(256) for _ in range(rng.randrange(0, 14)))
        else:
            b = bytearray(rng.choice(seeds))
            for _ in range(rng.choice((0, 1, 1, 2, 3))):
                op = rng.randrange(5)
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
            frame = bytes(b)
        expected = independent_read(frame)
        got = admitted(g, frame) is not None
        assert got == expected, frame
        count += 1
        admit += got
    assert count == 60000 and admit > 500   # the mutations really do hit admitted forms


def test_random_frames_never_pass_any_gate_unless_a_listed_form(gates):
    rng = random.Random(7)
    pure = [gates[('read', ALL_OPT)], gates[('write', ALL_OPT)], gates[('write', NONE)]]
    for _ in range(20000):
        frame = bytes(rng.randrange(256) for _ in range(rng.randrange(0, 20)))
        for g in pure:
            assert admitted(g, frame) is None, frame


# ---- additions: PR1;, text clearing, ACK under D1, portable regexes ---------------------------------------------

def test_pr1_read_needs_cat_settings_and_its_set_forms_stay_refused(gates):
    for p in ('read', 'write'):
        assert admitted(gates[(p, NONE)], b'PR1;') is None
        assert gates[(p, CAT)].check(b'PR1;') == 'R6'
        assert gates[(p, ALL_OPT)].check(b'PR1;') == 'R6'
        for f in (b'PR10;', b'PR11;', b'PR1x;', b'PR12;', b'PR0;', b'PR1;;', b'PR;', b'PR1'):
            assert admitted(gates[(p, ALL_OPT)], f) is None, (p, f)


def test_text_items_clear_with_all_nuls_but_not_empty_or_overlong_or_with_semicolon(gates):
    g = gates[('write', NONE)]
    items = item_by_key()
    it = items['01-03-28']
    w = radio_width(it)
    assert it['value']['type'] == 'text'
    assert g.check(ex('01-03-28', '\x00' * w)) == 'W3'
    assert g.check(ex('01-03-28', '\x00')) == 'W3'
    assert g.check(ex('01-03-28')) == 'R5'                      # the empty value is the read form
    assert admitted(g, ex('01-03-28', '\x00' * (w + 1))) is None   # over width
    assert admitted(g, ex('01-03-28', 'A' * (w + 1))) is None
    assert admitted(g, ex('01-03-28', 'AB;CD')) is None
    assert admitted(g, ex('01-03-28', '\x00A')) is None
    assert admitted(gates[('read', ALL_OPT)], ex('01-03-28', '\x00' * w)) is None
    # an all-NUL value is not accepted for a numeric item
    assert admitted(g, ex('01-01-01', '\x00' * 3)) is None


def test_ft3185_read_path_admits_the_ack_despite_deny_d1():
    d1 = PROTO3['deny'][0]
    assert d1['id'] == 'D1' and set(d1['except']) >= {'R1', 'W1', 'W2'}
    assert Gate.load('ft3185', 'read').check(ACK) == 'R1'
    assert Gate.load('ft3185', 'write', target=TARGET).check(ACK) == 'R1'


LOOKAROUND = re.compile(r'\(\?(?:=|!|<|P|#|[a-zA-Z-]+[:)])|\\[1-9]|\\k<|\(\?P')


def _all_patterns():
    for name in ('protocol_ftx1.json', 'protocol_ft3185.json'):
        doc = load(name)
        for lst in ('read_allowlist', 'write_set', 'deny'):
            for e in doc[lst]:
                m = e['match']
                if m['kind'] == 'regex':
                    yield name, e['id'], m['pattern']
                elif m['kind'] == 'set_forms':
                    for f in m['forms']:
                        yield name, e['id'], f['pattern']


def test_every_regex_is_portable_to_the_rust_regex_crate():
    pats = list(_all_patterns())
    assert len(pats) > 25
    for name, eid, pat in pats:
        assert not LOOKAROUND.search(pat), (name, eid, pat)   # no lookaround, backreference, named group or inline flag
        re.compile(pat)
    # the detector itself catches what it must
    for bad in ('(?=a)', '(?!a)', '(?<=a)', '(?<!a)', '(?s).*', '(?i)a', '(a)\\1', '(?P<n>a)\\g<n>', '(?s:a)'):
        assert LOOKAROUND.search(bad), bad
    for good in ('PS.*', '(?:FA|FB).*', 'EX05\\d{4}.+;', 'KM1[\\x20-\\x3a\\x3c-\\x7e]{1,50};'):
        assert not LOOKAROUND.search(good), good
