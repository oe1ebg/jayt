"""Reference protocol gate: decides whether one outgoing frame may reach a transport.

Everything the gate admits or refuses comes from spec/dictionary/protocol_<radio>.json (and, for
EX set values, spec/dictionary/menu_ftx1.json). The module carries no command string of its own.
Only the framing that the match kinds of spec/schema/protocol.schema.json define is fixed here:
the `EX` prefix of ex_read/ex_set, the `;` terminator of keyed block frames, and the opcode 0x52
of the FT-3185 host data frame (spec/ksy/ft3185_wire.ksy, host_data_frame).

Rules (AGENTS.md "Radio safety", SPEC R5):
- a frame is `bytes` or `bytearray`, nothing else;
- the read path admits the enabled read_allowlist entries; the write path admits the enabled
  write_set entries and the read path; the `p105` opt-in never opens on the write path;
- opt-ins are an exact frozenset of keys declared in `opt_ins`; anything else raises;
- a frame is admitted only if some enabled entry of the path matches it exactly; a frame that also
  matches a deny entry is refused unless every admitting entry is named in that deny entry's `except`;
- patterns are matched over the whole frame with dot-all (protocol.schema.json, match kind regex);
- `check` raises `Refused` or returns the id of the admitting entry; `Link.send` calls it before
  `transport.write` and never writes a refused frame.
"""
from __future__ import annotations

import json
import re
from pathlib import Path

SPEC_DIR = Path(__file__).resolve().parents[1] / 'spec' / 'dictionary'
PATHS = ('read', 'write')
NEVER_ON_WRITE = frozenset({'p105'})  # opt-ins that stay closed on the write path (spec: opt_ins[].doc)
EX_PREFIX = b'EX'                     # match kinds ex_read / ex_set are defined as the EX command
TERMINATOR = 0x3B                     # `;` ends every keyed block frame
HOST_DATA_OPCODE = 0x52               # ft3185_wire.ksy host_data_frame
KEYED_ADDR = 3                        # keyed block payload: address 3 bytes, length 2 bytes, big endian
KEYED_LEN = 2


class Refused(Exception):
    """The frame is not admitted; nothing was sent."""


def frame_bytes(frame):
    """The frame as immutable bytes, read straight from the buffer; refuse anything but bytes/bytearray."""
    if type(frame) is not bytes and type(frame) is not bytearray:
        raise Refused('a frame must be bytes or bytearray, not %s' % type(frame).__name__)
    return memoryview(frame).tobytes()


def _bcc_ok(frame):
    return frame[-2] == sum(frame[:-2]) & 0xFF


def _unkey(frame, command, size):
    """Payload of a keyed block frame (command, key, keyed payload, BCC, `;`), or None."""
    head = command.encode('latin-1')
    if len(frame) != size or not frame.startswith(head) or frame[-1] != TERMINATOR or not _bcc_ok(frame):
        return None
    key = frame[len(head)]
    return bytes((b - key) & 0xFF for b in frame[len(head) + 1:-2])


def _addr_len(payload):
    return (int.from_bytes(payload[:KEYED_ADDR], 'big'),
            int.from_bytes(payload[KEYED_ADDR:KEYED_ADDR + KEYED_LEN], 'big'))


def _ex_parts(frame):
    """(radio key 'PP-QQ-RR', value bytes) of `EX` + six digits + value + `;`, or None."""
    if len(frame) < 9 or not frame.startswith(EX_PREFIX) or frame[-1] != TERMINATOR:
        return None
    digits = frame[2:8]
    if not all(0x30 <= b <= 0x39 for b in digits):
        return None
    d = digits.decode('ascii')
    return '%s-%s-%s' % (d[0:2], d[2:4], d[4:6]), frame[8:-1]


# ---- menu: the value rules of EX set items -----------------------------------------------------

def _radio_key(item):
    radio = item.get('radio', {})
    if 'key' in radio:
        return radio['key']
    numbering = item.get('numbering')
    if numbering and numbering['radio'] == 'program_key':
        return numbering['program_key']
    return item['key']


def _radio_width(item):
    radio = item.get('radio', {})
    if 'cat_width' in radio:
        return radio['cat_width']
    if 'digits' in item:
        return item['digits']
    value = item.get('value', {})
    return value.get('chars') if value.get('type') == 'text' else None


def _value_checker(item):
    """A function text -> bool for the values the item admits, or None when it cannot be validated."""
    value, width = item.get('value'), _radio_width(item)
    if not isinstance(value, dict) or not isinstance(width, int) or width < 1:
        return None
    kind = value.get('type')
    if kind in ('int', 'code'):
        lo, hi = value['min'], value['max']
        fmt = ('%%+0%dd' if lo < 0 else '%%0%dd') % width   # printf form: sign for signed items, zero padded

        def check_int(text):
            if not re.fullmatch(r'[+-]?[0-9]+', text):
                return False
            n = int(text)
            return lo <= n <= hi and text == fmt % n
        return check_int
    if kind == 'enum':
        codes = frozenset(v['code'] for v in value['values'])
        if not all(type(c) is int for c in codes):
            return None
        fmt = '%%0%dd' % width

        def check_enum(text):
            if not re.fullmatch(r'[0-9]+', text):
                return False
            n = int(text)
            return n in codes and text == fmt % n
        return check_enum
    if kind == 'text' and value.get('charset') == 'printable-ascii':
        def check_text(text):   # printable ASCII except `;`, then NUL padding, at most `width` in all;
            # all NULs clears the item (an empty value would be the read form and never reaches here)
            return len(text) <= width and re.fullmatch(r'[\x20-\x3a\x3c-\x7e]*\x00*', text) is not None
        return check_text
    return None


def _load_value_checkers(menu):
    by_key = {}
    for item in menu['items'] + menu.get('vendor_items', []):
        by_key.setdefault(_radio_key(item), []).append(item)
    return {k: (_value_checker(v[0]) if len(v) == 1 else None) for k, v in by_key.items()}


# ---- matchers ----------------------------------------------------------------------------------

def _compile(match, enabled, target, checkers):
    """A function (frame bytes) -> bool for one `match` object of the schema."""
    kind = match['kind']
    flags = re.DOTALL
    if kind == 'literal':
        frames = frozenset(f.encode('latin-1') for f in match['frames'])
        return lambda frame: frame in frames
    if kind == 'literal_hex':
        frames = frozenset(bytes.fromhex(f) for f in match['frames'])
        return lambda frame: frame in frames
    if kind == 'regex':
        rx = re.compile(match['pattern'], flags)
        return lambda frame: rx.fullmatch(frame.decode('latin-1')) is not None
    if kind == 'set_forms':
        rxs = [re.compile(f['pattern'], flags) for f in match['forms']]
        return lambda frame: any(rx.fullmatch(frame.decode('latin-1')) for rx in rxs)
    if kind == 'ex_read':
        keys = frozenset(match['keys'])

        def ex_read(frame):
            parts = _ex_parts(frame)
            return parts is not None and parts[1] == b'' and parts[0] in keys
        return ex_read
    if kind == 'ex_set':
        keys = frozenset(match['keys'])
        gated = {k: g['opt_in'] for g in match.get('gated_keys', []) for k in g['keys']}

        def ex_set(frame):
            parts = _ex_parts(frame)
            if parts is None or parts[1] == b'' or parts[0] not in keys:
                return False
            key, value = parts
            if key in gated and gated[key] not in enabled:
                return False
            checker = checkers.get(key)
            return checker is not None and checker(value.decode('latin-1'))
        return ex_set
    if kind == 'block_read':
        def block_read(frame):
            payload = _unkey(frame, match['command'], match['frame_size'])
            if payload is None or len(payload) != KEYED_ADDR + KEYED_LEN:
                return False
            addr, n = _addr_len(payload)
            return match['min_len'] <= n <= match['max_len'] and addr + n <= match['end_limit']
        return block_read
    if kind == 'block_write':
        regions = [r for r in match['regions'] if 'opt_in' not in r or r['opt_in'] in enabled]

        def block_write(frame):
            payload = _unkey(frame, match['command'], match['frame_size'])
            if payload is None or len(payload) != KEYED_ADDR + KEYED_LEN + match['max_len']:
                return False
            addr, n = _addr_len(payload)
            if not match['min_len'] <= n <= match['max_len']:
                return False
            if any(payload[KEYED_ADDR + KEYED_LEN + n:]):   # padding is zero
                return False
            return any(r['start'] <= addr and addr + n <= r['end'] for r in regions)
        return block_write
    if kind == 'clone_data':
        def clone_data(frame):
            # opcode, L = n + 3, AH, AL, n data bytes, checksum (low 8 bits of the sum of the earlier bytes)
            if len(frame) < 6 or frame[0] != HOST_DATA_OPCODE or frame[1] < 4 or len(frame) != frame[1] + 2:
                return False
            if frame[-1] != sum(frame[:-1]) & 0xFF:
                return False
            n, addr, data = frame[1] - 3, int.from_bytes(frame[2:4], 'big'), frame[4:-1]
            if n > match['max_len'] or addr + n > match['image_size']:
                return False
            if any(addr < f['end'] and addr + n > f['start'] for f in match['forbidden']):
                return False
            if match['equals_target']:
                if target is None or len(target) != match['image_size'] or data != target[addr:addr + n]:
                    return False
            return True
        return clone_data
    raise ValueError('unknown match kind %r' % kind)


def _used_opt_ins(entry_or_match):
    """Every opt-in key an entry, its regions or its gated keys name."""
    found = set()
    if 'opt_in' in entry_or_match:
        found.add(entry_or_match['opt_in'])
    match = entry_or_match.get('match', {})
    found.update(r['opt_in'] for r in match.get('regions', []) if 'opt_in' in r)
    found.update(g['opt_in'] for g in match.get('gated_keys', []))
    return found


class Gate:
    """The gate of one radio and one path; build it with `Gate.load`."""

    def __init__(self, path, entries, deny):
        self.path = path
        self._entries = entries   # [(id, matcher)] in order
        self._deny = deny         # [(id, matcher, frozenset of excepted ids)]

    @classmethod
    def load(cls, radio, path='read', opt_ins=frozenset(), target=None):
        """`radio` is the file suffix ('ftx1', 'ft3185'); `target` is the image a clone_data entry must equal."""
        if path not in PATHS:
            raise ValueError('path must be one of %r' % (PATHS,))
        doc = json.loads((SPEC_DIR / ('protocol_%s.json' % radio)).read_text(encoding='utf-8'))
        known = frozenset(o['key'] for o in doc.get('opt_ins', []))
        if type(opt_ins) is not frozenset or not all(type(k) is str and k in known for k in opt_ins):
            raise ValueError('opt_ins must be a frozenset of keys from %r' % sorted(known))
        lists = doc['read_allowlist'] + (doc['write_set'] if path == 'write' else [])
        for e in lists + doc['deny']:
            if not _used_opt_ins(e) <= known:
                raise ValueError('entry %s names an undeclared opt-in' % e['id'])
        enabled = opt_ins - NEVER_ON_WRITE if path == 'write' else opt_ins
        if target is not None:
            target = bytes(target)
        checkers = {}
        if any(e['match']['kind'] == 'ex_set' for e in lists):
            menu = json.loads((SPEC_DIR / ('menu_%s.json' % radio)).read_text(encoding='utf-8'))
            checkers = _load_value_checkers(menu)
        entries = [(e['id'], _compile(e['match'], enabled, target, checkers))
                   for e in lists if e.get('opt_in', None) is None or e['opt_in'] in enabled]
        deny = []
        for d in doc['deny']:
            if d['match']['kind'] not in ('literal', 'literal_hex', 'regex'):
                raise ValueError('deny entry %s: unsupported match kind' % d['id'])
            deny.append((d['id'], _compile(d['match'], enabled, target, checkers),
                         frozenset(d.get('except', []))))
        return cls(path, entries, deny)

    def check(self, frame):
        """The id of the entry that admits `frame`, or raise Refused."""
        data = frame_bytes(frame)
        hits = [(i, ex) for i, matcher, ex in self._deny if matcher(data)]
        admitted = [i for i, matcher in self._entries if matcher(data)]
        if not admitted:
            raise Refused('no %s-path entry admits this frame' % self.path)
        for deny_id, excepted in hits:
            if not set(admitted) <= excepted:
                raise Refused('deny entry %s matches this frame' % deny_id)
        return admitted[0]


class Link:
    """A transport behind a gate: `send` asks the gate first and writes only an admitted frame."""

    def __init__(self, transport, gate):
        self.transport = transport
        self.gate = gate

    def send(self, frame):
        data = frame_bytes(frame)
        label = self.gate.check(data)
        self.transport.write(data)
        return label
