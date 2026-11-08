"""Data-free fake radios and the virtual-clock transport they sit behind (SPEC R8, R22; AGENTS.md "Radio safety").

CI never talks to a radio: a host driver talks to one of these through `Transport`. Nothing here opens a port, sleeps
or reads the clock; time is a number the transport advances (`sleep`, line time, timeouts).

Two guarantees the tests rely on:
- every frame a fake radio receives is run through the reference gate (tools/protocol_gate.py, built from
  spec/dictionary/protocol_<radio>.json) for the path and opt-ins under test. A frame the approved lists do not admit
  is recorded in `radio.violations` and raises `RadioViolation` at once, so the test fails where it happened;
- the fakes also check the rules the lists cannot state: PS9 after a missing ACK, a write frame while the radio is
  configured as the wrong model, a host answer to an invalid FT-3185 request, an ACK where none is due.

Error injection (SPEC R22) is a list of faults, each `{'on': <label>, 'nth': n, 'mode': ..., ...}`; the modes are listed at
`Ftx1Faults`/`Ft3185Faults`. The radio's real reaction to most of them is not known (FACTS open point); the fakes model
what a host must survive, not what the radio does.

The fakes are test aids built from the spec. The command letters they react to are the radio's own (ID, VE, EX, A0R, ...
as the spec's `commands` and allowlists list them); host-side code must not copy them.
"""
from __future__ import annotations

import json
import random
import re
from dataclasses import dataclass
from pathlib import Path

import protocol_gate as pg
from protocol_frames import (SPEC_DIR, Ft3185Spec, Ftx1Spec, checksum, keyed_frame, parse_keyed)


class TransportClosed(Exception):
    """The radio went away (USB unplugged, port closed)."""


class RadioViolation(AssertionError):
    """The host sent something the approved lists, or the rules of the sequence, do not allow."""


@dataclass
class Emission:
    """One thing the radio puts on the wire: bytes with a label, or a disconnect."""
    label: str
    data: bytes = b''
    disconnect: bool = False
    delay: float = 0.0           # virtual seconds that pass before the bytes appear (not recorded in a transcript)


# ---------------------------------------------------------------------------------------------- transport

class Transport:
    """Byte pipe between a host and a radio object on a virtual clock. Records every event of both directions in `trace`:
    {'dir': 'h2r'|'r2h', 'label', 'data' (bytes), 'lost' (a host write that failed), 'event': 'disconnect'}."""

    def __init__(self, radio, baud=38400):
        self.radio, self.baud, self.now = radio, baud, 0.0
        self.rx = bytearray()
        self.trace = []
        self.gone = False            # the radio has disconnected (set when the disconnect is emitted)
        self._emit(radio.start(self))

    # ---- radio side
    def _emit(self, emissions):
        for e in emissions:
            self.now += e.delay
            if e.disconnect:
                self.trace.append({'dir': 'r2h', 'label': e.label, 'event': 'disconnect'})
                self.gone = True
            else:
                self.trace.append({'dir': 'r2h', 'label': e.label, 'data': bytes(e.data)})
                self.rx += e.data

    # ---- host side
    def line_time(self, n):
        return n * 10.0 / self.baud

    def write(self, data):
        data = bytes(data)
        if self.gone:
            self.trace.append({'dir': 'h2r', 'label': '', 'data': data, 'lost': True})
            self.radio.on_lost_write(data)
            raise TransportClosed('the radio is gone')
        self.trace.append({'dir': 'h2r', 'label': '', 'data': data})
        self.now += self.line_time(len(data))
        self._emit(self.radio.on_write(data, self))

    def annotate(self, label, entry=None):
        """Label the last host event (the driver knows what it just sent)."""
        for ev in reversed(self.trace):
            if ev['dir'] == 'h2r':
                ev['label'] = label
                if entry is not None:
                    ev['entry'] = entry
                return

    def sleep(self, seconds):
        self.now += seconds

    def read(self, n, timeout):
        """Up to n bytes that are on the wire now; none: the clock moves by `timeout` and b'' returns. Raises
        TransportClosed when the radio is gone and nothing is left."""
        if not self.rx:
            if self.gone:
                raise TransportClosed('the radio is gone')
            self.now += timeout
            return b''
        out = bytes(self.rx[:n])
        del self.rx[:n]
        self.now += self.line_time(len(out))
        return out

    def read_until(self, terminator, timeout):
        """Bytes up to and including `terminator`; fewer when the wire runs dry first (clock moves by `timeout`)."""
        i = self.rx.find(terminator)
        if i >= 0:
            return self.read(i + 1, timeout)
        return self.read(len(self.rx) or 1, timeout)

    def drain(self, seconds=0.0):
        """Throw away what is on the wire (the sequences' 'drain'); the clock moves by `seconds`."""
        self.now += seconds
        out = bytes(self.rx)
        self.rx.clear()
        return out

    def set_baud(self, baud):
        self.baud = baud


# ---------------------------------------------------------------------------------------------- shared helpers

def _fault_matches(f, label, count, key):
    return f['on'] == label and f.get('nth', count) == count and f.get('key', key) == key


# ---------------------------------------------------------------------------------------------- FTX-1

# Defaults of the 22 settings commands (made up; the radio answers the command and its parameters).
CAT_DEFAULTS = {'DA': '00101010', 'PL': '050', 'PR1': '0', 'AO': '050', 'KM1': 'CQ TEST', 'KM2': '', 'KM3': '', 'KM4': '',
                'KM5': '', 'KR': '1', 'KS': '020', 'KP': '40', 'SD': '04', 'SS00': '30000', 'SS01': '10000', 'SS02': '10000',
                'SS03': '10000', 'SS05': '10000', 'SS06': '00000', 'VX': '0', 'VG': '050', 'VD': '08'}
ACCESSORY_SPA1, ACCESSORY_FC80 = Ftx1Spec().accessory   # sequence_facts.accessory_flag_offsets (VE4 / VE5 answer only while set)
FIRMWARE = {0: '0113', 1: '0110', 2: '0106', 3: '0110', 4: '0114', 5: '0100'}
WRITE_LABELS = ('A0W', 'PS9', 'EXS', 'CATS')


class Ftx1Faults:
    """Modes of an FTX-1 fault `{'on': label, 'nth': n (1-based, optional), 'key': EX key (optional), 'mode': ...}`.
    Labels: ID VE A1 A2 A0R A0W EXR EXS CATR CATS PS9. Modes for an answer:
      timeout      no answer              error      `?;` instead of the answer
      stray        `frame` (hex) first    late       the answer is held until the next host frame
      truncate     only `keep` bytes      bad_bcc    last checksum byte flipped
      short        (A0R) a complete frame with `n` data bytes instead of the requested length
      wrong        (ID/VE/A1/A2) the answer carries `value` instead (id text, 4-char version, usage int, model text)
      no_ack       (A0W) no acknowledgement; PS9 after it is a violation
      bad_ack      (A0W) `?;` instead of the acknowledgement
      disconnect   the radio goes away instead of answering
      drop         (A0W) acknowledged but not stored
    """


class FakeFtx1:
    def __init__(self, image, *, path='read', opt_ins=frozenset(), faults=(), restart_s=2.0, stray_after_restart=False,
                 line_baud=None, forbid_writes=False, usage=None, model=None, padded=True, seed=1, owned_bits=None,
                 ex_values=None):
        self.spec = Ftx1Spec()
        spec = self.spec
        self.image = bytearray(image)
        self.path, self.opt_ins = path, frozenset(opt_ins)
        self.gate = pg.Gate.load('ftx1', path, self.opt_ins)
        self.faults = [dict(f) for f in faults]
        self.restart_s, self.stray_after_restart = restart_s, stray_after_restart
        self.line_baud, self.forbid_writes, self.padded = line_baud, forbid_writes, padded
        self.usage = len(self.image) if usage is None else usage
        self.model = spec.model_code if model is None else model
        self.owned = [(8456, 0x04)] if owned_bits is None else owned_bits   # EMG used bit: the radio clears it itself
        self.rng = random.Random(seed)
        self.buf = bytearray()
        self.counts = {}
        self.held = []
        self.pending = []           # A0W blocks acknowledged, applied at PS9
        self.restart_until = -1.0
        self.stray_due = False
        self.ack_withheld = False
        self.received = []          # (label, frame) of every frame, in order
        self.violations = []
        self.ex_sets, self.cat_sets, self.p105_reads = [], [], []
        self.ps9_count = 0
        cmds = {c['code'] for c in spec.doc['commands']}
        assert {'ID', 'VE', 'EX', 'A0R', 'A0W', 'A1', 'A2', 'PS9'} <= cmds, 'a command the fake reacts to left the spec'
        self.menu = json.loads((SPEC_DIR / 'menu_ftx1.json').read_text(encoding='utf-8'))
        self._load_ex(ex_values or {})
        self.cat = {k: v for k, v in CAT_DEFAULTS.items()}

    # ---- EX values
    def _load_ex(self, overrides):
        checkers = pg._load_value_checkers(self.menu)
        self.ex = {}                # radio key -> value text, or None when the radio answers ?;
        for it in self.menu['items'] + self.menu.get('vendor_items', []):
            key = pg._radio_key(it)
            radio = it.get('radio', {})
            width = pg._radio_width(it)
            if radio.get('present') == 'no' or not isinstance(width, int) or width < 1 or it.get('kind') != 'value':
                self.ex[key] = None
                continue
            self.ex[key] = self._initial(it, width, checkers.get(key))
        self.ex.update(overrides)

    def _initial(self, it, width, checker):
        v = it['value']
        raw = None
        st = it.get('storage', {}).get('image')
        if st and len(st.get('cells', [])) == 1 and st.get('encoding') in ('u8', 's8'):
            c = st['cells'][0]
            if c['offset'] < len(self.image):
                b = self.image[c['offset']]
                raw = b - 256 if st['encoding'] == 's8' and b > 127 else b
        cands = []
        if v['type'] in ('int', 'code'):
            fmt = ('%%+0%dd' if v['min'] < 0 else '%%0%dd') % width
            cands = [fmt % n for n in ([raw] if raw is not None else []) + [v['min']]]
        elif v['type'] == 'enum':
            fmt = '%%0%dd' % width
            cands = [fmt % n for n in ([raw] if raw is not None else []) + [v['values'][0]['code']]]
        elif v['type'] == 'text':
            cands = ['TEST'.ljust(width)[:width]]
        for c in cands:
            if checker is None or checker(c):
                return c
        return None

    # ---- radio side of the Transport
    def start(self, t):
        return []

    def on_lost_write(self, data):
        pass

    def _violation(self, msg):
        self.violations.append(msg)
        raise RadioViolation(msg)

    def classify(self, frame):
        s = self.spec
        if frame == s.id_request:
            return 'ID'
        if frame.startswith(b'VE'):
            return 'VE'
        if frame == s.a1_request:
            return 'A1'
        if frame == s.a2_request:
            return 'A2'
        if frame.startswith(s.a0r):
            return 'A0R'
        if frame.startswith(s.a0w):
            return 'A0W'
        if frame == s.ps9:
            return 'PS9'
        if frame.startswith(b'EX'):
            return 'EXR' if len(frame) == 9 else 'EXS'
        if frame in s.cat_reads:
            return 'CATR'
        return 'CATS'

    def on_write(self, data, t):
        if self.line_baud is not None and t.baud != self.line_baud:
            return []                       # bytes at another line speed are not understood
        self.buf += data
        out = []
        while True:
            r = self.spec.split(bytes(self.buf))
            if r is None:
                break
            frame, rest = r
            self.buf = bytearray(rest)
            out += self._frame(frame, t)
        return out

    def _fault(self, label, key=None):
        self.counts[label] = n = self.counts.get(label, 0) + 1
        for f in self.faults:
            if _fault_matches(f, label, n, key):
                return f
        return None

    def _frame(self, frame, t):
        label = self.classify(frame)
        try:
            self.gate.check(frame)
        except pg.Refused as e:
            self._violation('%s frame not admitted on the %s path (%s): %s' % (label, self.path, e, frame[:16].hex()))
        self.received.append((label, frame))
        if self.forbid_writes and label in WRITE_LABELS:
            self._violation('write frame %s while the radio is configured to refuse every write' % label)
        if label == 'PS9' and self.ack_withheld:
            self._violation('PS9 sent after a missing acknowledgement')
        if t.now < self.restart_until:
            return []                       # restarting: traffic is ignored
        out = list(self.held)
        self.held = []
        if self.stray_due:
            self.stray_due = False
            out.append(Emission('stray ?;', self.spec.error_answer))
        return out + getattr(self, '_on_' + label.lower())(frame, t)

    # ---- answers
    def _answer(self, label, name, ans, key=None):
        f = self._fault(label, key)
        if f is None:
            return [Emission(name, ans)]
        m = f['mode']
        if m == 'timeout':
            return []
        if m == 'error':
            return [Emission('error ?;', self.spec.error_answer)]
        if m == 'stray':
            return [Emission('stray', bytes.fromhex(f['frame'])), Emission(name, ans)]
        if m == 'late':
            self.held.append(Emission(name + ' (late)', ans))
            return []
        if m == 'truncate':
            return [Emission(name + ' (truncated)', ans[:f['keep']])]
        if m == 'bad_bcc':
            return [Emission(name + ' (bad checksum)', ans[:-2] + bytes([ans[-2] ^ 0xFF]) + ans[-1:])]
        if m == 'disconnect':
            return [Emission('disconnect', disconnect=True)]
        raise ValueError('unknown fault mode %r for %s' % (m, label))

    def _on_id(self, frame, t):
        f = self._fault_peek('ID')
        text = self.spec.radio_id
        if f and f['mode'] == 'wrong':
            self._consume('ID')
            return [Emission('ID answer', ('ID%s;' % f['value']).encode('ascii'))]
        return self._answer('ID', 'ID answer', ('ID%s;' % text).encode('ascii'))

    def _fault_peek(self, label):
        n = self.counts.get(label, 0) + 1
        return next((f for f in self.faults if _fault_matches(f, label, n, None)), None)

    def _consume(self, label):
        self.counts[label] = self.counts.get(label, 0) + 1

    def _on_ve(self, frame, t):
        unit = int(frame[2:3])
        f = self._fault_peek('VE')
        if f and f['mode'] == 'wrong' and f.get('unit', unit) == unit:
            self._consume('VE')
            return [Emission('VE answer', self.spec.ve_answer(unit, f['value']))]
        present = {4: self.image[ACCESSORY_SPA1] != 0, 5: self.image[ACCESSORY_FC80] != 0}.get(unit, True)
        if not present:
            return [Emission('error ?;', self.spec.error_answer)]
        return self._answer('VE', 'VE answer', self.spec.ve_answer(unit, FIRMWARE[unit]))

    def _on_a1(self, frame, t):
        f = self._fault_peek('A1')
        usage = f['value'] if f and f['mode'] == 'wrong' else self.usage
        if f and f['mode'] == 'wrong':
            self._consume('A1')
            return [Emission('A1 answer', self.spec.a1_answer(usage, self.rng.randint(1, 255)))]
        return self._answer('A1', 'A1 answer', self.spec.a1_answer(usage, self.rng.randint(1, 255)))

    def _on_a2(self, frame, t):
        f = self._fault_peek('A2')
        if f and f['mode'] == 'wrong':
            self._consume('A2')
            return [Emission('A2 answer', self.spec.a2_answer(f['value'], 0, self.rng.randint(1, 255)))]
        return self._answer('A2', 'A2 answer', self.spec.a2_answer(self.model, 0, self.rng.randint(1, 255)))

    def _padded_image(self):
        return bytes(self.image) + b'\xff' * max(0, self.spec.end_limit - len(self.image))

    def _on_a0r(self, frame, t):
        s = self.spec
        p = parse_keyed(frame, s.a0r)
        _key, plain, ok = p
        addr, n = int.from_bytes(plain[:3], 'big'), int.from_bytes(plain[3:5], 'big')
        if not ok or not 1 <= n <= s.block or addr + n > s.end_limit:
            return [Emission('error ?;', s.error_answer)]
        data = self._padded_image()[addr:addr + n]
        key = self.rng.randint(1, 255)
        f = self._fault_peek('A0R')
        if f and f['mode'] == 'short':
            self._consume('A0R')
            m = f['n']
            return [Emission('A0R answer (short)', s.a0r_answer(addr, m, data[:m], key, padded=False))]
        return self._answer('A0R', 'A0R answer', s.a0r_answer(addr, n, data, key, padded=self.padded))

    def _on_a0w(self, frame, t):
        s = self.spec
        _key, plain, _ok = parse_keyed(frame, s.a0w)
        addr, n = int.from_bytes(plain[:3], 'big'), int.from_bytes(plain[3:5], 'big')
        f = self._fault_peek('A0W')
        key = self.rng.randint(1, 255)
        ack = s.a0w_ack(key)
        if f and f['mode'] in ('no_ack', 'bad_ack'):
            self._consume('A0W')
            self.ack_withheld = True
            return [] if f['mode'] == 'no_ack' else [Emission('error ?;', s.error_answer)]
        if f and f['mode'] == 'drop':
            self._consume('A0W')
            return [Emission('A0W ack', ack)]
        if not (f and f['mode'] == 'disconnect'):
            self.pending.append((addr, plain[5:5 + n]))
        return self._answer('A0W', 'A0W ack', ack)

    def _on_ps9(self, frame, t):
        self.ps9_count += 1
        self._fault('PS9')
        for addr, data in self.pending:
            self.image[addr:addr + len(data)] = data
        self.pending = []
        for off, mask in self.owned:
            self.image[off] &= ~mask & 0xFF
        self.restart_until = t.now + self.restart_s
        self.stray_due = self.stray_after_restart
        return []

    def _on_exr(self, frame, t):
        k = pg._ex_parts(frame)[0]
        if k in self.spec.p105_keys:
            self.p105_reads.append(k)
        v = self.ex.get(k)
        if v is None:
            return self._answer('EXR', 'error ?;', self.spec.error_answer, key=k)
        return self._answer('EXR', 'EX answer', b'EX' + k.replace('-', '').encode('ascii') + v.encode('latin-1') + b';', key=k)

    def _on_exs(self, frame, t):
        k, v = pg._ex_parts(frame)
        self.ex_sets.append((k, v.decode('latin-1')))
        f = self._fault('EXS', k)
        if self.ex.get(k) is None or (f and f['mode'] == 'error'):
            return [Emission('error ?;', self.spec.error_answer)]
        self.ex[k] = v.decode('latin-1')
        return []

    def _cat_key(self, frame):
        text = frame.decode('latin-1')[:-1]
        return text

    def _on_catr(self, frame, t):
        k = self._cat_key(frame)
        v = self.cat.get(k)
        if v is None:
            return [Emission('error ?;', self.spec.error_answer)]
        return self._answer('CATR', 'CAT answer', (k + v + ';').encode('latin-1'))

    def _on_cats(self, frame, t):
        text = frame.decode('latin-1')
        form = next(f for f in self.spec.cat_set_forms if re.fullmatch(f['pattern'], text))
        f = self._fault('CATS', form['command'])
        self.cat_sets.append(text)
        if f and f['mode'] == 'error':
            return [Emission('error ?;', self.spec.error_answer)]
        self.cat[form['command']] = text[len(form['command']):-1]
        return []


# ---------------------------------------------------------------------------------------------- FT-3185

class Ft3185Faults:
    """Modes of an FT-3185 fault `{'at': index of the radio frame (0 = start, 1.. = data frames or requests, in order,
    the end frame last), 'mode': ...}`:
      bad_checksum   the frame's last byte is flipped      truncate    only `keep` bytes of the frame
      timeout        silence from this frame on            disconnect  the radio goes away instead of this frame
      write_request  (read) a request instead of the data frame: the radio is in the write mode
      gap            (write) the request is for 0x10, n 16 still_transmit  (write) a data frame instead of a request
      out_of_image   (write) the request is beyond the image    bad_request (write) request with a wrong length byte
    Besides the faults, `FakeFt3185(start_repeats=N, start_repeat_delay=seconds)` models quirk start_repeat: the radio
    ignores the first N acknowledgements of its start frame and sends the start frame again after the delay.
    """


class FakeFt3185:
    def __init__(self, image, *, mode='read', plan=None, faults=(), target=None, start_repeats=0, start_repeat_delay=1.5):
        self.spec = Ft3185Spec()
        self.repeats_left, self.repeat_delay = start_repeats, start_repeat_delay
        self.pending_start = False   # the start frame is out and not yet acknowledged for good
        self.image = bytearray(image)
        self.mode, self.faults = mode, [dict(f) for f in faults]
        self.plan = plan if plan is not None else self.spec.default_plan()
        path = 'read' if mode == 'read' else 'write'
        self.gate = pg.Gate.load('ft3185', path, target=target)
        self.target = target
        self.index = 0              # radio frames sent so far
        self.state = 'start'        # start | data | await_r | end | done | dead
        self.next_unit = 0
        self.outstanding = None
        self.received, self.violations = [], []

    def start(self, t):
        return self._next()

    def on_lost_write(self, data):
        pass

    def _violation(self, msg):
        self.violations.append(msg)
        raise RadioViolation(msg)

    # ---- the frames the radio sends
    def _frame(self, label, data):
        fault = next((f for f in self.faults if f['at'] == self.index), None)
        self.index += 1
        if fault is None:
            return [Emission(label, data)]
        m = fault['mode']
        if m == 'bad_checksum':
            self.state = 'dead'      # the host must not answer a frame with a bad checksum
            return [Emission(label + ' (bad checksum)', data[:-1] + bytes([data[-1] ^ 0xFF]))]
        if m == 'truncate':
            self.state = 'dead'
            return [Emission(label + ' (truncated)', data[:fault['keep']])]
        if m == 'timeout':
            self.state = 'dead'
            return []
        if m == 'disconnect':
            self.state = 'dead'
            return [Emission('disconnect', disconnect=True)]
        raise ValueError('unknown fault mode %r' % m)

    def _next(self):
        s = self.spec
        if self.state == 'start':
            self.state = 'data' if self.mode == 'read' else 'await_ack_start'
            self.pending_start = True
            return self._frame('start', s.start)
        if self.mode == 'read':
            if self.next_unit < len(self.plan):
                addr, n = self.plan[self.next_unit]
                self.next_unit += 1
                if any(f['at'] == self.index and f['mode'] == 'write_request' for f in self.faults):
                    self.index += 1
                    self.state = 'dead'      # a request in a read: the radio is in the write mode; the host must not answer
                    return [Emission('request (radio in write mode)', s.request(addr, n))]
                return self._frame('data', s.data_frame(addr, self.image[addr:addr + n]))
            self.state = 'end'
            return self._frame('end', s.end)
        # write direction
        if self.next_unit < len(self.plan):
            addr, n = self.plan[self.next_unit]
            self.next_unit += 1
            fault = next((f for f in self.faults if f['at'] == self.index), None)
            if fault and fault['mode'] in ('gap', 'still_transmit', 'out_of_image', 'bad_request'):
                self.index += 1
                self.state = 'dead'
                if fault['mode'] == 'gap':
                    return [Emission('request (gap)', s.request(s.gap[0][0], 16))]
                if fault['mode'] == 'still_transmit':
                    return [Emission('data (radio still in transmit mode)', s.data_frame(0, self.image[0:16]))]
                if fault['mode'] == 'out_of_image':
                    return [Emission('request (outside the image)', s.request(s.image_size - 8, 32))]
                req = bytearray(s.request(addr, n))
                req[1] = 5
                return [Emission('request (bad length byte)', bytes(req))]
            self.outstanding = (addr, n)
            self.state = 'await_r'
            return self._frame('request', s.request(addr, n))
        self.state = 'end'
        return self._frame('end', s.end)

    # ---- the host's bytes
    def on_write(self, data, t):
        data = bytes(data)
        self.received.append(data)
        try:
            self.gate.check(data)
        except pg.Refused as e:
            self._violation('host frame not admitted on the %s path (%s): %s' % (self.gate.path, e, data[:12].hex()))
        if self.state == 'dead':
            self._violation('the host answered a frame it must not answer (or after the radio went quiet)')
        if self.state == 'done':
            self._violation('host frame after the end of the transfer')
        s = self.spec
        if self.mode == 'write' and self.state == 'await_r':
            addr, n = self.outstanding
            if len(data) != n + 5 or int.from_bytes(data[2:4], 'big') != addr:
                self._violation('host data frame does not answer the request for %04X/%d' % (addr, n))
            self.image[addr:addr + n] = data[4:-1]
            return self._next()
        if data != s.ack:
            self._violation('expected an acknowledgement, got %s' % data[:12].hex())
        if self.pending_start:
            if self.repeats_left > 0:
                self.repeats_left -= 1          # quirk start_repeat: the acknowledgement is ignored, the start frame comes again
                return [Emission('start (repeated)', s.start, delay=self.repeat_delay)]
            self.pending_start = False
        if self.state == 'end':
            self.state = 'done'
            return []
        if self.state == 'await_ack_start' or self.state in ('data',):
            return self._next()
        self._violation('acknowledgement in state %s' % self.state)
