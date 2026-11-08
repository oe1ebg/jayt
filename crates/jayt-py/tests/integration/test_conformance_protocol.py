"""Protocol conformance over the Python-exposed machines (SPEC R22, ADR 0004, 0015).

Every read-path transcript of conformance/protocol is replayed: the machine is made by its Python constructor, driven by
`jayt.serial.run` over a fake port that plays the recorded radio on a virtual clock, and must send exactly the recorded
host frames (under the recorded gate entries) and end as the transcript's outcome says. Write-path transcripts cannot be
replayed: this build exposes no write machine, and the checks here prove that none can be made.
"""
import hashlib

import pytest

import jayt
import jayt.serial as js
from contract import check_action, load
from corpus import CONFORMANCE, read_json, transcripts
from support import Clock, FakePort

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
def test_a_write_transcript_cannot_be_replayed_because_no_write_machine_exists(path):
    doc = read_json(path)
    radio = doc["radio"]
    # no class for the write sequence of either radio
    for attr in ("Ftx1Write", "Ft3185Write", "Ftx1WriteConfig", "Ft3185WriteConfig"):
        assert not hasattr(jayt, attr)
    # the constructors of the read machines refuse the opt-ins that only a write uses
    for opt_in in doc["opt_ins"]:
        if opt_in in READ_OPT_INS:
            continue
        if radio == "ftx1":
            with pytest.raises(jayt.JaytError):
                jayt.Ftx1Read(opt_ins=[opt_in])
    # and a write-path machine of any origin is refused by the driver before anything is started or sent
    port = FakePort([], Clock())

    class WriteMachine:
        path = "write"
        started = False

        def start(self):
            self.started = True
            return []

    w = WriteMachine()
    with pytest.raises(jayt.JaytError) as e:
        js.run(w, port, clock=port.clock)
    assert e.value.kind == "refused" and not w.started and port.written == []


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


def test_the_replays_produced_every_action_record_but_the_write_machines():
    """After the replays above, the records seen (all checked against the contract) are the ones a read machine makes."""
    if not ACTION_TYPES:
        pytest.skip("the shape replay did not run (run the whole module)")
    assert ACTION_TYPES == set(CONTRACT["actions"]["records"]) - {"save_backup"}
