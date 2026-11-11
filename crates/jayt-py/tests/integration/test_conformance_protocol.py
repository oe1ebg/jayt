"""Protocol conformance over the Python-exposed machines (SPEC R22, ADR 0004, 0015).

Every transcript of conformance/protocol is replayed. A read-path machine is made by its Python constructor, driven by
`jayt.serial.run` over a fake port that plays the recorded radio on a virtual clock, and must send exactly the recorded
host frames (under the recorded gate entries) and end as the transcript's outcome says. A write-path machine (`Ftx1Write`,
`Ft3185Write`) is made the same way from the transcript's arguments and driven by the scripted driver of the tests
(`support.drive_scripted`), because `jayt.serial.run` refuses every write machine: the frames it sends are the recorded
ones, the backup it hands to `save_backup` is the radio's image, and the outcome is the recorded one. Nothing opens a port.
"""
import hashlib

import pytest

import jayt
import jayt.serial as js
from contract import check_action, load
from corpus import CONFORMANCE, read_json, transcripts
from support import Clock, FakePort, TrapPort, drive_scripted

import protocol_fixtures as pf  # tools/ (put on sys.path by corpus): decodes the block frames of a transcript

ACTION_TYPES = set()
ALL = transcripts()
READS = [p for p in ALL if read_json(p)["path"] == "read"]
WRITES = [p for p in ALL if read_json(p)["path"] == "write"]
CONTRACT = load()


def read_opt_ins():
    """The opt-ins of the read path: the ones the read_allowlist of the FTX-1 dictionary names (from the spec)."""
    doc = read_json(CONFORMANCE.parent / "spec" / "dictionary" / "protocol_ftx1.json")
    found = set()
    for e in doc["read_allowlist"]:
        found.update([e["opt_in"]] if "opt_in" in e else [])
        match = e.get("match", {})
        found.update(r["opt_in"] for r in match.get("regions", []) if "opt_in" in r)
        found.update(g["opt_in"] for g in match.get("gated_keys", []))
    return found


READ_OPT_INS = read_opt_ins()


def name(p):
    return p.name[: -len(".transcript.json")]


def machine_of(doc):
    args = doc["host"]["args"]
    assert doc["host"]["call"] == "read"
    if doc["radio"] == "ft3185":
        return jayt.Ft3185Read()
    return jayt.Ftx1Read(
        baud=args.get("baud"),
        plan=args.get("plan", "rt"),
        ex_keys=args.get("ex_keys"),
        opt_ins=doc["opt_ins"],
        cat=bool(args.get("cat")),
        p105=bool(args.get("p105")),
    )


def recorded_keys(events):
    """The block keys of a write, in the order the machine asks for them: the key of each A0W frame, and of each A0R
    frame after the `PS9;` (the keys of the backup reads are the sequence's own)."""
    keys, powered = [], False
    for ev in events:
        if ev["dir"] != "h2r" or "data" not in ev:
            continue
        if ev["data"].startswith(b"A0W"):
            keys.append(ev["data"][3])
        elif ev["label"] == "PS9":
            powered = True
        elif powered and ev["data"].startswith(b"A0R"):
            keys.append(ev["data"][3])
    return keys


def write_machine_of(doc):
    images = pf.load_images(doc["images"], CONFORMANCE)
    events = pf.decode_events(doc["events"], images)
    args = doc["host"]["args"]
    assert doc["host"]["call"] == "write"

    def image(ref):
        return images[ref["$image"]] if ref is not None else None

    if doc["radio"] == "ft3185":
        return jayt.Ft3185Write(image(args["target"]), live=bool(args.get("live")), backup=image(args.get("backup")))
    return jayt.Ftx1Write(
        image(args["target"]),
        live=bool(args.get("live")),
        backup_dir_given="backup_dir" in args,
        all_blocks=bool(args.get("force")),
        opt_ins=doc["opt_ins"],
        ex_target=args.get("ex_target"),
        cat_target=args.get("cat_target"),
        backup_ve0=args.get("backup_ve0"),
        restart_limit=args.get("restart_limit"),
        keys=recorded_keys(events),
    )


def script_of(doc):
    images = pf.load_images(doc["images"], CONFORMANCE)
    script = []
    for ev in pf.decode_events(doc["events"], images):
        if ev["dir"] == "h2r":
            script.append(("host_lost" if ev.get("lost") else "host", ev["data"]))
        elif ev.get("event") == "disconnect":
            script.append(("gone",))
        else:
            script.append(("radio", ev["data"]))
    return script


def test_the_read_opt_ins_of_the_spec_are_the_two_the_package_accepts():
    assert READ_OPT_INS == {"cat_settings", "p105"}


def test_the_corpus_is_there():
    assert len(ALL) == 35 and len(READS) == 15 and len(WRITES) == 20


@pytest.mark.parametrize("path", READS, ids=name)
def test_read_transcript_replays_through_the_python_machine(path):
    doc = read_json(path)
    machine = machine_of(doc)
    assert machine.path == "read"
    clock = Clock()
    port = FakePort(script_of(doc), clock)
    progress = []
    final = js.run(machine, port, clock=clock, on_progress=progress.append)

    # the driver sent exactly the recorded host frames, in order, and nothing else
    assert port.violations == []
    assert port.closed
    left = port.script[port.pos :]
    assert not any(step[0] in ("host", "host_lost") for step in left), "host frames left unsent"

    # the outcome
    o = doc["outcome"]
    assert final["status"] == o["status"]
    assert final.get("reason") == o["reason"]
    image = final.get("image")
    digest = hashlib.sha256(image).hexdigest() if image is not None else None
    assert digest == o["image_sha256"]
    want = dict(o["details"])
    want.pop("gate", None)
    assert final["details"] == want
    if final["type"] == "done":
        assert left == [], "recorded radio events left unread after a normal end"
    if o["status"] == "refused" and o["details"].get("gate"):
        assert final["gate"]  # the wording of the gate's reason is the Rust gate's own

    # the bytes that crossed the wire hash to the transcript's
    assert hashlib.sha256(b"".join(port.written)).hexdigest() == doc["frames_sha256"]["h2r"]


@pytest.mark.parametrize("path", READS, ids=name)
def test_every_recorded_frame_is_admitted_under_its_recorded_entry(path):
    """Drive the machine by hand: each `send` action carries the gate entry the transcript names for that frame."""
    doc = read_json(path)
    machine = machine_of(doc)
    recorded = [(e["data"], e.get("entry")) for e in pf.decode_events(doc["events"], pf.load_images(doc["images"], CONFORMANCE)) if e["dir"] == "h2r"]
    port = FakePort(script_of(doc), Clock())
    sent = []

    class Spy:
        path = "read"

        def __getattr__(self, attr):
            fn = getattr(machine, attr)

            def call(*a):
                out = fn(*a)
                sent.extend((x["frame"], x["entry"]) for x in out if x["type"] == "send")
                for x in out:
                    check_action(x, CONTRACT, "action")
                    ACTION_TYPES.add(x["type"])
                return out

            return call

    js.run(Spy(), port, clock=port.clock)
    assert len(sent) == len(recorded)
    for (frame, entry), (rec_frame, rec_entry) in zip(sent, recorded):
        assert frame == rec_frame
        if rec_entry:
            assert entry == rec_entry


@pytest.mark.parametrize("path", WRITES, ids=name)
def test_write_transcript_replays_through_the_python_write_machine(path):
    doc = read_json(path)
    machine = write_machine_of(doc)
    assert machine.path == "write"
    images = pf.load_images(doc["images"], CONFORMANCE)
    port = FakePort(script_of(doc), Clock())
    backups = []
    final = drive_scripted(machine, port, on_backup=backups.append)

    # the machine sent exactly the recorded host frames, in order, and nothing else
    assert port.violations == []
    left = port.script[port.pos :]
    assert not any(step[0] in ("host", "host_lost") for step in left), "host frames left unsent"
    assert hashlib.sha256(b"".join(port.written)).hexdigest() == doc["frames_sha256"]["h2r"]

    # the outcome
    o = doc["outcome"]
    assert final["status"] == o["status"]
    assert final.get("reason") == o["reason"]
    image = final.get("image")
    assert (hashlib.sha256(image).hexdigest() if image is not None else None) == o["image_sha256"]
    want = dict(o["details"])
    want.pop("gate", None)
    assert final["details"] == want
    if final["type"] == "done":
        assert left == [], "recorded radio events left unread after a normal end"
    if o["status"] == "refused" and o["details"].get("gate"):
        assert final["gate"]

    # the backup: exactly one for a write that reached the radio, the radio's own image; none otherwise
    reached = doc["radio"] == "ftx1" and o["status"] not in ("refused", "dry_run")
    assert len(backups) == (1 if reached else 0)
    for b in backups:
        check_action(b, CONTRACT, "action")
        ACTION_TYPES.add(b["type"])
        assert b["image"] == images[doc["radio_config"]["image"]]
        assert isinstance(b["identity"], dict) and b["identity"]


@pytest.mark.parametrize("path", WRITES, ids=name)
def test_every_recorded_write_frame_is_admitted_under_its_recorded_entry(path):
    """Drive the write machine by hand: each `send` action carries the gate entry the transcript names for that frame,
    and no frame is sent between a `save_backup` action and the call of `backup_saved`."""
    doc = read_json(path)
    machine = write_machine_of(doc)
    images = pf.load_images(doc["images"], CONFORMANCE)
    recorded = [(e["data"], e.get("entry")) for e in pf.decode_events(doc["events"], images) if e["dir"] == "h2r"]
    sent, order = [], []

    class Spy:
        path = "write"

        def __getattr__(self, attr):
            fn = getattr(machine, attr)

            def call(*a):
                out = fn(*a)
                if attr == "backup_saved":
                    order.append("saved")
                for i, x in enumerate(out):
                    check_action(x, CONTRACT, "action")
                    ACTION_TYPES.add(x["type"])
                    if x["type"] == "send":
                        sent.append((x["frame"], x["entry"]))
                    if x["type"] == "save_backup":
                        order.append("save")
                        # nothing but the end may follow a save_backup in the same list
                        assert all(y["type"] in ("progress",) for y in out[i + 1 :]), out[i + 1 :]
                return out

            return call

    port = FakePort(script_of(doc), Clock())
    drive_scripted(Spy(), port)
    assert len(sent) == len(recorded)
    for (frame, entry), (rec_frame, rec_entry) in zip(sent, recorded):
        assert frame == rec_frame
        if rec_entry:
            assert entry == rec_entry
    assert order in ([], ["save", "saved"])


def test_the_write_transcripts_use_the_opt_ins_the_write_machine_accepts():
    used = set()
    for p in WRITES:
        used.update(read_json(p)["opt_ins"])
    assert used == {"cat_settings", "rt_extra"}
    for key in ("cat_settings", "link_change", "rt_extra"):
        assert jayt.Ftx1Write(bytes(129011), opt_ins=[key]).path == "write"
    # the read machine refuses the opt-ins that only a write uses
    for opt_in in used - READ_OPT_INS:
        with pytest.raises(jayt.JaytError):
            jayt.Ftx1Read(opt_ins=[opt_in])


@pytest.mark.parametrize("path", WRITES, ids=name)
def test_a_dry_run_of_every_write_transcript_sends_nothing(path):
    """The same arguments with `live` off: the machine plans and gates and writes nothing to the port."""
    doc = read_json(path)
    doc["host"]["args"]["live"] = False
    machine = write_machine_of(doc)
    port = FakePort([], Clock())
    final = drive_scripted(machine, port)
    assert port.written == [] and port.violations == []
    assert final["type"] in ("done", "failed")
    if final["type"] == "done":
        assert final["status"] == "dry_run"


@pytest.mark.parametrize("path", WRITES, ids=name)
def test_the_read_driver_refuses_every_write_transcript_machine_before_the_port_is_touched(path):
    doc = read_json(path)
    machine = write_machine_of(doc)
    port = TrapPort()
    with pytest.raises(jayt.JaytError) as e:
        js.run(machine, port)
    assert e.value.kind == "refused" and port.closed


def test_the_gated_transcript_ends_refused_with_the_gates_reason():
    doc = read_json(CONFORMANCE / "protocol" / "ftx1_read_p105_gated.transcript.json")
    assert doc["outcome"]["status"] == "refused" and doc["outcome"]["reason"] == "not_admitted"
    port = FakePort(script_of(doc), Clock())
    final = js.run(machine_of(doc), port, clock=port.clock)
    assert (final["status"], final["reason"]) == ("refused", "not_admitted")
    assert final["gate"]  # the reason the gate gave


def test_the_whole_corpus_runs_on_a_virtual_clock():
    # a clone receive that hears nothing waits minutes on the clock of the port; no test sleeps
    clock = Clock()
    final = js.run(jayt.Ft3185Read(), FakePort([], clock), clock=clock)
    assert final["type"] == "failed" and clock.now >= 300


def test_the_replays_produced_every_action_record_of_the_contract():
    """After the replays above, the records seen (all checked against the contract) are all of the contract's."""
    if not ACTION_TYPES:
        pytest.skip("the shape replay did not run (run the whole module)")
    assert ACTION_TYPES == set(CONTRACT["actions"]["records"])
