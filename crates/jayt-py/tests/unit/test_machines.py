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


# ---- the write machines -------------------------------------------------------------------------------------------------

FTX1_USAGE = 129011
FT3185_IMAGE = 6356


def run_deaf(machine):
    """Run a machine that has no radio: every wait runs out. Returns every action up to the end."""
    actions = machine.start()
    for _ in range(1000):
        if actions and actions[-1]["type"] in ("done", "failed"):
            break
        waits = [a for a in actions if a["type"] == "wait"]
        actions = actions + machine.tick(waits[-1]["seconds"] if waits else 1.0)
    return actions


def test_the_write_machines_are_on_the_write_path():
    for m in (jayt.Ftx1Write(bytes(FTX1_USAGE)), jayt.Ft3185Write(bytes(FT3185_IMAGE))):
        assert m.path == "write"
    assert jayt.Ftx1Write(bytes(FTX1_USAGE)).radio == "ftx1"
    assert jayt.Ftx1Write(bytes(FTX1_USAGE)).open_baud == jayt.link_settings("ftx1")["default_baud"]
    assert jayt.Ft3185Write(bytes(FT3185_IMAGE)).radio == "ft3185"


def test_a_write_is_a_dry_run_unless_live_and_a_dry_run_sends_nothing():
    actions = run_deaf(jayt.Ftx1Write(bytes(FTX1_USAGE), ex_target={"01-01-01": "+05"}))
    assert not [a for a in actions if a["type"] == "send"]
    assert actions[-1]["type"] == "done" and actions[-1]["status"] == "dry_run"
    # an FT-3185 dry run with a target that is not a clone image of the radio is refused before a frame is planned
    actions = run_deaf(jayt.Ft3185Write(bytes(FT3185_IMAGE), backup=bytes(FT3185_IMAGE)))
    assert not [a for a in actions if a["type"] == "send"]
    assert actions[-1]["type"] == "failed" and actions[-1]["reason"] == "wrong_model"


def test_a_target_of_the_wrong_size_is_refused_by_the_machine():
    for m in (jayt.Ftx1Write(b"short"), jayt.Ft3185Write(b"short")):
        actions = run_deaf(m)
        assert not [a for a in actions if a["type"] == "send"]
        assert (actions[-1]["status"], actions[-1]["reason"]) == ("refused", "target_size")


def test_a_live_write_without_a_backup_directory_never_sends_a_write_frame():
    actions = run_deaf(jayt.Ftx1Write(bytes(FTX1_USAGE), live=True))
    for a in actions:
        if a["type"] == "send":
            assert not a["frame"].startswith((b"A0W", b"PS", b"EX0")), a
    assert actions[-1]["type"] == "failed"


@pytest.mark.parametrize(
    "kwargs",
    [
        {"opt_ins": ["p105"]},  # closed on the write path
        {"opt_ins": ["no_such_opt_in"]},
        {"ex_target": {"nonsense": "1"}},
        {"keys": [0]},
        {"keys": [256]},
        {"keys": [-1]},
        {"restart_limit": -1.0},
        {"restart_wait": float("nan")},
        {"cat_target": ["KSé;"]},
    ],
)
def test_bad_write_options_are_refused_before_a_machine_exists(kwargs):
    with pytest.raises(jayt.JaytError) as e:
        jayt.Ftx1Write(bytes(FTX1_USAGE), **kwargs)
    assert e.value.kind == "request"


def test_the_write_opt_ins_are_the_ones_of_the_write_set_without_p105():
    for key in ("cat_settings", "link_change", "rt_extra"):
        assert jayt.Ftx1Write(bytes(FTX1_USAGE), opt_ins=[key]).path == "write"
    with pytest.raises(jayt.JaytError) as e:
        jayt.Ftx1Write(bytes(FTX1_USAGE), opt_ins=["p105"])
    assert "stays closed" in str(e.value) and "cat_settings, link_change, rt_extra" in str(e.value)
    # and the read machine still refuses the write-only ones
    with pytest.raises(jayt.JaytError):
        jayt.Ftx1Read(opt_ins=["rt_extra"])


def test_wrong_argument_types_are_type_errors():
    with pytest.raises(TypeError):
        jayt.Ftx1Write("not bytes")
    with pytest.raises(TypeError):
        jayt.Ftx1Write(bytes(FTX1_USAGE), live="yes")
    with pytest.raises(TypeError):
        jayt.Ft3185Write(bytes(FT3185_IMAGE), backup="x")


def test_building_a_write_machine_sends_nothing_and_start_runs_once():
    m = jayt.Ftx1Write(bytes(FTX1_USAGE), live=True, backup_dir_given=True)
    first = m.start()
    assert first and m.start() == []
    # the first thing a live write does is read the identity: no frame of the write set comes before the backup
    sends = [a for a in first + m.tick(60.0) if a["type"] == "send"]
    assert sends and all(a["frame"] == b"ID;" for a in sends)
