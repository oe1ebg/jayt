"""Frame builders and parsers shared by the fake radios, the reference host driver and the protocol fixtures.

Everything that a byte layout cannot say is read from spec/dictionary/protocol_<radio>.json (command letters of the block
frames, the frames of the fixed requests, identity values, regions, sizes). What this module fixes is only what
spec/ksy/cat_block_frame.ksy and spec/ksy/ft3185_wire.ksy define: the keyed block frame layout (key, big-endian address
and length, checksum, terminator) and the FT-3185 frame layouts (opcode, length byte, address, data, checksum).
Tooling only (SPEC R5): the Rust core is built from the spec, not from this file.
"""
from __future__ import annotations

import json
import re
from pathlib import Path

SPEC_DIR = Path(__file__).resolve().parents[1] / 'spec' / 'dictionary'
TERMINATOR = 0x3B                  # cat_block_frame.ksy: every frame ends with `;`
ACK_BYTE = 0x06                    # cat_block_frame.ksy block_body.ack: the plain acknowledgement byte
FT_START_OPCODE, FT_DATA_OPCODE, FT_END_OPCODE, FT_HOST_OPCODE = 0x53, 0x54, 0x45, 0x52   # ft3185_wire.ksy


def load_protocol(radio):
    return json.loads((SPEC_DIR / ('protocol_%s.json' % radio)).read_text(encoding='utf-8'))


def checksum(data):
    """Low 8 bits of the sum of the bytes (both radios' frame checksum)."""
    return sum(data) & 0xFF


# ---------------------------------------------------------------------------------------------- FTX-1 keyed frames

def keyed_frame(command, key, payload):
    """command letters, key in clear, payload bytes (b + key) mod 256, BCC, `;` (cat_block_frame.ksy)."""
    body = bytes(command) + bytes([key]) + bytes((b + key) & 0xFF for b in payload)
    body += bytes([checksum(body)])
    return body + bytes([TERMINATOR])


def parse_keyed(frame, command):
    """(key, plain payload bytes, valid) of a keyed frame, or None when it does not start with `command` or is too short.
    `valid` is the BCC and the terminator."""
    head = bytes(command)
    if len(frame) < len(head) + 3 or not frame.startswith(head):
        return None
    key = frame[len(head)]
    plain = bytes((b - key) & 0xFF for b in frame[len(head) + 1:-2])
    valid = frame[-1] == TERMINATOR and frame[-2] == checksum(frame[:-2])
    return key, plain, valid


class Ftx1Spec:
    """The facts of protocol_ftx1.json the frame code and the fake radio need, read once."""

    def __init__(self):
        self.doc = d = load_protocol('ftx1')
        entry = {e['id']: e for e in d['read_allowlist'] + d['write_set']}
        self.entry = entry
        self.id_request = entry['R1']['match']['frames'][0].encode('latin-1')
        self.a1_request, self.a2_request = (bytes.fromhex(f) for f in entry['R3']['match']['frames'])
        r4, w1 = entry['R4']['match'], entry['W1']['match']
        self.a0r = r4['command'].encode('latin-1')
        self.a0w = w1['command'].encode('latin-1')
        self.block = r4['max_len']
        self.read_frame_size, self.write_frame_size = r4['frame_size'], w1['frame_size']
        self.end_limit = r4['end_limit']
        self.regions = {r['name']: r for r in w1['regions']}
        self.ps9 = entry['W2']['match']['frames'][0].encode('latin-1')
        self.ex_read_keys = frozenset(entry['R5']['match']['keys'])
        self.p105_keys = list(entry['R7']['match']['keys'])
        self.cat_reads = [f.encode('latin-1') for f in entry['R6']['match']['frames']]
        self.cat_set_forms = entry['W4']['match']['forms']
        self.w3_keys = frozenset(entry['W3']['match']['keys'])
        self.gated_keys = {k: g['opt_in'] for g in entry['W3']['match'].get('gated_keys', []) for k in g['keys']}
        gates = d['gates']['identity']
        self.model_code = gates['model_code']
        self.usage = gates['memory_usage']
        self.min_firmware = (gates['min_firmware']['major'], gates['min_firmware']['minor'])
        cmds = {c['code']: c for c in d['commands']}
        self.radio_id = re.fullmatch(r'ID(\d+);', cmds['ID']['answer_form']).group(1)
        self.ignore_readback = d['gates']['read_back']['ignore']
        self.error_answer = bytes.fromhex(next(f for f in d['frames'] if f['key'] == 'ascii_error')['bytes_hex'])
        facts = d['sequence_facts']
        self.unit_count = facts['ve_units']['last'] + 1
        self.variant_unit = facts['variant_unit']
        self.read_key = facts['block_read_key']
        self.accessory = tuple(facts['accessory_flag_offsets'])
        self.idle_gap = (facts['block_idle_gap']['seconds'], facts['block_idle_gap']['character_times'])
        self.backup_retry_drain = facts['backup_retry_drain_s']
        self.restart_limit = facts['restart_limit_s']
        self.default_regions = list(facts['default_write_regions'])
        self.optional_regions = list(facts['optional_write_regions'])
        sizes = {f['key']: f['size'] for f in d['frames'] if 'size' in f}
        self.ack_size, self.a1_answer_size, self.a2_answer_size = sizes['a0w_answer'], sizes['a1_answer'], sizes['a2_answer']
        self.baud_candidates = list(facts['baud_candidates'])
        self.default_baud = d['link']['serial']['baud']['default']

    def ve_request(self, unit):
        return ('VE%d;' % unit).encode('ascii')

    def ve_answer(self, unit, mmmm):
        return ('VE%d%s;' % (unit, mmmm)).encode('ascii')

    def id_answer(self):
        return ('ID%s;' % self.radio_id).encode('ascii')

    def a0r_request(self, addr, n, key):
        return keyed_frame(self.a0r, key, addr.to_bytes(3, 'big') + n.to_bytes(2, 'big'))

    def a0r_answer(self, addr, n, data, key, padded=True):
        """The radio's answer: echoes addr and n, data zero padded to the block size (or exact when padded is False)."""
        data = bytes(data)[:n]
        tail = data + bytes(self.block - len(data)) if padded else data
        return keyed_frame(self.a0r, key, addr.to_bytes(3, 'big') + n.to_bytes(2, 'big') + tail)

    def a0w_request(self, addr, data, key):
        data = bytes(data)
        return keyed_frame(self.a0w, key, addr.to_bytes(3, 'big') + len(data).to_bytes(2, 'big') + data + bytes(self.block - len(data)))

    def a0w_ack(self, key):
        return keyed_frame(self.a0w, key, bytes([ACK_BYTE]))

    def is_a0w_ack(self, frame):
        p = parse_keyed(frame, self.a0w)
        return p is not None and len(frame) == self.ack_size and p[2] and p[1] == bytes([ACK_BYTE])

    def a1_answer(self, usage, key):
        return keyed_frame(self.a1_request[:2], key, usage.to_bytes(3, 'big'))

    def a2_answer(self, model, mtx, key):
        return keyed_frame(self.a2_request[:2], key, model.encode('ascii') + mtx.to_bytes(2, 'big'))

    def parse_a1(self, frame):
        p = parse_keyed(frame, self.a1_request[:2])
        if p is None or len(frame) != self.a1_answer_size or not p[2]:
            return None
        return int.from_bytes(p[1], 'big')

    def parse_a2(self, frame):
        p = parse_keyed(frame, self.a2_request[:2])
        if p is None or len(frame) != self.a2_answer_size or not p[2]:
            return None
        return p[1][:6].decode('ascii', 'replace')

    def split(self, buf):
        """First whole frame at the start of `buf` (bytes) as (frame, rest), or None when more bytes are needed.
        A frame that starts with the binary letter has its length from its command letters; any other starts
        an ASCII frame that ends at the first `;`."""
        if not buf:
            return None
        if buf[0] == self.a0r[0]:
            if len(buf) < 3:
                return None
            sizes = {self.a0r: self.read_frame_size, self.a0w: self.write_frame_size,
                     self.a1_request[:2]: len(self.a1_request), self.a2_request[:2]: len(self.a2_request)}
            size = sizes.get(bytes(buf[:3])) or sizes.get(bytes(buf[:2]))
            if size is None:
                size = len(buf)       # an unknown binary start: hand over what there is
            return (bytes(buf[:size]), bytes(buf[size:])) if len(buf) >= size else None
        i = buf.find(b';')
        return None if i < 0 else (bytes(buf[:i + 1]), bytes(buf[i + 1:]))


# ---------------------------------------------------------------------------------------------- FT-3185 frames

class Ft3185Spec:
    def __init__(self):
        self.doc = d = load_protocol('ft3185')
        frames = {f['key']: f for f in d['frames']}
        self.start = bytes.fromhex(frames['start']['bytes_hex'])
        self.end = bytes.fromhex(frames['end']['bytes_hex'])
        self.ack = bytes.fromhex(frames['ack']['bytes_hex'])
        w2 = next(e for e in d['write_set'] if e['id'] == 'W2')['match']
        self.image_size = w2['image_size']
        self.max_len = w2['max_len']
        self.gap = [(f['start'], f['end']) for f in w2['forbidden']]
        gates = d['gates']['identity']
        self.model_code = gates['model_code'].encode('ascii')
        assert gates['image_size'] == self.image_size

    @staticmethod
    def data_frame(addr, data, opcode=FT_DATA_OPCODE):
        body = bytes([opcode, len(data) + 3]) + addr.to_bytes(2, 'big') + bytes(data)
        return body + bytes([checksum(body)])

    def host_data(self, addr, data):
        return self.data_frame(addr, data, FT_HOST_OPCODE)

    @staticmethod
    def request(addr, n):
        body = bytes([FT_HOST_OPCODE, 4]) + addr.to_bytes(2, 'big') + bytes([n])
        return body + bytes([checksum(body)])

    def touches_gap(self, addr, n):
        return any(addr < e and addr + n > s for s, e in self.gap)

    def default_plan(self):
        """The (address, n) units of one clone transfer, in the order the radio asks. 203 units: the 16-byte head, then
        0x30 up to 0x18D4 as 193 x 32, 6 x 16, 5, 7 and 24 bytes, the last unit 16 bytes at 6340. The order of the
        irregular units inside the run is a made-up choice (not in any recording)."""
        sizes = [32] * 40 + [16] * 5 + [24] + [32] * 100 + [5, 7] + [32] * 53 + [16]
        plan, addr = [(0, 16)], 48
        for n in sizes:
            plan.append((addr, n))
            addr += n
        assert addr == self.image_size and plan[-1] == (self.image_size - 16, 16), plan[-1]
        return plan
