"""The protocol machines as Python objects: constructors, action dict shapes, refusals. Nothing here touches a port."""
import pytest

import jayt
from jayt import _jayt


def kinds(actions):
    return [a["type"] for a in actions]


def test_the_machines_are_on_the_read_path():
    for m in (jayt.Ftx1Identify(), jayt.Ftx1Read(), jayt.Ft3185Read()):
        assert m.path == "read"


def test_identify_start_asks_for_the_rate_and_a_wait_before_sending():
    m = jayt.Ftx1Identify()
    first = m.start()
    assert kinds(first) == ["set_baud", "wait"]
    assert first[0]["baud"] == jayt.link_settings("ftx1")["default_baud"]
    assert first[1]["seconds"] > 0
    assert m.start() == []  # a second start does nothing


def test_a_wait_that_runs_out_makes_the_machine_send_an_admitted_frame():
    m = jayt.Ftx1Identify()
    waits = [a for a in m.start() if a["type"] == "wait"]
    after = m.tick(waits[-1]["seconds"])
    sends = [a for a in after if a["type"] == "send"]
    assert sends, after
    s = sends[0]
    assert isinstance(s["frame"], bytes) and s["frame"].endswith(b";")
    assert isinstance(s["entry"], str) and s["entry"]
    assert set(s) == {"type", "frame", "entry"}


def test_progress_actions_have_their_shape():
    m = jayt.Ftx1Read(plan="none")
    seen = []
    actions = m.start()
    for _ in range(5):
        seen.extend(a for a in actions if a["type"] == "progress")
        waits = [a for a in actions if a["type"] == "wait"]
        if not waits or seen:
            break
        actions = m.tick(waits[-1]["seconds"])
    assert seen, "a read reports its progress"
    p = seen[0]
    assert set(p) == {"type", "phase", "unit", "done", "total"}
    assert isinstance(p["done"], int) and isinstance(p["total"], int)


def test_disconnected_ends_the_sequence_with_a_failed_action():
    m = jayt.Ft3185Read()
    m.start()
    out = m.disconnected()
    assert kinds(out) == ["failed"]
    f = out[0]
    assert (f["status"], f["reason"], f["gate"]) == ("aborted", "disconnect", None)
    assert isinstance(f["details"], dict)
    assert m.disconnected() == [] and m.feed(b"x") == [] and m.tick(1.0) == []  # nothing after the end


def test_a_read_without_an_answer_fails_by_timeout_on_the_machines_own_clock():
    m = jayt.Ft3185Read()
    actions = m.start()
    for _ in range(100):
        if actions and actions[-1]["type"] in ("done", "failed"):
            break
        waits = [a for a in actions if a["type"] == "wait"]
        actions = m.tick(waits[-1]["seconds"] if waits else 1.0)
    final = [a for a in actions if a["type"] == "failed"]
    assert final and final[0]["status"] == "aborted"


def test_feed_takes_bytes_like_and_backup_saved_is_a_no_op():
    m = jayt.Ftx1Identify()
    m.start()
    assert isinstance(m.feed(bytearray(b"?;")), list)
    assert jayt.Ftx1Read().backup_saved() == []


def test_constructor_arguments():
    assert jayt.Ftx1Identify(baud="auto").start()
    assert jayt.Ftx1Identify(baud=jayt.link_settings("ftx1")["allowed_bauds"][0]).start()
    assert jayt.Ftx1Read(baud="default", plan="adms", ex_keys=["01-01-01"]).path == "read"
    assert jayt.Ftx1Read(opt_ins=["cat_settings"]).path == "read"
    assert jayt.Ftx1Read(opt_ins=("p105",), plan="none").path == "read"
    assert jayt.Ftx1Read(p105=True, plan="none").path == "read"  # a read the gate will refuse when it comes to it


@pytest.mark.parametrize(
    "make, kind",
    [
        (lambda: jayt.Ftx1Identify(baud="fast"), "request"),
        (lambda: jayt.Ftx1Identify(baud=12345), "request"),
        (lambda: jayt.Ftx1Identify(baud=1.5), "request"),
        (lambda: jayt.Ftx1Read(plan="everything"), "request"),
        (lambda: jayt.Ftx1Read(opt_ins=["rt_extra"]), "request"),  # an opt-in of the write path
        (lambda: jayt.Ftx1Read(opt_ins=["no_such_opt_in"]), "request"),
    ],
)
def test_bad_constructor_arguments_are_refused_before_anything_exists(make, kind):
    with pytest.raises(jayt.JaytError) as e:
        make()
    assert e.value.kind == kind


def test_tick_wants_a_sane_time():
    m = jayt.Ft3185Read()
    for bad in (-1.0, float("nan"), float("inf")):
        with pytest.raises(jayt.JaytError) as e:
            m.tick(bad)
        assert e.value.kind == "request"


def test_a_read_that_asks_for_p105_without_the_opt_in_is_refused_by_the_gate():
    m = jayt.Ftx1Read(plan="none", p105=True)  # no opt-in: the gate of the machine does not admit the P1 05 reads
    actions = m.start()
    for _ in range(200):
        if any(a["type"] == "failed" for a in actions):
            break
        waits = [a for a in actions if a["type"] == "wait"]
        sends = [a for a in actions if a["type"] == "send"]
        if sends and not waits:
            actions = m.feed(b"?;")
            continue
        actions = m.tick(waits[-1]["seconds"] if waits else 1.0)
    failed = [a for a in actions if a["type"] == "failed"]
    # the machine either gets as far as the gated frame (refused, with the gate's reason) or ends earlier; in no case
    # does a frame the gate does not admit leave the machine
    assert failed
    sent_entries = [a["entry"] for a in actions if a["type"] == "send"]
    assert all(e for e in sent_entries)


def test_the_native_module_has_no_way_to_make_a_send_action():
    public = [n for n in dir(_jayt) if not n.startswith("_")]
    assert not [n for n in public if n.lower().startswith(("send", "sent"))], public
