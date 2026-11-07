"""Unit tier for tools/fake_radio.py: the virtual transport and the two fake radios, driven with hand-built frames.

Data-free and fast. The images are zeros with a few made-up bytes; the expected frames are built here from the layouts of
spec/ksy/cat_block_frame.ksy and ft3185_wire.ksy (not from the module under test)."""
import pathlib
import sys

import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import fake_radio as fr  # noqa: E402
from protocol_frames import Ft3185Spec, Ftx1Spec  # noqa: E402

SP, FT = Ftx1Spec(), Ft3185Spec()
SIZE = 129011


def keyed(cmd, key, payload):
    body = cmd + bytes([key]) + bytes((b + key) & 255 for b in payload)
    body += bytes([sum(body) & 255])
    return body + b';'


def a0r(addr, n, key=0x30):
    return keyed(b'A0R', key, addr.to_bytes(3, 'big') + n.to_bytes(2, 'big'))


def a0w(addr, data, key=0x55):
    return keyed(b'A0W', key, addr.to_bytes(3, 'big') + len(data).to_bytes(2, 'big') + data + bytes(1024 - len(data)))


def image(**patches):
    b = bytearray(SIZE)
    for off, v in patches.items():
        b[int(off[1:], 16)] = v
    return b


def talk(t, frame, n=4096):
    t.write(frame)
    return t.read(n, 1.0)


def ftx1(img=None, **kw):
    r = fr.FakeFtx1(img if img is not None else image(), **kw)
    return r, fr.Transport(r)


# ---------------------------------------------------------------- transport
def test_transport_clock_and_reads():
    r, t = ftx1()
    assert t.read(10, 1.5) == b'' and t.now == 1.5            # nothing on the wire: the clock moves by the timeout
    t.write(b'ID;')
    assert t.read_until(b';', 1.0) == b'ID0840;'
    t.sleep(2)
    assert t.now > 3.5
    t.write(b'ID;')
    assert t.drain(0.05) == b'ID0840;' and t.drain() == b''
    assert [e['dir'] for e in t.trace] == ['h2r', 'r2h', 'h2r', 'r2h']


def test_partial_frames_are_buffered_across_writes():
    r, t = ftx1()
    t.write(b'I')
    assert t.read(10, 0.1) == b''
    t.write(b'D;')
    assert t.read(10, 0.1) == b'ID0840;'


def test_annotate_labels_the_last_host_event():
    r, t = ftx1()
    t.write(b'ID;')
    t.annotate('ID request', 'R1')
    assert t.trace[0]['label'] == 'ID request' and t.trace[0]['entry'] == 'R1'


def test_disconnect_marker_fails_later_io_and_records_the_lost_write():
    r, t = ftx1(faults=[{'on': 'ID', 'mode': 'disconnect'}])
    t.write(b'ID;')
    assert t.trace[-1] == {'dir': 'r2h', 'label': 'disconnect', 'event': 'disconnect'}
    with pytest.raises(fr.TransportClosed):
        t.read(1, 1.0)
    with pytest.raises(fr.TransportClosed):
        t.write(b'ID;')
    assert t.trace[-1]['lost'] is True


# ---------------------------------------------------------------- FTX-1 answers
def test_identity_answers_and_accessory_flags():
    r, t = ftx1(image(x3ca3=1))
    assert talk(t, b'ID;') == b'ID0840;'
    assert talk(t, b'VE0;') == b'VE00113;' and talk(t, b'VE4;') == b'VE40114;'
    assert talk(t, b'VE5;') == b'?;'                         # no FC-80 flag
    r2, t2 = ftx1(image())
    assert talk(t2, b'VE4;') == b'?;'                        # no SPA-1 flag: a Field radio
    r3, t3 = ftx1(image(x3ca4=1))
    assert talk(t3, b'VE5;').startswith(b'VE5')
    a2 = talk(t, SP.a2_request)
    assert SP.parse_a2(a2) == 'AH084M'
    assert SP.parse_a1(talk(t, SP.a1_request)) == SIZE


def test_a0r_answers_are_padded_to_1035_and_beyond_the_image_are_0xff():
    img = image()
    img[5:8] = b'\x01\x02\x03'
    r, t = ftx1(img)
    ans = talk(t, a0r(0, 10))
    assert len(ans) == 1035 and ans[:3] == b'A0R'
    key = ans[3]
    plain = bytes((b - key) & 255 for b in ans[4:-2])
    assert plain[:5] == b'\x00\x00\x00\x00\x0a' and plain[5 + 5:5 + 8] == b'\x01\x02\x03' and plain[15:] == bytes(1024 - 10)
    tail = talk(t, a0r(128000, 1024))
    p = bytes((b - tail[3]) & 255 for b in tail[4:-2])
    assert p[5 + SIZE - 128000:] == b'\xff' * (129024 - SIZE)


def test_a0w_is_acknowledged_and_applied_only_at_ps9_with_a_silent_restart():
    r, t = ftx1(path='write', restart_s=5.0, stray_after_restart=True)
    ack = talk(t, a0w(28886, b'\xaa\xbb'))
    assert SP.is_a0w_ack(ack)
    assert r.image[28886] == 0                               # not applied yet
    t.write(b'PS9;')
    assert r.image[28886:28888] == b'\xaa\xbb'
    t.write(b'VE0;')
    assert t.read(100, 0.1) == b''                           # restarting: ignored
    t.sleep(6)
    t.write(b'VE0;')
    assert t.read(100, 0.1) == b'?;VE00113;'                 # the stray ?; once, then the answer
    t.write(b'VE0;')
    assert t.read(100, 0.1) == b'VE00113;'


def test_ps9_clears_radio_owned_bits():
    img = image()
    img[8456] = 0xFF
    r, t = ftx1(img, path='write')
    t.write(b'PS9;')
    assert r.image[8456] == 0xFB


def test_ex_reads_sets_and_absent_keys():
    r, t = ftx1(path='write')
    assert talk(t, b'EX010101;') == b'EX010101+00;'
    assert talk(t, b'EX010337;') == b'?;'                    # the radio has no such item
    t.write(b'EX010101+05;')
    assert t.read(10, 0.1) == b''                            # an accepted set gets no answer
    assert talk(t, b'EX010101;') == b'EX010101+05;'
    assert r.ex_sets == [('01-01-01', '+05')]


def test_p105_width_zero_items_answer_error_and_reads_are_recorded():
    r, t = ftx1(opt_ins={'p105'})
    assert talk(t, b'EX050102;') == b'?;'
    assert r.p105_reads == ['05-01-02']


def test_cat_settings_read_and_set():
    r, t = ftx1(path='write', opt_ins={'cat_settings'})
    assert talk(t, b'KS;') == b'KS020;'
    t.write(b'KS030;')
    assert talk(t, b'KS;') == b'KS030;'
    assert talk(t, b'SS06;') == b'SS0600000;'


# ---------------------------------------------------------------- FTX-1 error injection
@pytest.mark.parametrize('fault, check', [
    ({'on': 'ID', 'mode': 'timeout'}, lambda ans: ans == b''),
    ({'on': 'ID', 'mode': 'error'}, lambda ans: ans == b'?;'),
    ({'on': 'ID', 'mode': 'wrong', 'value': '0841'}, lambda ans: ans == b'ID0841;'),
    ({'on': 'ID', 'mode': 'stray', 'frame': '3f 3b'}, lambda ans: ans == b'?;ID0840;'),
    ({'on': 'ID', 'mode': 'truncate', 'keep': 3}, lambda ans: ans == b'ID0'),
])
def test_ascii_faults(fault, check):
    r, t = ftx1(faults=[fault])
    assert check(talk(t, b'ID;'))


def test_late_answer_arrives_with_the_next_answer():
    r, t = ftx1(faults=[{'on': 'VE', 'nth': 1, 'mode': 'late'}])
    assert talk(t, b'VE0;') == b''
    assert talk(t, b'VE1;') == b'VE00113;VE10110;'


def test_block_faults():
    r, t = ftx1(faults=[{'on': 'A0R', 'nth': 1, 'mode': 'bad_bcc'}, {'on': 'A0R', 'nth': 2, 'mode': 'truncate', 'keep': 600},
                        {'on': 'A0R', 'nth': 3, 'mode': 'short', 'n': 10}])
    bad = talk(t, a0r(0, 1024))
    assert len(bad) == 1035 and bad[-2] != (sum(bad[:-2]) & 255)
    assert len(talk(t, a0r(0, 1024))) == 600
    short = talk(t, a0r(0, 1024))
    assert len(short) == 21 and short[-2] == (sum(short[:-2]) & 255)


def test_missing_ack_then_ps9_is_a_violation():
    r, t = ftx1(path='write', faults=[{'on': 'A0W', 'nth': 1, 'mode': 'no_ack'}])
    assert talk(t, a0w(28886, b'x')) == b''
    with pytest.raises(fr.RadioViolation, match='PS9 sent after a missing acknowledgement'):
        t.write(b'PS9;')
    assert r.violations


def test_bad_ack_and_dropped_block():
    r, t = ftx1(path='write', faults=[{'on': 'A0W', 'nth': 1, 'mode': 'bad_ack'}, {'on': 'A0W', 'nth': 2, 'mode': 'drop'}])
    assert talk(t, a0w(28886, b'\x01')) == b'?;'
    assert SP.is_a0w_ack(talk(t, a0w(28886, b'\x02')))
    r2, t2 = ftx1(path='write', faults=[{'on': 'A0W', 'nth': 1, 'mode': 'drop'}])
    talk(t2, a0w(28886, b'\x02'))
    t2.write(b'PS9;')
    assert r2.image[28886] == 0                              # acknowledged, never stored


def test_wrong_identity_answers():
    r, t = ftx1(faults=[{'on': 'A2', 'mode': 'wrong', 'value': 'AH085X'}, {'on': 'A1', 'mode': 'wrong', 'value': 117248}])
    assert SP.parse_a2(talk(t, SP.a2_request)) == 'AH085X'
    assert SP.parse_a1(talk(t, SP.a1_request)) == 117248


def test_wrong_line_speed_is_not_understood():
    r, t = ftx1(line_baud=9600)
    assert talk(t, b'VE0;') == b''
    t.set_baud(9600)
    assert talk(t, b'VE0;') == b'VE00113;'


# ---------------------------------------------------------------- FTX-1 gate enforcement
@pytest.mark.parametrize('frame', [b'FA014250000;', b'PS0;', b'TX1;', b'DGDP;', b'EX050301;', b'EX050101+000;'])
def test_a_frame_the_lists_do_not_admit_is_a_violation_on_the_read_path(frame):
    r, t = ftx1()
    with pytest.raises(fr.RadioViolation):
        t.write(frame)
    assert len(r.violations) == 1


@pytest.mark.parametrize('frame, path, opt_ins', [
    (a0w(28886, b'x'), 'read', ()),                           # a block write on the read path
    (b'PS9;', 'read', ()),
    (b'EX010101+05;', 'read', ()),
    (b'EX030105' + b'1;', 'write', ()),                       # link item without link_change
    (b'KS030;', 'write', ()),                                 # CAT set without cat_settings
    (b'EX050101;', 'write', ('p105',)),                       # p105 never opens on the write path
    (a0w(8283, b'x'), 'write', ()),                           # rt_extra range without the opt-in
])
def test_the_radio_checks_the_path_and_opt_ins(frame, path, opt_ins):
    r, t = ftx1(path=path, opt_ins=opt_ins)
    with pytest.raises(fr.RadioViolation):
        t.write(frame)


def test_forbid_writes_flags_every_write_frame_even_an_admitted_one():
    r, t = ftx1(path='write', forbid_writes=True)
    t.write(b'ID;')                                          # reads stay fine
    with pytest.raises(fr.RadioViolation, match='write frame A0W'):
        t.write(a0w(28886, b'x'))


# ---------------------------------------------------------------- FT-3185
def ft_image():
    img = bytearray(FT.image_size)
    img[:6] = b'AH087N'
    for i in range(48, FT.image_size):
        img[i] = i & 255
    return img


ACK = FT.ack


def test_clone_read_walks_every_unit_and_ends():
    plan = [(0, 16), (48, 32), (80, 5), (85, 7)]
    r = fr.FakeFt3185(ft_image(), mode='read', plan=plan)
    t = fr.Transport(r)
    assert t.read(4, 1) == FT.start
    for addr, n in plan:
        t.write(ACK)
        assert t.read(100, 1) == FT.data_frame(addr, r.image[addr:addr + n])
    t.write(ACK)
    assert t.read(10, 1) == FT.end
    t.write(ACK)
    assert r.state == 'done' and not r.violations
    with pytest.raises(fr.RadioViolation):
        t.write(ACK)                                         # nothing is due any more


def test_clone_read_host_must_not_send_anything_but_an_ack():
    r = fr.FakeFt3185(ft_image(), mode='read', plan=[(0, 16)])
    t = fr.Transport(r)
    with pytest.raises(fr.RadioViolation):
        t.write(b'ID;')


def test_clone_read_bad_checksum_must_not_be_acknowledged():
    r = fr.FakeFt3185(ft_image(), mode='read', plan=[(0, 16), (48, 32)], faults=[{'at': 1, 'mode': 'bad_checksum'}])
    t = fr.Transport(r)
    assert t.read(4, 1) == FT.start
    t.write(ACK)
    bad = t.read(100, 1)
    assert bad[:-1] == FT.data_frame(0, r.image[:16])[:-1] and bad[-1] != FT.data_frame(0, r.image[:16])[-1]
    with pytest.raises(fr.RadioViolation, match='must not answer'):
        t.write(ACK)


def test_clone_write_requests_and_host_data():
    target = ft_image()
    target[100] ^= 0xFF
    plan = [(0, 16), (48, 32), (80, 5)]
    r = fr.FakeFt3185(ft_image(), mode='write', plan=plan, target=target)
    t = fr.Transport(r)
    assert t.read(4, 1) == FT.start
    t.write(ACK)
    for addr, n in plan:
        assert t.read(10, 1) == FT.request(addr, n)
        t.write(FT.host_data(addr, target[addr:addr + n]))
    assert t.read(10, 1) == FT.end
    t.write(ACK)
    assert r.state == 'done' and r.image[48:85] == target[48:85] and r.image[:16] == target[:16]


def test_clone_write_refuses_a_host_frame_that_is_not_the_target():
    target = ft_image()
    r = fr.FakeFt3185(ft_image(), mode='write', plan=[(48, 32)], target=target)
    t = fr.Transport(r)
    t.drain()
    t.write(ACK)
    wrong = bytearray(target[48:80])
    wrong[0] ^= 1
    with pytest.raises(fr.RadioViolation):
        t.write(FT.host_data(48, bytes(wrong)))


def test_clone_write_request_for_the_gap_is_not_to_be_answered():
    target = ft_image()
    r = fr.FakeFt3185(ft_image(), mode='write', plan=[(48, 32), (80, 32)], target=target, faults=[{'at': 1, 'mode': 'gap'}])
    t = fr.Transport(r)
    t.drain()
    t.write(ACK)
    req = t.read(10, 1)
    assert req == FT.request(16, 16)
    with pytest.raises(fr.RadioViolation):
        t.write(FT.host_data(16, target[16:32]))             # the gate already refuses; the radio flags it too


def test_clone_write_still_in_transmit_mode_sends_data_instead_of_a_request():
    r = fr.FakeFt3185(ft_image(), mode='write', plan=[(48, 32)], target=ft_image(), faults=[{'at': 1, 'mode': 'still_transmit'}])
    t = fr.Transport(r)
    t.drain()
    t.write(ACK)
    assert t.read(100, 1)[:2] == b'\x54\x13'
    with pytest.raises(fr.RadioViolation):
        t.write(ACK)


def test_clone_default_plan_is_the_203_units_of_a_real_transfer():
    plan = FT.default_plan()
    sizes = [n for _a, n in plan]
    assert len(plan) == 203 and sum(sizes) == 6324
    assert sizes.count(32) == 193 and sizes.count(16) == 7 and {5, 7, 24} <= set(sizes)
    assert plan[-1] == (6340, 16)
    assert all(a + n == b for (a, n), (b, _m) in zip(plan[1:], plan[2:]))      # contiguous from 0x30
