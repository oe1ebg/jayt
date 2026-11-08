"""Unit tier for tools/protocol_host.py: the reference host driver against the fake radios.

Data-free and fast: the FTX-1 image is zeros with a few made-up bytes, the FT-3185 image is a counter pattern. The corpus of
recorded exchanges (conformance/protocol) is tested in test_protocol_fixtures.py."""
import pathlib
import sys

import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import fake_radio as fr  # noqa: E402
import protocol_host as ph  # noqa: E402
from protocol_frames import Ft3185Spec, Ftx1Spec  # noqa: E402

SP, FT = Ftx1Spec(), Ft3185Spec()
SIZE = SP.usage
REPO = pathlib.Path(__file__).resolve().parents[2]


def image(spa1=False):
    b = bytearray(SIZE)
    for i in range(0, SIZE, 97):
        b[i] = (i // 97) & 255
    if spa1:
        b[0x3CA3] = 1
    return bytes(b)


def setup(path='read', opt_ins=(), img=None, **kw):
    radio = fr.FakeFtx1(img if img is not None else image(), path=path, opt_ins=frozenset(opt_ins), **kw)
    t = fr.Transport(radio)
    return radio, t, ph.Ftx1Host(t, path=path, opt_ins=frozenset(opt_ins))


def labels(t, direction='h2r'):
    return [e['label'] for e in t.trace if e['dir'] == direction]


# ---------------------------------------------------------------- plans
def test_plans():
    _r, _t, h = setup()
    rt, adms = h.plan('rt'), h.plan('adms')
    assert len(rt) == 126 and rt[0] == (0, 1024) and rt[-1] == (125 * 1024, 1024) and h.plan('none') == []
    assert len(adms) == 102 and adms[0] == (28886, 1024) and sum(n for _a, n in adms) == 100125 + 2119 + 445
    assert adms[97] == (28886 + 97 * 1024, 797)                          # the 98th MEM-CH chunk is the short one


# ---------------------------------------------------------------- reads
def test_read_identity_and_image_optima():
    img = image(spa1=True)
    radio, t, h = setup(img=img)
    out = h.read('rt', ex_keys=['01-01-01', '01-03-37'])
    assert out.status == 'completed' and out.image == img
    d = out.details
    assert (d['id'], d['model'], d['usage'], d['variant']) == ('0840', 'AH084M', SIZE, 'optima')
    assert d['ve'] == {'0': '0113', '1': '0110', '2': '0106', '3': '0110', '4': '0114', '5': None}
    assert d['ex'] == {'01-01-01': '+00', '01-03-37': None} and d['variant_agrees'] is True
    assert d['covered'] == [(0, SIZE)]
    assert not radio.violations and radio.ps9_count == 0
    assert labels(t).count('A0R request') == 126


def test_read_field_variant_without_image():
    _r, _t, h = setup()
    out = h.read('none')
    assert out.status == 'completed' and out.image is None and out.details['variant'] == 'field'


def test_adms_plan_covers_only_its_regions():
    _r, _t, h = setup()
    out = h.read('adms')
    assert out.details['covered'] == [(8313, 10877), (28886, SIZE)]
    assert 'variant_agrees' not in out.details                               # 0x3CA3 is outside the plan


def test_baud_search_finds_the_rate_the_radio_listens_at():
    _r, t, h = setup(line_baud=9600)
    out = h.read('none', baud='auto')
    assert out.status == 'completed' and out.details['baud'] == 9600
    assert [l for l in labels(t) if l.startswith('baud search')] == ['baud search VE0 at %d' % b for b in (115200, 38400, 19200, 9600)]


def test_baud_search_without_an_answer_aborts():
    _r, t, h = setup(line_baud=1200)
    out = h.read('none', baud='auto')
    assert (out.status, out.reason) == ('aborted', 'no_answer') and len(t.trace) == 5


def test_wrong_id_aborts_before_anything_else():
    _r, t, h = setup(faults=[{'on': 'ID', 'mode': 'wrong', 'value': '0841'}])
    out = h.read('rt')
    assert (out.status, out.reason) == ('aborted', 'wrong_radio') and len(labels(t)) == 1


def test_a_missing_id_answer_does_not_abort():
    _r, _t, h = setup(faults=[{'on': 'ID', 'mode': 'timeout'}])
    out = h.read('none')
    assert out.status == 'completed' and out.details['id'] is None


@pytest.mark.parametrize('a, b', [('A2', 'model_mismatch'), ('A1', 'usage_mismatch')])
def test_identity_values_must_match_in_a_read_too(a, b):
    value = 'AH085X' if a == 'A2' else 117248
    _r, _t, h = setup(faults=[{'on': a, 'mode': 'wrong', 'value': value}])
    out = h.read('rt')
    assert (out.status, out.reason) == ('aborted', b)


@pytest.mark.parametrize('fault, reason', [
    ({'mode': 'timeout'}, 'block_timeout'), ({'mode': 'bad_bcc'}, 'block_bcc'), ({'mode': 'truncate', 'keep': 600}, 'block_short'),
    ({'mode': 'short', 'n': 512}, 'block_echo'), ({'mode': 'disconnect'}, 'disconnect')])
def test_block_failures_abort_without_retry(fault, reason):
    radio, t, h = setup(faults=[dict(fault, on='A0R', nth=3)])
    out = h.read('rt')
    assert (out.status, out.reason) == ('aborted', reason) and out.image is None
    assert labels(t).count('A0R request') == 3                                # no retry in a read


def test_a_short_exact_answer_is_accepted():
    img = image()
    radio, t, h = setup(img=img, padded=False)
    out = h.read('rt')
    assert out.status == 'completed' and out.image == img


def test_resync_skips_a_stray_and_a_late_answer():
    radio, _t, h = setup(faults=[{'on': 'EXR', 'key': '01-01-01', 'mode': 'stray', 'frame': '49 44 30 38 34 30 3b'},
                                 {'on': 'EXR', 'key': '01-02-03', 'mode': 'late'}])
    out = h.read('none', ex_keys=['01-01-01', '01-02-03', '04-02-05'])
    ex = out.details['ex']
    assert ex['01-01-01'] == '+00' and ex['01-02-03'] is None and ex['04-02-05'] is not None
    assert h.skipped == [b'ID0840;', b'EX010203' + radio.ex['01-02-03'].encode() + b';']   # the stray, then the late answer


def test_cat_settings_need_the_opt_in():
    radio, t, h = setup()
    out = h.read('none', cat=True)
    assert (out.status, out.reason) == ('refused', 'not_admitted') and 'CAT read' not in labels(t)
    radio, t, h = setup(opt_ins={'cat_settings'})
    out = h.read('none', cat=True)
    assert out.status == 'completed' and len(out.details['cat']) == 22 and out.details['cat']['KS;'] == '020'


def test_p105_reads_need_the_opt_in_and_the_radio_never_sees_an_action_key():
    radio, t, h = setup()
    out = h.read('none', p105=True)
    assert (out.status, out.reason) == ('refused', 'not_admitted') and radio.p105_reads == []
    radio, t, h = setup(opt_ins={'p105'})
    out = h.read('none', p105=True)
    assert out.status == 'completed' and len(radio.p105_reads) == 10
    assert out.details['p105']['05-01-02'] is None                            # width 0: the radio answers ?;


# ---------------------------------------------------------------- writes
def tgt():
    b = bytearray(image())
    b[28886 + 10] ^= 0x5A          # MEM-CH, first block
    b[10432 + 3] ^= 0x11           # HOME
    return bytes(b)


def wsetup(tmp_path, **kw):
    radio, t, h = setup('write', restart_s=1.0, **kw)
    return radio, t, h, dict(live=True, backup_dir=str(tmp_path))


def test_dry_run_is_the_default_and_sends_nothing():
    radio, t, h = setup('write')
    out = h.write(tgt(), ex_target={'01-01-01': '+05'})
    assert out.status == 'dry_run' and t.trace == [] and out.details['planned_blocks'] == 102 and out.details['planned_ex'] == 1


def test_a_live_write_needs_a_backup_directory_given(tmp_path):
    radio, t, h = setup('write')
    assert h.write(tgt(), live=True).reason == 'backup_dir_missing'
    assert h.write(tgt()[:-1], live=True, backup_dir=str(tmp_path)).reason == 'target_size'
    assert t.trace == []


def test_successful_write_applies_exactly_the_changed_blocks(tmp_path):
    radio, t, h, kw = wsetup(tmp_path, stray_after_restart=True)
    out = h.write(tgt(), ex_target={'01-01-01': '+05'}, **kw)
    assert (out.status, out.reason) == ('completed', None) and out.details['blocks_written'] == 2
    assert bytes(radio.image) == tgt() and radio.ps9_count == 1 and not radio.violations
    assert radio.ex_sets == [('01-01-01', '+05')]
    saved = tmp_path / 'ftx1-backup' / 'backup.img'
    assert saved.read_bytes() == image()                                       # the backup was saved before the first write frame
    lab = labels(t)
    assert lab.index('PS9') > max(i for i, l in enumerate(lab) if l == 'A0W request')
    assert lab.index('PS9') > lab.index('EX backup read') and all(l != 'EX set' for l in lab[:lab.index('PS9')])


def test_the_backup_is_read_and_saved_before_the_first_write_frame(tmp_path):
    radio, t, h, kw = wsetup(tmp_path)
    h.write(tgt(), **kw)
    first_write = next(i for i, e in enumerate(t.trace) if e['dir'] == 'h2r' and e['label'] == 'A0W request')
    assert sum(1 for e in t.trace[:first_write] if e['label'] == 'A0R request') == 126


def test_unchanged_target_writes_nothing_and_sends_no_ps9(tmp_path):
    radio, t, h, kw = wsetup(tmp_path)
    out = h.write(image(), **kw)
    assert out.status == 'completed' and out.details['blocks_written'] == 0 and radio.ps9_count == 0
    out = setup('write', restart_s=1.0)[2].write(image(), force=True, **kw)
    assert out.details['blocks_written'] == 102


def test_missing_ack_aborts_and_never_sends_ps9(tmp_path):
    radio, t, h, kw = wsetup(tmp_path, faults=[{'on': 'A0W', 'nth': 2, 'mode': 'no_ack'}])
    out = h.write(tgt(), **kw)
    assert (out.status, out.reason) == ('aborted', 'no_ack') and radio.ps9_count == 0 and 'PS9' not in labels(t)
    assert not radio.violations


def test_bad_ack_aborts_too(tmp_path):
    radio, t, h, kw = wsetup(tmp_path, faults=[{'on': 'A0W', 'nth': 1, 'mode': 'bad_ack'}])
    assert h.write(tgt(), **kw).reason == 'no_ack' and radio.ps9_count == 0


def test_disconnect_mid_write(tmp_path):
    radio, t, h, kw = wsetup(tmp_path, faults=[{'on': 'A0W', 'nth': 2, 'mode': 'disconnect'}])
    out = h.write(tgt(), **kw)
    assert (out.status, out.reason) == ('aborted', 'disconnect') and radio.ps9_count == 0


def test_restart_that_never_ends_aborts(tmp_path):
    radio, t, h, kw = wsetup(tmp_path)
    radio.restart_s = 1000.0
    out = h.write(tgt(), restart_limit=5.0, **kw)
    assert (out.status, out.reason) == ('aborted', 'restart_timeout') and radio.ps9_count == 1


def test_readback_difference_is_reported_but_the_radio_owned_bit_is_ignored(tmp_path):
    radio, t, h, kw = wsetup(tmp_path, faults=[{'on': 'A0W', 'nth': 1, 'mode': 'drop'}])
    out = h.write(tgt(), **kw)
    assert out.status == 'written_different' and out.details['readback_differences'] > 0
    t2 = bytearray(image())
    t2[8456] |= 0x04                                                           # the EMG used bit: radio-owned
    radio, t, h, kw = wsetup(tmp_path)
    out = h.write(bytes(t2), **kw)
    assert out.status == 'completed' and radio.image[8456] & 0x04 == 0 and out.details['readback_differences'] == 0


@pytest.mark.parametrize('fault, reason', [
    ({'on': 'A2', 'mode': 'wrong', 'value': 'AH085X'}, 'model_mismatch'),
    ({'on': 'A1', 'mode': 'wrong', 'value': 117248}, 'usage_mismatch'),
    ({'on': 'VE', 'nth': 1, 'mode': 'wrong', 'unit': 0, 'value': '0108'}, 'firmware_too_old'),
    ({'on': 'VE', 'nth': 1, 'mode': 'timeout'}, 'no_ve0'),
    ({'on': 'ID', 'mode': 'wrong', 'value': '0841'}, 'wrong_radio'),
    ({'on': 'A2', 'mode': 'timeout'}, 'no_answer')])
def test_wrong_model_usage_or_firmware_is_refused_before_any_write_frame(tmp_path, fault, reason):
    radio, t, h, kw = wsetup(tmp_path, forbid_writes=True, faults=[fault])
    out = h.write(tgt(), **kw)
    assert (out.status, out.reason) == ('refused', reason)
    assert 'A0W request' not in labels(t) and not any(e['label'] == 'A0R request' for e in t.trace)   # not even the backup


def test_the_backup_is_full_and_a_backup_of_other_firmware_is_refused(tmp_path):
    radio, t, h, kw = wsetup(tmp_path, opt_ins={'cat_settings'})
    out = h.write(image(), **kw)
    lab = labels(t)
    assert lab.count('EX backup read') == len(SP.ex_read_keys) == 402 and lab.count('CAT backup read') == 22
    assert lab.count('A0R request') == 126
    import json
    saved = json.loads((tmp_path / 'ftx1-backup' / 'backup.json').read_text(encoding='utf-8'))
    assert saved['identity']['ve']['0'] == '0113' and len(saved['ex']) == 402 and len(saved['cat']) == 22
    radio, t, h, kw = wsetup(tmp_path, forbid_writes=True)
    out = h.write(tgt(), backup_ve0='0110', **kw)
    assert (out.status, out.reason) == ('refused', 'firmware_mismatch') and 'A0R request' not in labels(t)
    assert wsetup(tmp_path)[2].write(tgt(), backup_ve0='0113', **kw).status == 'completed'


def test_link_items_are_refused_without_the_opt_in_before_anything_is_sent(tmp_path):
    radio, t, h, kw = wsetup(tmp_path, forbid_writes=True)
    out = h.write(tgt(), ex_target={'03-01-05': '1'}, **kw)
    assert (out.status, out.reason) == ('refused', 'link_change') and t.trace == []
    radio, t, h, kw = wsetup(tmp_path, opt_ins={'link_change'})
    out = h.write(tgt(), ex_target={'03-01-05': '1', '01-01-01': '+05'}, **kw)
    assert out.status == 'completed'
    assert [e[0] for e in radio.ex_sets] == ['01-01-01', '03-01-05']          # link items last
    assert labels(t).count('EX read-back') == 1                                # and never read back


def test_an_item_the_radio_rejects_is_reported_not_retried(tmp_path):
    radio, t, h, kw = wsetup(tmp_path, faults=[{'on': 'EXS', 'key': '01-01-01', 'mode': 'error'}])
    out = h.write(image(), ex_target={'01-01-01': '+05'}, **kw)
    assert out.status == 'completed' and out.details['rejected'] == ['01-01-01'] and labels(t).count('EX set') == 1


def test_cat_settings_write_needs_the_opt_in(tmp_path):
    radio, t, h, kw = wsetup(tmp_path, forbid_writes=True)
    out = h.write(image(), cat_target=['KS030;'], **kw)
    assert (out.status, out.reason) == ('refused', 'not_admitted') and t.trace == []
    radio, t, h, kw = wsetup(tmp_path, opt_ins={'cat_settings'})
    out = h.write(image(), cat_target=['KS030;', 'SD04;'], **kw)
    assert out.status == 'completed' and radio.cat_sets == ['KS030;']         # SD already holds 04


def test_rt_extra_ranges_are_written_only_with_the_opt_in(tmp_path):
    t_img = bytearray(image())
    t_img[8283 + 4] ^= 0xFF
    radio, t, h, kw = wsetup(tmp_path)
    out = h.write(bytes(t_img), **kw)
    assert out.details['blocks_written'] == 0                                  # not planned without the opt-in
    radio, t, h, kw = wsetup(tmp_path, opt_ins={'rt_extra'})
    out = h.write(bytes(t_img), **kw)
    assert out.details['blocks_written'] == 1 and radio.image[8283 + 4] == t_img[8283 + 4]


def test_a_read_path_host_cannot_write():
    _r, _t, h = setup('read')
    with pytest.raises(ValueError):
        h.write(tgt(), live=True)


# ---------------------------------------------------------------- FT-3185
def ft_image(model=b'AH087N'):
    b = bytearray(FT.image_size)
    b[:6] = model
    for i in range(48, FT.image_size):
        b[i] = (i * 7) & 255
    return bytes(b)


def ft_setup(path, mode, target=None, **kw):
    radio = fr.FakeFt3185(ft_image(), mode=mode, target=target, **kw)
    t = fr.Transport(radio)
    return radio, t, ph.Ft3185Host(t, path=path, target=target)


def test_clone_read_reassembles_the_image():
    img = ft_image()
    radio, t, h = ft_setup('read', 'read')
    out = h.read()
    expect = bytearray(img)
    expect[16:48] = bytes(32)
    assert out.status == 'completed' and out.image == bytes(expect) and out.details['data_frames'] == 203
    assert set(e['data'] for e in t.trace if e['dir'] == 'h2r') == {FT.ack} and len(labels(t)) == 205


def test_clone_read_discards_bytes_before_the_start_frame():
    class Junk(fr.FakeFt3185):
        def start(self, t):
            return [fr.Emission('junk', b'\x00\xff\x12')] + super().start(t)
    radio = Junk(ft_image(), mode='read', plan=[(0, 16), (48, 32)])
    t = fr.Transport(radio)
    out = ph.Ft3185Host(t, path='read').read()
    assert out.status == 'aborted' and out.reason == 'incomplete' and out.details['discarded'] == 3
    # incomplete because the plan has two units only; the junk was counted and skipped, the start frame accepted: start, two data and the end are acknowledged
    assert len(labels(t)) == 4


@pytest.mark.parametrize('fault, reason, acks', [
    ({'at': 5, 'mode': 'bad_checksum'}, 'bad_checksum', 5),
    ({'at': 8, 'mode': 'truncate', 'keep': 12}, 'truncated', 8),
    ({'at': 3, 'mode': 'timeout'}, 'timeout', 3),
    ({'at': 3, 'mode': 'disconnect'}, 'disconnect', 3),
    ({'at': 2, 'mode': 'write_request'}, 'unexpected_frame', 2)])
def test_clone_read_failures_stop_without_answering(fault, reason, acks):
    radio, t, h = ft_setup('read', 'read', faults=[fault])
    out = h.read()
    assert (out.status, out.reason) == ('aborted', reason) and len(labels(t)) == acks and not radio.violations


def test_clone_write_answers_every_request_with_the_target():
    target = ft_image()
    radio, t, h = ft_setup('write', 'write', target=target)
    out = h.write(target, live=True, backup=ft_image())
    assert out.status == 'completed' and out.details['requests'] == 203
    assert radio.image[48:] == target[48:] and radio.image[:16] == target[:16] and not radio.violations


@pytest.mark.parametrize('fault, reason, host_frames', [
    ({'at': 4, 'mode': 'gap'}, 'request_in_gap', 4),                 # start ack + three answers
    ({'at': 1, 'mode': 'still_transmit'}, 'radio_in_transmit_mode', 1),
    ({'at': 4, 'mode': 'out_of_image'}, 'bad_address', 4),
    ({'at': 4, 'mode': 'bad_request'}, 'bad_request', 4),
    ({'at': 4, 'mode': 'bad_checksum'}, 'bad_request', 4),
    ({'at': 4, 'mode': 'disconnect'}, 'disconnect', 4)])
def test_clone_write_failures_stop_and_the_bad_request_is_not_answered(fault, reason, host_frames):
    target = ft_image()
    radio, t, h = ft_setup('write', 'write', target=target, faults=[fault])
    out = h.write(target, live=True, backup=ft_image())
    assert (out.status, out.reason) == ('aborted', reason) and len(labels(t)) == host_frames and not radio.violations


@pytest.mark.parametrize('kw, reason', [
    (dict(target=ft_image(b'XH087N')), 'wrong_model'), (dict(target=ft_image()[:-1]), 'target_size'),
    (dict(backup=None), 'no_backup'), (dict(backup=ft_image(b'XH087N')), 'backup_model'), (dict(backup=ft_image()[:-1]), 'backup_model')])
def test_clone_write_refuses_a_bad_target_or_backup_before_any_frame(kw, reason):
    target = kw.get('target', ft_image())
    radio, t, h = ft_setup('write', 'write', target=ft_image())
    args = dict(live=True, backup=ft_image())
    args.update({k: v for k, v in kw.items() if k != 'target'})
    h2 = ph.Ft3185Host(t, path='write', target=target if len(target) == FT.image_size else None)
    out = h2.write(target, **args)
    assert (out.status, out.reason) == ('refused', reason) and len(labels(t)) == 0


def test_clone_write_dry_run_gates_every_planned_frame():
    target = ft_image()
    radio, t, h = ft_setup('write', 'write', target=target)
    out = h.write(target, backup=ft_image())
    assert out.status == 'dry_run' and out.details['planned_frames'] == 203 and t.trace[0]['dir'] == 'r2h' and len(t.trace) == 1


# ---------------------------------------------------------------- quirk start_repeat
def test_clone_read_acknowledges_a_repeated_start_frame_and_counts_it():
    radio, t, h = ft_setup('read', 'read', start_repeats=2, start_repeat_delay=11.0)
    out = h.read()
    assert out.status == 'completed' and out.details['start_repeats'] == 2 and out.details['data_frames'] == 203
    assert not radio.violations
    assert labels(t).count('ACK start') == 3 and len(labels(t)) == 3 + 203 + 1
    assert [e['label'] for e in t.trace if e['dir'] == 'r2h'][:3] == ['start', 'start (repeated)', 'start (repeated)']
    assert t.now >= 22.0                       # the two delays passed on the virtual clock
    assert 'start_repeats' not in ft_setup('read', 'read')[2].read().details


def test_clone_read_waits_the_start_wait_until_the_first_data_frame():
    class Probe(fr.Transport):
        timeouts = []

        def read(self, n, timeout):
            self.timeouts.append(timeout)
            return super().read(n, timeout)
    radio = fr.FakeFt3185(ft_image(), mode='read', start_repeats=1, plan=[(0, 16)])
    Probe.timeouts = []
    t = Probe(radio)
    ph.Ft3185Host(t, path='read').read(start_timeout=300.0, frame_timeout=5.0)
    # start byte (300) + rest (5); then the byte that may be a repeat (300) + rest (5); then the byte that is the first
    # data frame (300) ...; after it only frame waits
    assert Probe.timeouts[:5] == [300.0, 5.0, 300.0, 5.0, 300.0]
    assert set(Probe.timeouts[5:]) == {5.0}


@pytest.mark.parametrize('mode', ['read', 'write'])
def test_a_start_frame_after_the_first_data_frame_or_request_stops_the_run(mode):
    class Late(fr.FakeFt3185):
        def _next(self):
            if self.state != 'start' and self.next_unit == 2 and not getattr(self, 'done_late', False):
                self.done_late = True
                self.state = 'dead'
                return [fr.Emission('start (late)', self.spec.start)]
            return super()._next()
    target = ft_image()
    radio = Late(ft_image(), mode=mode, target=target if mode == 'write' else None)
    t = fr.Transport(radio)
    h = ph.Ft3185Host(t, path=mode, target=target if mode == 'write' else None)
    out = h.read() if mode == 'read' else h.write(target, live=True, backup=ft_image())
    assert out.status == 'aborted' and out.reason == 'unexpected_frame'
    assert labels(t).count('ACK start') == 1


def test_a_corrupt_repeated_start_frame_is_not_acknowledged():
    class Bad(fr.FakeFt3185):
        def on_write(self, data, t):
            out = super().on_write(data, t)
            return [fr.Emission(e.label, e.data[:2] + b'\x09' + e.data[3:]) if e.label == 'start (repeated)' else e for e in out]
    radio = Bad(ft_image(), mode='read', start_repeats=1)
    t = fr.Transport(radio)
    out = ph.Ft3185Host(t, path='read').read()
    assert out.status == 'aborted' and out.reason == 'bad_frame' and out.details['start_repeats'] == 1
    assert labels(t) == ['ACK start']


def test_clone_write_acknowledges_a_repeated_start_frame():
    target = ft_image()
    radio, t, h = ft_setup('write', 'write', target=target, start_repeats=1)
    out = h.write(target, live=True, backup=ft_image())
    assert out.status == 'completed' and out.details == {'requests': 203, 'start_repeats': 1}
    assert labels(t).count('ACK start') == 2 and not radio.violations
