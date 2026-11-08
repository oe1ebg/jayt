"""Protocol conformance corpus: transcripts of host <-> fake radio exchanges (SPEC R8, R22), generated deterministically.

`generate(dd)` returns {path relative to conformance/: bytes} for conformance/protocol/: the two synthetic FTX-1 images,
`frames.json` (byte-exact example frames) and one `<scenario>.transcript.json` per scenario of SCENARIOS. tools/make_fixtures.py
writes them and lists them in MANIFEST.json.

A transcript is made by running the reference host (tools/protocol_host.py) against a fake radio (tools/fake_radio.py) configured by
the scenario, and recording both directions. `replay` runs the same host against a scripted radio built from the recorded events
only, so a transcript can be checked without the fake radio, the way another implementation does it: a radio event is released
once every host event before it has been sent; the host must send exactly the recorded host events and reach the recorded outcome.

Everything here is synthetic: the FTX-1 images come from the ADMS-19 case builders of make_fixtures with made-up channels; the
FT-3185 images are the conformance images. No command string is copied into the host or the gate from here; the scenarios only
name keys and values to read or set.
"""
from __future__ import annotations

import hashlib
import json
import tempfile
from pathlib import Path

import fake_radio as fr
import protocol_gate as pg
import protocol_gate_corpus
import protocol_host as ph
from protocol_frames import Ft3185Spec, Ftx1Spec, keyed_frame, parse_keyed

ROOT = Path(__file__).resolve().parents[1]
CONFORMANCE = ROOT / 'conformance'
DIR = 'protocol'
SPA1_FLAG = 0x3CA3                    # accessory flag byte; see fake_radio.ACCESSORY_SPA1
INLINE_MAX = 64                       # frames up to this size are written as hex; larger ones as block references


def sha256(b):
    return hashlib.sha256(bytes(b)).hexdigest()


# ---------------------------------------------------------------------------------------------- images

def ftx1_images(dd):
    """base: the ADMS-19 'basic' case image; target: the same radio after a few edits (one channel renamed and one added,
    another retuned, a HOME frequency); target_extra: target plus bytes in the two ranges only the rt_extra opt-in may write."""
    import make_fixtures as mf
    base, _, _, _ = mf.build_image(dd, mf.case_basic())
    c = mf.case_basic()
    del c.slots[9]
    c.ch(9, 'TEST 2', 7150000, mode='LSB')
    c.ch(2, 'CHARLIE', 146520000)
    c.home[0]['rec']['freq_hz'] = 145000000
    target, _, _, _ = mf.build_image(dd, c)
    sp = Ftx1Spec()
    patches = [{'offset': sp.regions['BAND-STACK TAIL']['start'] + 4, 'hex': '5aa5'},
               {'offset': sp.regions['QMB HEAD']['start'] + 9, 'hex': '01c3'}]
    return {
        'base': {'bytes': base, 'path': '%s/ftx1_base.bin' % DIR},
        'target': {'bytes': target, 'path': '%s/ftx1_target.bin' % DIR},
        'target_extra': {'bytes': apply_patches(target, patches), 'from': 'target', 'patches': patches},
    }


def ft3185_images():
    import ft3185_fixtures as ff
    by_name = {c.name: c for c in ff.all_cases() if c.kind == 'image'}
    out = {}
    for name, key in (('basic', 'base'), ('blocks', 'target')):
        data = ff.build_case(by_name[name])[0]
        out[key] = {'bytes': data, 'path': 'files/synthetic_ft3185_image_%s.bin' % name}
    patches = [{'offset': 0, 'hex': '58'}]          # model code AH087N -> XH087N
    out['target_wrong_model'] = {'bytes': apply_patches(out['target']['bytes'], patches), 'from': 'target', 'patches': patches}
    return out


def apply_patches(data, patches):
    b = bytearray(data)
    for p in patches:
        raw = bytes.fromhex(p['hex'])
        b[p['offset']:p['offset'] + len(raw)] = raw
    return bytes(b)


def image_defs(images, used):
    """The `images` object of a transcript: the named images (and what they derive from) a scenario uses."""
    names = set(used)
    for n in list(names):
        while 'from' in images[n]:
            n = images[n]['from']
            names.add(n)
    out = {}
    for n in sorted(names):
        im = images[n]
        d = {'path': im['path']} if 'path' in im else {'from': im['from'], 'patches': im['patches']}
        d['sha256'] = sha256(im['bytes'])
        out[n] = d
    return out


def load_images(defs, conformance=CONFORMANCE):
    """Resolve a transcript's `images` to {name: bytes}, checking each digest."""
    out = {}

    def get(name):
        if name not in out:
            d = defs[name]
            data = (Path(conformance) / d['path']).read_bytes() if 'path' in d else apply_patches(get(d['from']), d['patches'])
            if sha256(data) != d['sha256']:
                raise ValueError('image %s does not match its digest' % name)
            out[name] = data
        return out[name]
    for n in defs:
        get(n)
    return out


# ---------------------------------------------------------------------------------------------- event encoding

def _slice(spec, img, addr, n):
    return (bytes(img) + b'\xff' * max(0, spec.end_limit - len(img)))[addr:addr + n]


def encode_bytes(data, images, spec):
    """{'hex': ...} or, for a block frame whose data are a slice of a named image, {'block': ...}."""
    data = bytes(data)
    if len(data) <= INLINE_MAX:
        return {'hex': data.hex(' ')}
    for cmd, kind in ((spec.a0r, 'a0r_answer'), (spec.a0w, 'a0w_request')):
        p = parse_keyed(data, cmd) if data.startswith(cmd) else None
        if p is None or not p[2] or len(p[1]) < 5:
            continue
        key, plain, _ = p
        addr, n = int.from_bytes(plain[:3], 'big'), int.from_bytes(plain[3:5], 'big')
        for name, img in images.items():
            if decode_block({'frame': kind, 'addr': addr, 'len': n, 'key': key, 'data': name}, images, spec) == data:
                return {'block': {'frame': kind, 'addr': addr, 'len': n, 'key': key, 'data': name}}
    return {'hex': data.hex()}


def decode_block(b, images, spec):
    data = _slice(spec, images[b['data']], b['addr'], b['len'])
    if b['frame'] == 'a0r_answer':
        return spec.a0r_answer(b['addr'], b['len'], data, b['key'])
    return spec.a0w_request(b['addr'], data, b['key'])


def encode_events(trace, images):
    spec = Ftx1Spec()
    out = []
    for ev in trace:
        e = {'dir': ev['dir'], 'label': ev['label']}
        if 'entry' in ev:
            e['entry'] = ev['entry']
        if ev.get('event'):
            e['event'] = ev['event']
        else:
            e.update(encode_bytes(ev['data'], images, spec))
        if ev.get('lost'):
            e['lost'] = True
        out.append(e)
    return out


def decode_events(events, images):
    """Transcript events -> the trace form of fake_radio.Transport: {'dir', 'label', 'data' | 'event', 'entry', 'lost'}."""
    spec = Ftx1Spec()
    out = []
    for e in events:
        ev = {'dir': e['dir'], 'label': e['label']}
        if 'entry' in e:
            ev['entry'] = e['entry']
        if 'event' in e:
            ev['event'] = e['event']
        elif 'block' in e:
            ev['data'] = decode_block(e['block'], images, spec)
        else:
            ev['data'] = bytes.fromhex(e['hex'])
        if e.get('lost'):
            ev['lost'] = True
        out.append(ev)
    return out


def digests(trace):
    h = {'h2r': hashlib.sha256(), 'r2h': hashlib.sha256()}
    for ev in trace:
        if 'data' in ev and not ev.get('lost'):
            h[ev['dir']].update(ev['data'])
    return {k: v.hexdigest() for k, v in h.items()}


# ---------------------------------------------------------------------------------------------- scripted radio

class ReplayMismatch(AssertionError):
    pass


class ScriptedRadio:
    """A radio that plays back recorded events: after each host frame it releases the radio events that follow it."""

    def __init__(self, trace):
        self.events, self.i = trace, 0

    def _take(self):
        out = []
        while self.i < len(self.events) and self.events[self.i]['dir'] == 'r2h':
            ev = self.events[self.i]
            self.i += 1
            out.append(fr.Emission(ev['label'], disconnect=True) if ev.get('event') else fr.Emission(ev['label'], ev['data']))
        return out

    def _expect_host(self, data, lost):
        if self.i >= len(self.events) or self.events[self.i]['dir'] != 'h2r':
            raise ReplayMismatch('the host sent %s, but the transcript expects no host frame here' % data[:16].hex())
        ev = self.events[self.i]
        if ev['data'] != data or bool(ev.get('lost')) != lost:
            raise ReplayMismatch('host frame %d differs: sent %s, transcript has %s' % (self.i, data[:16].hex(), ev['data'][:16].hex()))
        self.i += 1

    def start(self, t):
        return self._take()

    def on_write(self, data, t):
        self._expect_host(bytes(data), False)
        return self._take()

    def on_lost_write(self, data):
        self._expect_host(bytes(data), True)


# ---------------------------------------------------------------------------------------------- scenarios

def S(name, radio, sequence, path, doc, call, args, radio_config, opt_ins=(), images=('base',)):
    return {'scenario': name, 'radio': radio, 'sequence': sequence, 'path': path, 'opt_ins': sorted(opt_ins), 'doc': doc,
            'host': {'call': call, 'args': args}, 'radio_config': radio_config, 'uses': list(images)}


EX_READ = ['01-01-01', '01-02-03', '04-02-05', '01-03-37']     # 01-03-37 is a key the radio does not have
IMG = lambda name: {'$image': name}                            # noqa: E731
OPTIMA = [{'offset': SPA1_FLAG, 'hex': '01'}]                  # SPA-1 attached: VE4 answers
BLOCK_FAULT = lambda mode, nth, **kw: [dict(on='A0R', nth=nth, mode=mode, **kw)]   # noqa: E731
WRITE = {'live': True, 'target': IMG('target'), 'backup_dir': 'outside'}
WRITE_CFG = {'image': 'base', 'restart_s': 1.0}


def ftx1_scenarios():
    f1 = 'FTX-1'
    return [
        S('ftx1_read_ok', 'ftx1', 'jayt_read', 'read',
          'Optima read at 38400: identity (ID, VE0..VE5, A2, A1), the 126 blocks of the rt plan, four EX reads, one of them for a key the '
          'radio does not have (`?;`). The image equals the radio image; the accessory flag in the image agrees with the VE4 answer.',
          'read', {'plan': 'rt', 'ex_keys': EX_READ}, {'image': 'base', 'patches': OPTIMA}),
        S('ftx1_read_cat_settings', 'ftx1', 'jayt_read', 'read',
          'Field radio, no image: identity and the 22 settings reads, admitted only by the cat_settings opt-in.',
          'read', {'plan': 'none', 'cat': True}, {'image': 'base'}, opt_ins=['cat_settings']),
        S('ftx1_read_p105', 'ftx1', 'jayt_read', 'read',
          'The ten P1 05 value reads with the p105 opt-in: the DAY..MINUTE items have width 0 and answer `?;`.',
          'read', {'plan': 'none', 'p105': True}, {'image': 'base'}, opt_ins=['p105']),
        S('ftx1_read_p105_gated', 'ftx1', 'jayt_read', 'read',
          'The same request without the p105 opt-in: the gate refuses the first P1 05 read, nothing of it is sent.',
          'read', {'plan': 'none', 'p105': True}, {'image': 'base'}),
        S('ftx1_read_resync', 'ftx1', 'jayt_read', 'read',
          'EX reads with a stray answer before the first answer, a late answer (held until after the next request) and a `?;` for a '
          'key the radio does not have: the resync rule skips the strays, so a stray costs at most one value.',
          'read', {'plan': 'none', 'ex_keys': ['01-01-01', '01-02-03', '04-02-05', '01-03-37']},
          {'image': 'base', 'faults': [{'on': 'EXR', 'key': '01-01-01', 'mode': 'stray', 'frame': '49 44 30 38 34 30 3b'},
                                       {'on': 'EXR', 'key': '01-02-03', 'mode': 'late'}]}),
        S('ftx1_read_wrong_radio', 'ftx1', 'jayt_read', 'read',
          'The ID answer is not the one of this radio: the read aborts after the first answer.',
          'read', {'plan': 'rt'}, {'image': 'base', 'faults': [{'on': 'ID', 'mode': 'wrong', 'value': '0841'}]}),
        S('ftx1_read_no_answer', 'ftx1', 'jayt_read', 'read',
          'Baud search against a radio that answers at no listed rate: VE0 is tried at the five rates, then the read aborts.',
          'read', {'plan': 'rt', 'baud': 'auto'}, {'image': 'base', 'line_baud': 1200}),
        S('ftx1_read_block_timeout', 'ftx1', 'jayt_read', 'read',
          'No answer to the fifth block read: a read does not retry, it aborts.',
          'read', {'plan': 'rt'}, {'image': 'base', 'faults': BLOCK_FAULT('timeout', 5)}),
        S('ftx1_read_short_answer', 'ftx1', 'jayt_read', 'read',
          'A complete but shorter answer (512 data bytes) to a request for 1024: the echoed length differs, the read aborts.',
          'read', {'plan': 'rt'}, {'image': 'base', 'faults': BLOCK_FAULT('short', 3, n=512)}),
        S('ftx1_read_bad_checksum', 'ftx1', 'jayt_read', 'read',
          'The checksum of the fourth block answer is wrong: the read aborts.',
          'read', {'plan': 'rt'}, {'image': 'base', 'faults': BLOCK_FAULT('bad_bcc', 4)}),
        # ---- write
        S('ftx1_write_dry_run', 'ftx1', 'jayt_write', 'write',
          'No live flag: the write plans every block, EX set and CAT set, runs them through the gate and sends nothing.',
          'write', {'live': False, 'target': IMG('target'), 'ex_target': {'01-01-01': '+05'}}, {'image': 'base'},
          images=['base', 'target']),
        S('ftx1_write_ok', 'ftx1', 'jayt_write', 'write',
          'Live write of the edited target: identity, full backup (126 blocks and all 402 EX values), the changed blocks, PS9 '
          'after the last acknowledgement, restart with a stray `?;`, read-back of the written blocks (the radio-owned EMG used bit is '
          'ignored), two EX sets read back. The radio ends with the target image (but for the radio-owned bit).',
          'write', dict(WRITE, ex_target={'01-01-01': '+05', '04-02-05': '1'}),
          dict(WRITE_CFG, stray_after_restart=True), images=['base', 'target']),
        S('ftx1_write_cat_settings', 'ftx1', 'jayt_write', 'write',
          'Target equals the backup: no block, no PS9, no restart. With the cat_settings opt-in two CAT settings are changed '
          '(backup read, set, read-back).',
          'write', dict(WRITE, target=IMG('base'), cat_target=['KS030;', 'SD10;']), WRITE_CFG,
          opt_ins=['cat_settings'], images=['base']),
        S('ftx1_write_force_unchanged', 'ftx1', 'jayt_write', 'write',
          'The write of an unchanged backup (force): all 102 blocks of MEM-CH, MEM-CH INFO and HOME, PS9, restart, read-back of all.',
          'write', dict(WRITE, target=IMG('base'), force=True), WRITE_CFG, images=['base']),
        S('ftx1_write_rt_extra', 'ftx1', 'jayt_write', 'write',
          'With the rt_extra opt-in the two ranges only RT writes (band-stack tail, head of QMB) are planned and written; without the '
          'opt-in the gate does not admit them.',
          'write', dict(WRITE, target=IMG('target_extra')), WRITE_CFG, opt_ins=['rt_extra'], images=['target', 'target_extra']),
        S('ftx1_write_no_ack', 'ftx1', 'jayt_write', 'write',
          'No acknowledgement for the second block: the write aborts and PS9 is never sent.',
          'write', WRITE, dict(WRITE_CFG, faults=[{'on': 'A0W', 'nth': 2, 'mode': 'no_ack'}]), images=['base', 'target']),
        S('ftx1_write_disconnect', 'ftx1', 'jayt_write', 'write',
          'The radio goes away instead of acknowledging the second block: the write aborts, PS9 is never sent.',
          'write', WRITE, dict(WRITE_CFG, faults=[{'on': 'A0W', 'nth': 2, 'mode': 'disconnect'}]), images=['base', 'target']),
        S('ftx1_write_restart_timeout', 'ftx1', 'jayt_write', 'write',
          'The radio never answers VE0 after PS9 (the probe limit is 6 s here, 60 s in the sequence): the write aborts.',
          'write', dict(WRITE, restart_limit=6.0), dict(WRITE_CFG, restart_s=1000.0), images=['base', 'target']),
        S('ftx1_write_readback_differs', 'ftx1', 'jayt_write', 'write',
          'The radio acknowledges the first block but does not keep it: the read-back differs outside the ignored range.',
          'write', WRITE, dict(WRITE_CFG, faults=[{'on': 'A0W', 'nth': 1, 'mode': 'drop'}]), images=['base', 'target']),
        S('ftx1_write_refused_model', 'ftx1', 'jayt_write', 'write',
          'The A2 model code is not the radio of this spec: refused before the backup, no write frame reaches the radio.',
          'write', WRITE, dict(WRITE_CFG, forbid_writes=True, faults=[{'on': 'A2', 'mode': 'wrong', 'value': 'AH085X'}]),
          images=['base', 'target']),
        S('ftx1_write_refused_firmware', 'ftx1', 'jayt_write', 'write',
          'VE0 answers a version older than the layout the spec knows: refused before the backup.',
          'write', WRITE, dict(WRITE_CFG, forbid_writes=True, faults=[{'on': 'VE', 'nth': 1, 'mode': 'wrong', 'unit': 0, 'value': '0108'}]),
          images=['base', 'target']),
        S('ftx1_write_refused_firmware_mismatch', 'ftx1', 'jayt_write', 'write',
          'The backup file passed in comes from an earlier session and records VE0 0110; the radio now answers 0113: refused before '
          'the backup, no write frame.',
          'write', dict(WRITE, backup_ve0='0110'), dict(WRITE_CFG, forbid_writes=True), images=['base', 'target']),
        S('ftx1_write_refused_backup_dir_missing', 'ftx1', 'jayt_write', 'write',
          'A live write without a backup directory: refused before any frame.',
          'write', {k: v for k, v in WRITE.items() if k != 'backup_dir'}, dict(WRITE_CFG, forbid_writes=True), images=['base', 'target']),
        S('ftx1_write_refused_link_change', 'ftx1', 'jayt_write', 'write',
          'The settings to write include a CAT link item (03-01-05) and the link_change opt-in is not given: refused before any frame.',
          'write', dict(WRITE, ex_target={'01-01-01': '+05', '03-01-05': '1'}), dict(WRITE_CFG, forbid_writes=True),
          images=['base', 'target']),
    ]


def ft3185_scenarios():
    base = {'image': 'base'}
    read = lambda faults=(): dict(base, mode='read', faults=list(faults))                 # noqa: E731
    write = lambda faults=(): dict(base, mode='write', target='target', faults=list(faults))   # noqa: E731
    wargs = {'live': True, 'target': IMG('target'), 'backup': IMG('base')}
    both = ['base', 'target']
    return [
        S('ft3185_read_ok', 'ft3185', 'jayt_read', 'read',
          'Radio-driven clone read: start frame, 203 data frames (16, 32, 5, 7 and 24 byte units), end frame, each acknowledged. The host '
          'image equals the radio image but for the never-transferred bytes 0x10-0x2F.',
          'read', {}, read()),
        S('ft3185_read_bad_checksum', 'ft3185', 'jayt_read', 'read',
          'The fifth frame carries a wrong checksum: the host stops without acknowledging it, nothing is sent afterwards.',
          'read', {}, read([{'at': 5, 'mode': 'bad_checksum'}])),
        S('ft3185_read_truncated', 'ft3185', 'jayt_read', 'read',
          'A data frame is cut short and the line goes quiet: the read times out inside the frame and aborts.',
          'read', {}, read([{'at': 8, 'mode': 'truncate', 'keep': 12}])),
        S('ft3185_read_write_mode_request', 'ft3185', 'jayt_read', 'read',
          'The radio is in the write mode: after the start frame it sends a request instead of data. The host never answers a request '
          'in a read.',
          'read', {}, read([{'at': 1, 'mode': 'write_request'}])),
        S('ft3185_read_start_repeat', 'ft3185', 'jayt_read', 'read',
          'Quirk start_repeat: the radio ignores the first two acknowledgements of its start frame and sends the start frame again '
          '(after 1.5 s and after 11 s). The host acknowledges every start frame, waits the start wait until the first data frame and '
          'completes the read; the details count the repeats.',
          'read', {}, dict(read(), start_repeats=2, start_repeat_delay=11.0)),
        S('ft3185_write_ok', 'ft3185', 'jayt_write', 'write',
          'Radio-driven clone write: start frame, 203 requests, each answered with the requested slice of the target, end frame, acknowledged. '
          'The radio ends with the target image (but for 0x10-0x2F).',
          'write', wargs, write(), images=both),
        S('ft3185_write_start_repeat', 'ft3185', 'jayt_write', 'write',
          'Quirk start_repeat in a clone write: the radio sends its start frame a second time before the first request. The host '
          'acknowledges both and completes the write; the details count the repeat.',
          'write', wargs, dict(write(), start_repeats=1), images=both),
        S('ft3185_write_request_in_gap', 'ft3185', 'jayt_write', 'write',
          'The tenth request is for 0x10-0x1F, a range that is never transferred: the host does not answer it and stops.',
          'write', wargs, write([{'at': 10, 'mode': 'gap'}]), images=both),
        S('ft3185_write_still_transmit', 'ft3185', 'jayt_write', 'write',
          'The radio is still in the transmit mode: it sends a data frame where a request is due. The host answers nothing.',
          'write', wargs, write([{'at': 1, 'mode': 'still_transmit'}]), images=both),
        S('ft3185_write_disconnect', 'ft3185', 'jayt_write', 'write',
          'The radio goes away in place of the tenth request: the write aborts.',
          'write', wargs, write([{'at': 10, 'mode': 'disconnect'}]), images=both),
        S('ft3185_write_refused_model', 'ft3185', 'jayt_write', 'write',
          'The target image does not carry the model code of this radio: refused before any frame.',
          'write', dict(wargs, target=IMG('target_wrong_model')), dict(write(), target='target_wrong_model'),
          images=['base', 'target_wrong_model']),
    ]


def all_scenarios():
    return ftx1_scenarios() + ft3185_scenarios()


# ---------------------------------------------------------------------------------------------- running a scenario

def _resolve(args, images, workdir):
    out = {}
    for k, v in args.items():
        if isinstance(v, dict) and '$image' in v:
            v = images[v['$image']]
        elif k == 'backup_dir':
            v = str(workdir)
        out[k] = v
    return out


def make_radio(sc, images):
    cfg = dict(sc['radio_config'])
    image = apply_patches(images[cfg.pop('image')], cfg.pop('patches', []))
    opt_ins = frozenset(sc['opt_ins'])
    if sc['radio'] == 'ftx1':
        return fr.FakeFtx1(image, path=sc['path'], opt_ins=opt_ins, **cfg)
    target = images[cfg.pop('target')] if 'target' in cfg else None
    mode = cfg.pop('mode')
    return fr.FakeFt3185(image, mode=mode, target=target, **cfg)


def drive(sc, radio, images, workdir):
    """Run the scenario's host call against `radio`; returns (transport, outcome)."""
    t = fr.Transport(radio)
    args = _resolve(sc['host']['args'], images, workdir)
    if sc['radio'] == 'ftx1':
        host = ph.Ftx1Host(t, path=sc['path'], opt_ins=frozenset(sc['opt_ins']))
    else:
        target = args.get('target') if sc['path'] == 'write' else None
        host = ph.Ft3185Host(t, path=sc['path'], target=target)
    return t, getattr(host, sc['host']['call'])(**args)


def _plain(x):
    if isinstance(x, dict):
        return {str(k): _plain(v) for k, v in x.items()}
    if isinstance(x, (list, tuple)):
        return [_plain(v) for v in x]
    if isinstance(x, bytes):
        return x.hex()
    return x


def outcome_doc(outcome, radio):
    details = _plain(outcome.details)
    return {'status': outcome.status, 'reason': outcome.reason,
            'image_sha256': sha256(outcome.image) if outcome.image is not None else None,
            'radio_image_sha256': sha256(radio.image), 'details': details}


def build_transcript(sc, all_images):
    images = {n: all_images[n]['bytes'] for n in all_images}
    with tempfile.TemporaryDirectory() as work:
        radio = make_radio(sc, images)
        t, outcome = drive(sc, radio, images, work)
    assert not radio.violations, (sc['scenario'], radio.violations)
    used = sc['uses'] + [sc['radio_config']['image']] + ([sc['radio_config']['target']] if 'target' in sc['radio_config'] else [])
    defs = image_defs(all_images, used)
    events = encode_events(t.trace, {n: images[n] for n in defs})
    doc = {'scenario': sc['scenario'], 'radio': sc['radio'], 'sequence': sc['sequence'], 'path': sc['path'], 'opt_ins': sc['opt_ins'],
           'doc': sc['doc'], 'images': defs, 'host': sc['host'], 'radio_config': sc['radio_config'], 'events': events,
           'outcome': outcome_doc(outcome, radio), 'frames_sha256': digests(t.trace)}
    return doc


def replay(doc, conformance=CONFORMANCE):
    """Run the host of `doc` against a scripted radio built from its events. Returns (trace, outcome, radio, images)."""
    images = load_images(doc['images'], conformance)
    trace = decode_events(doc['events'], images)
    radio = ScriptedRadio(trace)
    sc = {'radio': doc['radio'], 'path': doc['path'], 'opt_ins': doc['opt_ins'], 'host': doc['host']}
    with tempfile.TemporaryDirectory() as work:
        t, outcome = drive(sc, radio, images, work)
    return t.trace, outcome, radio, trace


def canonical(trace):
    """Trace without the fields a replay does not compare (none now); kept as one place to change that."""
    return [dict(ev) for ev in trace]


def dump_transcript(doc):
    """JSON with one event per line."""
    head = {k: v for k, v in doc.items() if k != 'events'}
    lines = [json.dumps(ev, ensure_ascii=False) for ev in doc['events']]
    body = json.dumps(head, indent=2, ensure_ascii=False)
    events = '[\n' + ',\n'.join('    ' + ln for ln in lines) + '\n  ]' if lines else '[]'
    text = body[:-2] + ',\n  "events": ' + events + '\n}\n'
    return text.encode('utf-8')


# ---------------------------------------------------------------------------------------------- frame fixtures

def frame_fixtures():
    sp, ft = Ftx1Spec(), Ft3185Spec()
    out = []

    def f1(kind, frame, valid, fields, read, write):
        out.append({'radio': 'ftx1', 'kind': kind, 'hex': frame.hex(' '), 'valid': valid, 'fields': fields, 'gate': {'read': read, 'write': write}})

    f1('a0r_request', sp.a0r_request(0, 1024, 0x30), True, {'key': 0x30, 'address': 0, 'length': 1024}, 'R4', 'R4')
    f1('a0r_request', sp.a0r_request(0x70D6, 1024, 0x30), True, {'key': 0x30, 'address': 0x70D6, 'length': 1024}, 'R4', 'R4')
    f1('a0r_request', sp.a0r_request(0x1F400, 1024, 0xFF), True, {'key': 0xFF, 'address': 0x1F400, 'length': 1024}, 'R4', 'R4')
    bad = bytearray(sp.a0r_request(0, 1024, 0x30))
    bad[-2] ^= 0x01
    f1('a0r_request', bytes(bad), False, {'key': 0x30, 'address': 0, 'length': 1024}, None, None)
    f1('a0w_answer', sp.a0w_ack(0x30), True, {'key': 0x30, 'ack': 6}, None, None)
    f1('a0w_request', sp.a0w_request(28886, bytes(range(1, 6)), 0x55), True, {'key': 0x55, 'address': 28886, 'length': 5}, None, 'W1')
    f1('a1_request', sp.a1_request, True, {}, 'R3', 'R3')
    f1('a2_request', sp.a2_request, True, {}, 'R3', 'R3')
    f1('a1_answer', sp.a1_answer(sp.usage, 0x30), True, {'key': 0x30, 'usage': sp.usage}, None, None)
    f1('a2_answer', sp.a2_answer(sp.model_code, 0, 0x30), True, {'key': 0x30, 'model': sp.model_code, 'mtx_ptn': 0}, None, None)

    def f3(kind, frame, valid, fields, read, write):
        out.append({'radio': 'ft3185', 'kind': kind, 'hex': frame.hex(' '), 'valid': valid, 'fields': fields, 'gate': {'read': read, 'write': write}})

    f3('start', ft.start, True, {}, None, None)
    f3('end', ft.end, True, {}, None, None)
    f3('ack', ft.ack, True, {}, 'R1', 'R1')       # the write path admits the read list too: the first admitting entry
    f3('data', ft.data_frame(0x30, bytes(range(5))), True, {'address': 0x30, 'length': 5}, None, None)
    bad = bytearray(ft.data_frame(0x30, bytes(range(5))))
    bad[-1] ^= 0xFF
    f3('data', bytes(bad), False, {'address': 0x30, 'length': 5}, None, None)
    f3('request', ft.request(0x30, 0x20), True, {'address': 0x30, 'count': 0x20}, None, None)
    f3('host_data', ft.host_data(0x30, bytes(range(5))), True, {'address': 0x30, 'length': 5}, None, 'W2')
    return out


# ---------------------------------------------------------------------------------------------- the corpus

def generate(dd):
    """{path relative to conformance/: bytes} of conformance/protocol/."""
    out = {}
    fx = ftx1_images(dd)
    ft = ft3185_images()
    for name in ('base', 'target'):
        out[fx[name]['path']] = fx[name]['bytes']
    frames = frame_fixtures()
    out['%s/frames.json' % DIR] = (json.dumps({'frames': frames}, indent=2) + '\n').encode('utf-8')
    out['%s/gate_decisions.json' % DIR] = protocol_gate_corpus.generate()
    for sc in all_scenarios():
        pool = fx if sc['radio'] == 'ftx1' else ft
        doc = build_transcript(sc, pool)
        out['%s/%s.transcript.json' % (DIR, sc['scenario'])] = dump_transcript(doc)
    return out
