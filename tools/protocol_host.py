"""Reference host driver: runs the jayt sequences of spec/dictionary/protocol_<radio>.json through `Link` + `Gate`.

It exists to produce and replay protocol transcripts (conformance/protocol/) against the fake radios; the Rust core is built
from the spec, not from this file. Every outgoing frame goes through `Link.send`, so it passes the reference gate of the path
and opt-ins before it reaches the transport. Time is the transport's virtual clock: nothing here sleeps.

Outcome statuses: completed, aborted(reason), refused(reason), dry_run, written_different (FTX-1 write: the read-back differs
outside the ignored ranges). The reasons are listed in REASONS (spec/schema/protocol_transcript.schema.json repeats them).
Sequences implemented: FTX-1 jayt_read (plan rt/adms/none), jayt_write (identity, backup, blocks, PS9, restart, read-back,
EX and CAT sets), FT-3185 jayt_read and jayt_write. Resync: an answer that does not carry the expected prefix is skipped and
logged; a `?;` ends the wait with an error; at timeout the first skipped answer, or nothing, is the error.
"""
from __future__ import annotations

import json
import random
from dataclasses import dataclass, field
from pathlib import Path

import protocol_gate as pg
from fake_radio import TransportClosed
from protocol_frames import Ft3185Spec, Ftx1Spec, checksum, parse_keyed

ABORT_REASONS = ['wrong_radio', 'no_answer', 'model_mismatch', 'usage_mismatch', 'bad_frame', 'block_timeout', 'block_short',
                 'block_bcc', 'block_echo', 'no_ack', 'restart_timeout', 'readback_failed', 'disconnect', 'timeout',
                 'truncated', 'bad_checksum', 'bad_address', 'unexpected_frame', 'request_in_gap', 'bad_request',
                 'radio_in_transmit_mode', 'incomplete']
REFUSE_REASONS = ['backup_dir_missing', 'no_ve0', 'model_mismatch', 'usage_mismatch', 'firmware_too_old',
                  'wrong_radio', 'no_answer', 'target_size', 'link_change', 'firmware_mismatch', 'not_admitted', 'wrong_model', 'no_backup',
                  'backup_model']
REASONS = sorted(set(ABORT_REASONS + REFUSE_REASONS))
READ_KEY = Ftx1Spec().read_key   # the key jayt uses for reads (the writer's backup too), from sequence_facts


class Abort(Exception):
    def __init__(self, reason):
        assert reason in ABORT_REASONS, reason
        super().__init__(reason)
        self.reason = reason


class Refuse(Exception):
    def __init__(self, reason):
        assert reason in REFUSE_REASONS, reason
        super().__init__(reason)
        self.reason = reason


@dataclass
class Outcome:
    status: str
    reason: str = None
    image: bytes = None
    details: dict = field(default_factory=dict)


def chunks(start, end, size):
    """(address, length) pieces of [start, end), the first at `start` (not aligned), each at most `size`."""
    return [(a, min(size, end - a)) for a in range(start, end, size)]


def merge_ranges(ranges):
    out = []
    for a, b in sorted(ranges):
        if out and a <= out[-1][1]:
            out[-1][1] = max(out[-1][1], b)
        elif b > a:
            out.append([a, b])
    return [tuple(r) for r in out]


def _guard(fn):
    def run(self, *a, **kw):
        try:
            return fn(self, *a, **kw)
        except Abort as e:
            return Outcome('aborted', e.reason, details=dict(self.details))
        except Refuse as e:
            return Outcome('refused', e.reason, details=dict(self.details))
        except pg.Refused as e:
            return Outcome('refused', 'not_admitted', details=dict(self.details, gate=str(e)))
        except TransportClosed:
            return Outcome('aborted', 'disconnect', details=dict(self.details))
    run.__name__ = fn.__name__
    return run


# ---------------------------------------------------------------------------------------------- FTX-1

class Ftx1Host:
    def __init__(self, transport, *, path='read', opt_ins=frozenset(), seed=7):
        self.t, self.path, self.opt_ins = transport, path, frozenset(opt_ins)
        self.spec = Ftx1Spec()
        self.gate = pg.Gate.load('ftx1', path, self.opt_ins)
        self.link = pg.Link(transport, self.gate)
        self.rng = random.Random(seed)
        self.details = {}
        self.skipped = []          # stray or late answers the resync rule skipped

    # ---- plumbing
    def _send(self, frame, label):
        entry = self.link.send(frame)
        self.t.annotate(label, entry)

    def _ascii(self, timeout):
        return self.t.read_until(b';', timeout)

    def _expect(self, prefix, timeout):
        """('ok', frame) | ('error', frame) for `?;` | ('none', first skipped answer or None)."""
        deadline = self.t.now + timeout
        first_skipped = None
        while True:
            frame = self._ascii(max(deadline - self.t.now, 0.001))
            if not frame:
                return 'none', first_skipped
            if not frame.endswith(b';'):
                self.skipped.append(frame)
                return 'none', first_skipped or frame
            if frame.startswith(prefix):
                return 'ok', frame
            if frame == self.spec.error_answer:
                return 'error', frame
            self.skipped.append(frame)
            first_skipped = first_skipped or frame
            if self.t.now >= deadline:
                return 'none', first_skipped

    def _read_upto(self, size, timeout, idle=None):
        idle = self.spec.idle_gap[0] if idle is None else idle
        buf = b''
        chunk = self.t.read(size, timeout)
        while chunk:
            buf += chunk
            if len(buf) >= size:
                break
            chunk = self.t.read(size - len(buf), idle)
        return buf

    # ---- identity
    def _baud_search(self):
        for baud in self.spec.baud_candidates:
            self.t.set_baud(baud)
            self.t.drain(0.05)
            self._send(self.spec.ve_request(0), 'baud search VE0 at %d' % baud)
            kind, _ = self._expect(b'VE0', 0.3)
            if kind == 'ok':
                self.details['baud'] = baud
                return
        raise Abort('no_answer')

    def identify(self, timeout=1.0, a1a2=True):
        s, d = self.spec, self.details
        self.t.drain(0.05)
        self._send(s.id_request, 'ID request')
        kind, frame = self._expect(b'ID', timeout)
        d['id'] = frame[2:-1].decode('ascii') if kind == 'ok' else None
        if kind == 'ok' and frame != s.id_answer():
            raise Abort('wrong_radio')
        d['ve'], kinds = {}, {}
        for unit in range(s.unit_count):
            self._send(s.ve_request(unit), 'VE%d request' % unit)
            kinds[unit], frame = self._expect(('VE%d' % unit).encode(), timeout)
            d['ve'][str(unit)] = frame[3:-1].decode('ascii') if kinds[unit] == 'ok' else None
        # VE4 answering means a SPA-1 is attached (Optima); `?;` means none (Field); silence or anything else is unknown
        d['variant'] = {'ok': 'optima', 'error': 'field'}.get(kinds[self.spec.variant_unit], 'unknown')
        if not a1a2:
            return
        self.t.drain(0.05)
        self._send(s.a2_request, 'A2 request')
        d['model'] = s.parse_a2(self._read_upto(s.a2_answer_size, timeout))
        self.t.drain(0.05)
        self._send(s.a1_request, 'A1 request')
        d['usage'] = s.parse_a1(self._read_upto(s.a1_answer_size, timeout))
        self.t.drain(0.05)

    def _check_identity(self, refuse):
        d, s = self.details, self.spec
        fail = Refuse if refuse else Abort
        if d.get('model') is None or d.get('usage') is None:
            raise fail('no_answer')
        if d['model'] != s.model_code:
            raise fail('model_mismatch')
        if d['usage'] != s.usage:
            raise fail('usage_mismatch')

    # ---- blocks
    def plan(self, kind):
        s = self.spec
        if kind == 'rt':
            return chunks(0, -(-s.end_limit // s.block) * s.block, s.block)
        if kind == 'adms':
            return [c for name in s.default_regions for c in chunks(s.regions[name]['start'], s.regions[name]['end'], s.block)]
        return []

    def read_block(self, addr, n, key=READ_KEY, timeout=1.0, retries=0):
        s = self.spec
        for attempt in range(retries + 1):
            self._send(s.a0r_request(addr, n, key), 'A0R request')
            try:
                return self._parse_block(self._read_upto(s.block + 11, timeout), addr, n)
            except Abort:
                if attempt == retries:
                    raise
                self.t.drain(self.spec.backup_retry_drain)

    def _parse_block(self, buf, addr, n):
        s = self.spec
        if not buf:
            raise Abort('block_timeout')
        p = parse_keyed(buf, s.a0r) if len(buf) >= 11 else None
        if p is None:
            raise Abort('block_short')
        _key, plain, ok = p
        if not ok:
            raise Abort('block_bcc' if len(buf) == s.block + 11 else 'block_short')
        if int.from_bytes(plain[:3], 'big') != addr or int.from_bytes(plain[3:5], 'big') != n:
            raise Abort('block_echo')
        if len(buf) not in (s.block + 11, n + 11):
            raise Abort('block_short')
        return plain[5:5 + n]

    # ---- reads
    @_guard
    def read(self, plan='rt', *, baud=None, a1a2=True, ex_keys=(), cat=False, p105=False):
        s, d = self.spec, self.details
        if baud is None:
            baud = s.default_baud
        if baud == 'auto':
            self._baud_search()
        else:
            self.t.set_baud(baud)
        self.identify(1.0, a1a2)
        if a1a2:
            self._check_identity(False)
        image, covered = bytearray(s.usage), []
        for addr, n in self.plan(plan):
            data = self.read_block(addr, n)
            take = max(0, min(n, s.usage - addr))
            image[addr:addr + take] = data[:take]
            covered.append((addr, addr + take))
            self.t.sleep(0.01)
        d['covered'] = merge_ranges(covered)
        if plan != 'none' and len(image) > max(s.accessory) and all(any(a <= off < b for a, b in covered) for off in s.accessory):
            d['variant_agrees'] = (d['variant'] == 'optima') == (image[self.spec.accessory[0]] != 0)
        d['ex'] = {k: self._read_ex(k, 'EX read') for k in ex_keys}
        if cat:
            d['cat'] = {f.decode('latin-1'): self._read_ascii(f, f[:-1], 'CAT read') for f in s.cat_reads}
        if p105:
            d['p105'] = {k: self._read_ex(k, 'P1 05 read') for k in s.p105_keys}
        return Outcome('completed', image=bytes(image) if plan != 'none' else None, details=dict(d))

    def _read_ascii(self, frame, prefix, label):
        self._send(frame, label)
        kind, got = self._expect(prefix, 1.0)
        return got[len(prefix):-1].decode('latin-1') if kind == 'ok' else None

    def _read_ex(self, key, label):
        digits = key.replace('-', '').encode('ascii')
        return self._read_ascii(b'EX' + digits + b';', b'EX' + digits, label)

    # ---- writes
    def _chunk_plan(self, pmg, rt_extra):
        s = self.spec
        names = s.default_regions + (['PMG'] if pmg else [])
        out = [c for n in names for c in chunks(s.regions[n]['start'], s.regions[n]['end'], s.block)]
        if rt_extra:
            out += [c for n in ('BAND-STACK TAIL', 'QMB HEAD') for c in chunks(s.regions[n]['start'], s.regions[n]['end'], s.block)]
        return out

    def _set_frames(self, ex_target, cat_target):
        """Sets in the order jayt sends them: EX ascending, link items last; then the CAT sets."""
        s = self.spec
        keys = sorted(ex_target, key=lambda k: (k in s.gated_keys, k))
        ex = [(k, b'EX' + k.replace('-', '').encode('ascii') + ex_target[k].encode('latin-1') + b';') for k in keys]
        cat = [(f, f.encode('latin-1')) for f in cat_target]
        return ex, cat

    def _cat_command(self, frame):
        text = frame.decode('latin-1')
        import re
        return next(f['command'] for f in self.spec.cat_set_forms if re.fullmatch(f['pattern'], text))

    @_guard
    def write(self, target, *, live=False, backup_dir=None, force=False, pmg=False, ex_target=None, cat_target=(),
              restart_wait=3.0, restart_limit=None, backup_ve0=None):
        s, d = self.spec, self.details
        if self.path != 'write':
            raise ValueError('a write needs a host built for the write path')
        ex_target, target = dict(ex_target or {}), bytes(target)
        ex_sets, cat_sets = self._set_frames(ex_target, cat_target)
        rt_extra = 'rt_extra' in self.opt_ins
        blocks = self._chunk_plan(pmg, rt_extra)
        if len(target) != s.usage:
            raise Refuse('target_size')
        # plan: every set frame and (for a dry run, and for force) every block frame goes through the gate first
        for k, frame in ex_sets:
            try:
                self.gate.check(frame)
            except pg.Refused:
                raise Refuse('link_change' if k in s.gated_keys and s.gated_keys[k] not in self.opt_ins else 'not_admitted')
        for _f, frame in cat_sets:
            self.gate.check(frame)
        planned = [s.a0w_request(a, target[a:a + n], 1) for a, n in blocks]
        for frame in planned:
            self.gate.check(frame)
        if not live:
            return Outcome('dry_run', details={'planned_blocks': len(planned), 'planned_ex': len(ex_sets), 'planned_cat': len(cat_sets)})
        if backup_dir is None:
            raise Refuse('backup_dir_missing')
        self.t.set_baud(s.default_baud)
        try:
            self.identify(2.0)
        except Abort as e:
            raise Refuse(e.reason) if e.reason in REFUSE_REASONS else e
        self._identity_gate(backup_ve0)
        backup = self._backup(backup_dir)
        todo = [(a, n) for a, n in blocks if force or target[a:a + n] != backup['image'][a:a + n]]
        d['blocks_written'] = len(todo)
        for a, n in todo:
            self.t.sleep(0.01)
            self._send(s.a0w_request(a, target[a:a + n], self.rng.randint(1, 255)), 'A0W request')
            if not s.is_a0w_ack(self._read_upto(s.ack_size, 2.0)):
                raise Abort('no_ack')           # PS9 is not sent
        diffs = []
        if todo:
            self.t.sleep(0.15)
            self._send(s.ps9, 'PS9')
            self.t.sleep(restart_wait)
            self._await_restart(s.restart_limit if restart_limit is None else restart_limit)
            for a, n in todo:
                try:
                    got = self.read_block(a, n, key=self.rng.randint(1, 255), timeout=2.0)
                except Abort as e:
                    raise Abort('readback_failed') from e
                diffs += [a + i for i in range(n) if got[i] != target[a + i] and not self._ignored(a + i)]
        d['readback_differences'] = len(diffs)
        rejected, mismatched = self._write_settings(ex_sets, cat_sets, backup)
        d['rejected'], d['setting_mismatches'] = rejected, mismatched
        differs = bool(diffs or mismatched)
        return Outcome('written_different' if differs else 'completed', details=dict(d))

    def _ignored(self, offset):
        return any(r['start'] <= offset < r['end'] for r in self.spec.ignore_readback)

    def _identity_gate(self, backup_ve0=None):
        d, s = self.details, self.spec
        if d['id'] is not None and d['id'] != s.radio_id:
            raise Refuse('wrong_radio')
        if d['ve'].get('0') is None:
            raise Refuse('no_ve0')
        self._check_identity(True)
        ver = d['ve']['0']
        if (int(ver[:2]), int(ver[2:])) < s.min_firmware:
            raise Refuse('firmware_too_old')
        if backup_ve0 is not None and backup_ve0 != ver:     # a backup from an earlier session: same firmware as now
            raise Refuse('firmware_mismatch')

    def _backup(self, backup_dir):
        """The full backup, before the first write frame: every block of the rt plan, every EX read of the read allowlist and,
        with the cat_settings opt-in, the 22 CAT reads. The identity (with VE0) is saved with it."""
        s = self.spec
        image = bytearray()
        for addr, n in self.plan('rt'):
            image += self.read_block(addr, n, retries=1, timeout=2.0)
            self.t.sleep(0.01)
        image = bytes(image[:s.usage])
        ex = {k: self._read_ex(k, 'EX backup read') for k in sorted(s.ex_read_keys)}
        cat = {}
        if 'cat_settings' in self.opt_ins:
            for read in s.cat_reads:
                cat[read.decode('latin-1')] = self._read_ascii(read, read[:-1], 'CAT backup read')
        out = Path(backup_dir) / 'ftx1-backup'
        out.mkdir(parents=True, exist_ok=True)
        (out / 'backup.img').write_bytes(image)
        (out / 'backup.json').write_text(json.dumps({'identity': self.details, 'ex': ex, 'cat': cat}, indent=2, default=str) + '\n', encoding='utf-8')
        return {'image': image, 'ex': ex, 'cat': cat}

    def _await_restart(self, limit):
        deadline = self.t.now + limit
        while self.t.now < deadline:
            self.t.drain(0.05)
            self._send(self.spec.ve_request(0), 'restart probe VE0')
            if self._expect(b'VE0', 1.0)[0] == 'ok':
                return
        raise Abort('restart_timeout')

    def _write_settings(self, ex_sets, cat_sets, backup):
        s = self.spec
        rejected, mismatched = [], []
        for key, frame in ex_sets:
            want = frame[8:-1].decode('latin-1')
            if backup['ex'].get(key) is not None and backup['ex'][key].rstrip('\0 ') == want.rstrip('\0 '):
                continue
            self._send(frame, 'EX set')
            if b'?' in self.t.drain(0.03 + self.t.line_time(len(frame))):
                rejected.append(key)
                continue
            if key in s.gated_keys:
                continue                      # link items change the serial link and are never read back
            got = self._read_ex(key, 'EX read-back')
            if got is None or got.rstrip('\0 ') != want.rstrip('\0 '):
                mismatched.append(key)
        for text, frame in cat_sets:
            command = self._cat_command(frame)
            params = text[len(command):-1]
            if backup['cat'].get(command + ';') == params:
                continue
            self.t.sleep(0.05)
            self._send(frame, 'CAT set')
            if b'?' in self.t.drain(0.03):
                rejected.append(text)
                continue
            read = (command + ';').encode('latin-1')
            if self._read_ascii(read, read[:-1], 'CAT read-back') != params:
                mismatched.append(text)
        return rejected, mismatched


# ---------------------------------------------------------------------------------------------- FT-3185

class Ft3185Host:
    def __init__(self, transport, *, path='read', target=None):
        self.t, self.path = transport, path
        self.spec = Ft3185Spec()
        self.gate = pg.Gate.load('ft3185', path, target=target)
        self.link = pg.Link(transport, self.gate)
        self.target = target
        self.details = {}

    def _send(self, frame, label):
        self.t.annotate(label, self.link.send(frame))

    def _read_exact(self, n, timeout, reason):
        buf = b''
        while len(buf) < n:
            chunk = self.t.read(n - len(buf), timeout)
            if not chunk:
                raise Abort(reason)
            buf += chunk
        return buf

    def _wait_start(self, start_timeout):
        s, discarded = self.spec, 0
        while True:
            b = self.t.read(1, start_timeout)
            if not b:
                raise Abort('timeout')
            if b[0] == 0x53:
                break
            discarded += 1
        rest = self._read_exact(3, 5.0, 'truncated')
        self.details['discarded'] = discarded
        if b + rest != s.start:
            raise Abort('bad_frame')

    def _start_phase(self, start_timeout, frame_timeout):
        """Acknowledge the start frame, then every repeat of it (quirk start_repeat) until the first real frame.

        Returns that first byte. Until it arrives the wait is the start wait."""
        s, repeats = self.spec, 0
        self._wait_start(start_timeout)
        self._send(s.ack, 'ACK start')
        while True:
            first = self.t.read(1, start_timeout)
            if not first:
                raise Abort('timeout')
            if first[0] != 0x53:
                break
            repeats += 1
            rest = self._read_exact(3, frame_timeout, 'truncated')
            self.details['start_repeats'] = repeats
            if first + rest != s.start:
                raise Abort('bad_frame')
            self._send(s.ack, 'ACK start')
        return first

    @_guard
    def read(self, start_timeout=300.0, frame_timeout=5.0):
        s = self.spec
        first = self._start_phase(start_timeout, frame_timeout)
        image, got = bytearray(s.image_size), set()
        frames = 0
        while True:
            if first is None:
                first = self.t.read(1, frame_timeout)
                if not first:
                    raise Abort('timeout')
            if first[0] == 0x45:
                rest = self._read_exact(2, frame_timeout, 'truncated')
                if first + rest != s.end:
                    raise Abort('bad_frame')
                self._send(s.ack, 'ACK end')
                break
            if first[0] != 0x54:
                raise Abort('unexpected_frame')          # in particular a write-mode request: not answered
            length = self._read_exact(1, frame_timeout, 'truncated')[0]
            if length < 4:
                raise Abort('bad_frame')
            body = self._read_exact(length, frame_timeout, 'truncated')
            frame = first + bytes([length]) + body
            if frame[-1] != checksum(frame[:-1]):
                raise Abort('bad_checksum')
            addr, data = int.from_bytes(frame[2:4], 'big'), frame[4:-1]
            if addr + len(data) > s.image_size:
                raise Abort('bad_address')
            image[addr:addr + len(data)] = data
            got.update(range(addr, addr + len(data)))
            frames += 1
            self._send(s.ack, 'ACK data')
            first = None
        need = set(range(s.image_size)) - {i for a, b in s.gap for i in range(a, b)}
        if need - got:
            raise Abort('incomplete')
        return Outcome('completed', image=bytes(image), details={'data_frames': frames, **self.details})

    @_guard
    def write(self, target, *, live=False, backup=None, start_timeout=300.0, frame_timeout=5.0):
        s = self.spec
        target = bytes(target)
        if self.path != 'write':
            raise ValueError('a write needs a host built for the write path')
        if len(target) != s.image_size:
            raise Refuse('target_size')
        if target[:6] != s.model_code:
            raise Refuse('wrong_model')
        if backup is None:
            raise Refuse('no_backup')
        if len(backup) != s.image_size or bytes(backup[:6]) != s.model_code:
            raise Refuse('backup_model')
        if not live:
            planned = [s.host_data(a, target[a:a + n]) for a, n in s.default_plan()]
            for frame in planned:
                self.gate.check(frame)
            return Outcome('dry_run', details={'planned_frames': len(planned)})
        first = self._start_phase(start_timeout, frame_timeout)
        requests = 0
        while True:
            if first is None:
                first = self.t.read(1, frame_timeout)
                if not first:
                    raise Abort('timeout')
            if first[0] == 0x45:
                rest = self._read_exact(2, frame_timeout, 'truncated')
                if first + rest != s.end:
                    raise Abort('bad_frame')
                self._send(s.ack, 'ACK end')
                repeats = self.details.get('start_repeats')
                return Outcome('completed', details={'requests': requests, **({'start_repeats': repeats} if repeats else {})})
            if first[0] == 0x54:
                raise Abort('radio_in_transmit_mode')     # the radio is still sending: not answered
            if first[0] != 0x52:
                raise Abort('unexpected_frame')
            req = first + self._read_exact(5, frame_timeout, 'truncated')
            addr, n = int.from_bytes(req[2:4], 'big'), req[4]
            if req[1] != 4 or req[5] != checksum(req[:5]):
                raise Abort('bad_request')
            if not 1 <= n <= s.max_len or addr + n > s.image_size:
                raise Abort('bad_address')
            if s.touches_gap(addr, n):
                raise Abort('request_in_gap')              # never answered
            requests += 1
            self._send(s.host_data(addr, target[addr:addr + n]), 'R data')
            first = None
