"""jayt.serial: port listing through the core's classification, and the driver on fake ports. No port is opened."""
import sys
import types

import pytest

import jayt
import jayt.serial as js
from support import Clock, FakePort, StubMachine, TrapPort, done, failed, send, wait


def test_the_driver_runs_a_stub_machine_to_its_end():
    clock = Clock()
    port = FakePort([("host", b"ID;"), ("radio", b"ID0840;")], clock)
    machine = StubMachine(
        [
            [send(b"ID;"), wait(1.0)],  # start
            [done()],  # feed
        ]
    )
    final = js.run(machine, port, clock=clock)
    assert final["type"] == "done"
    assert machine.calls == [("start",), ("feed", b"ID0840;")]
    assert port.written == [b"ID;"] and port.closed and not port.violations


def test_a_wait_that_runs_out_ticks_the_machine_by_the_time_waited():
    clock = Clock()
    port = FakePort([], clock)
    machine = StubMachine([[wait(2.5)], [failed("timeout")]])
    final = js.run(machine, port, clock=clock)
    assert final["reason"] == "timeout"
    assert machine.calls == [("start",), ("tick", 2.5)]
    assert clock.now == 2.5 and port.timeout == 2.5


def test_the_driver_never_writes_anything_but_the_frames_of_send_actions():
    clock = Clock()
    port = FakePort([("host", b"A;"), ("host", b"B;")], clock)
    machine = StubMachine([[send(b"A;"), send(b"B;"), done()]])
    js.run(machine, port, clock=clock)
    assert port.written == [b"A;", b"B;"]


def test_progress_set_baud_and_nothing_to_read_in_the_loop():
    clock = Clock()
    port = FakePort([("radio", b"xx")], clock)
    progress = []
    machine = StubMachine(
        [
            [{"type": "set_baud", "baud": 9600}, {"type": "progress", "phase": "read", "unit": "steps", "done": 1, "total": 2}, wait(10)],
            [wait(10)],  # feed: the machine waits again
            [done()],  # tick
        ]
    )
    final = js.run(machine, port, clock=clock, on_progress=progress.append)
    assert final["type"] == "done" and port.baud_changes == [9600] and port.baudrate == 9600
    assert progress and progress[0]["done"] == 1
    # without a callback progress is ignored
    port2 = FakePort([], Clock())
    js.run(StubMachine([[{"type": "progress", "phase": "p", "unit": "u", "done": 0, "total": 1}, done()]]), port2, clock=port2.clock)


def test_a_silent_wait_keeps_waiting_until_its_deadline():
    clock = Clock()
    port = FakePort([], clock)
    # a read that returns nothing before the deadline leaves the deadline in force; the tick comes at the deadline
    machine = StubMachine([[wait(5)], [done()]])
    js.run(machine, port, clock=clock)
    assert machine.calls[-1] == ("tick", 5.0)


def test_an_error_of_the_port_means_the_radio_has_gone():
    # a failing read
    port = FakePort([("gone",)], Clock())
    machine = StubMachine([[wait(3)], [failed("disconnect")]])
    assert js.run(machine, port, clock=port.clock)["reason"] == "disconnect"
    assert machine.calls == [("start",), ("disconnected",)]
    # a failing write
    port = FakePort([("host", b"A;")], Clock())
    port.fail_write = True
    machine = StubMachine([[send(b"A;"), wait(1)], [failed("disconnect")]])
    assert js.run(machine, port, clock=port.clock)["type"] == "failed"
    assert machine.calls[-1] == ("disconnected",)
    # a failing rate change
    port = FakePort([], Clock())
    port.fail_baud = True
    machine = StubMachine([[{"type": "set_baud", "baud": 9600}], [failed("disconnect")]])
    assert js.run(machine, port, clock=port.clock)["type"] == "failed"


def test_the_actions_after_a_disconnect_are_dropped_and_the_wait_is_cleared():
    port = FakePort([], Clock())
    port.fail_write = True
    machine = StubMachine([[send(b"A;"), wait(1), send(b"B;")], [failed("disconnect")]])
    assert js.run(machine, port, clock=port.clock)["type"] == "failed"
    assert port.written == []


def test_a_machine_that_neither_acts_nor_waits_has_stalled():
    port = FakePort([], Clock())
    with pytest.raises(jayt.JaytError) as e:
        js.run(StubMachine([[]]), port, clock=port.clock)
    assert e.value.kind == "driver" and "stalled" in str(e.value)
    assert port.closed


def test_a_machine_that_never_ends_is_stopped():
    port = FakePort([], Clock())
    machine = StubMachine([[wait(1)]] + [[wait(1)]] * 10)
    with pytest.raises(jayt.JaytError) as e:
        js.run(machine, port, clock=port.clock, max_steps=3)
    assert e.value.kind == "driver" and "3 steps" in str(e.value)


def test_a_request_to_store_a_backup_is_refused_by_a_read_driver():
    port = FakePort([], Clock())
    with pytest.raises(jayt.JaytError) as e:
        js.run(StubMachine([[{"type": "save_backup"}]]), port, clock=port.clock)
    assert e.value.kind == "driver" and "save_backup" in str(e.value)


def test_a_write_path_machine_is_refused_before_anything_is_started_or_sent():
    port = FakePort([], Clock())
    machine = StubMachine([[send(b"W;")]], path="write")
    with pytest.raises(jayt.JaytError) as e:
        js.run(machine, port, clock=port.clock)
    assert e.value.kind == "refused" and "live writes are not enabled" in str(e.value)
    assert machine.calls == [] and port.written == [] and port.closed
    with pytest.raises(jayt.JaytError) as e:
        js.run(object(), FakePort([], Clock()))  # no path at all: not a machine of the read path
    assert e.value.kind == "refused"
    with pytest.raises(jayt.JaytError) as e:
        js.run_on_port(machine, "ftx1", "/dev/does-not-matter")
    assert e.value.kind == "refused"


def test_closing_a_port_that_fails_to_close_is_not_an_error():
    class Broken(FakePort):
        def close(self):
            raise OSError("gone")

    port = Broken([], Clock())
    assert js.run(StubMachine([[done()]]), port, clock=port.clock)["type"] == "done"


def test_a_real_machine_over_a_fake_port_that_never_answers_ends_without_sleeping():
    clock = Clock()
    port = FakePort([], clock)
    final = js.run(jayt.Ft3185Read(), port, clock=clock)
    assert final["type"] == "failed" and final["status"] == "aborted"
    assert clock.now >= 300 and port.closed  # the clone receive waits five minutes of virtual time


def test_a_real_machine_sends_only_through_its_gate_and_the_driver_writes_exactly_that():
    clock = Clock()
    port = FakePort([("host", b"ID;")], clock)  # the identify's first frame; the radio does not answer
    final = js.run(jayt.Ftx1Identify(), port, clock=clock)
    assert final["type"] == "failed"
    assert port.written and all(w.endswith(b";") for w in port.written)


# ---- listing and opening -----------------------------------------------------------------------------------------------


class _Info:
    def __init__(self, device, vid=None, pid=None, location=None, hwid="", manufacturer=None, product=None):
        self.device, self.vid, self.pid, self.location = device, vid, pid, location
        self.hwid, self.manufacturer, self.product = hwid, manufacturer, product


@pytest.fixture()
def fake_pyserial(monkeypatch):
    """A pyserial whose listing returns made-up ports and whose Serial records its arguments instead of opening."""
    serial = types.ModuleType("serial")
    tools = types.ModuleType("serial.tools")
    lp = types.ModuleType("serial.tools.list_ports")
    lp.comports = lambda: [
        _Info("/dev/ttyUSB1", 0x10C4, 0xEA70, "1-2:1.1"),
        _Info("/dev/ttyUSB0", 0x10C4, 0xEA70, "1-2:1.0", manufacturer="Silicon Labs", product="CP2105"),
        _Info("/dev/ttyS0"),
        _Info("/dev/rfcomm0", hwid="BLUETOOTH:xx"),
        _Info("COM3", 0x10C4, 0xEA70, None),
    ]
    opened = []

    class Serial:
        def __init__(self, name, **kw):
            self.name, self.kw, self.dtr, self.rts = name, kw, None, None
            opened.append(self)

    serial.Serial = Serial
    serial.PARITY_NONE, serial.PARITY_EVEN, serial.PARITY_ODD = "N", "E", "O"
    serial.tools = tools
    tools.list_ports = lp
    for name, mod in (("serial", serial), ("serial.tools", tools), ("serial.tools.list_ports", lp)):
        monkeypatch.setitem(sys.modules, name, mod)
    serial.opened = opened
    return serial


def test_enumerate_ports_describes_what_pyserial_lists(fake_pyserial):
    ports = {p["name"]: p for p in js.enumerate_ports()}
    assert list(ports) == sorted(ports)
    assert ports["/dev/ttyUSB0"]["interface"] == 0 and ports["/dev/ttyUSB1"]["interface"] == 1
    assert ports["/dev/ttyUSB0"]["kind"] == "usb" and ports["/dev/ttyUSB0"]["product"] == "CP2105"
    assert ports["COM3"]["interface"] is None
    assert ports["/dev/ttyS0"]["kind"] == "unknown" and ports["/dev/rfcomm0"]["kind"] == "bluetooth"


def test_list_ports_offers_only_the_ports_that_can_work(fake_pyserial):
    offered = js.list_ports()
    assert [p["name"] for p in offered] == ["/dev/ttyUSB0", "COM3"]
    assert {p["class"] for p in offered} == {"candidate", "interface_unknown"}
    everything = js.list_ports(include_all=True)
    assert len(everything) == 5 and {"not_programming", "other"} <= {p["class"] for p in everything}


def test_interface_numbers_from_locations():
    assert js._interface_of("1-2:1.0") == 0
    assert js._interface_of("3-1.4:1.3") == 3
    assert js._interface_of("20-1") is None and js._interface_of(None) is None


def test_open_port_uses_the_settings_of_the_spec(fake_pyserial):
    port = js.open_port("ftx1", "/dev/ttyUSB0")
    link = jayt.link_settings("ftx1")
    kw = port.kw
    assert kw["baudrate"] == link["default_baud"] and kw["bytesize"] == link["data_bits"]
    assert kw["stopbits"] == link["stop_bits"] and kw["parity"] == "N"
    assert (kw["xonxoff"], kw["rtscts"]) == (False, False)
    other = link["allowed_bauds"][0]
    assert js.open_port("ftx1", "/dev/ttyUSB0", baud=other).kw["baudrate"] == other
    with pytest.raises(jayt.JaytError) as e:
        js.open_port("ftx1", "/dev/ttyUSB0", baud=1)
    assert e.value.kind == "request"
    with pytest.raises(jayt.JaytError):
        js.open_port("ft991", "/dev/ttyUSB0")
    ft = js.open_port("ft3185", "COM4")
    assert ft.kw["baudrate"] == jayt.link_settings("ft3185")["default_baud"]


def test_open_port_honours_flow_control_parity_and_dtr_rts(fake_pyserial, monkeypatch):
    fake = {"default_baud": 9600, "allowed_bauds": [9600], "data_bits": 8, "parity": "even", "stop_bits": 2,
            "flow_control": "hardware", "assert_dtr_rts": True}
    monkeypatch.setattr(js._jayt, "link_settings", lambda radio: fake)
    port = js.open_port("ftx1", "X")
    assert port.kw["parity"] == "E" and port.kw["rtscts"] is True and port.kw["xonxoff"] is False
    assert port.dtr is True and port.rts is True
    fake.update(parity="odd", flow_control="software", assert_dtr_rts=False)
    port = js.open_port("ftx1", "X")
    assert port.kw["parity"] == "O" and port.kw["xonxoff"] is True and port.dtr is None


def test_run_on_port_opens_the_port_and_runs_a_read_machine(fake_pyserial, monkeypatch):
    clock = Clock()
    fake = FakePort([], clock)
    monkeypatch.setattr(js, "open_port", lambda radio, name, baud=None: fake)
    monkeypatch.setattr(js, "run", lambda machine, port, **kw: ("ran", machine, port, sorted(kw)))
    machine = StubMachine([])
    assert js.run_on_port(machine, "ftx1", "P", on_progress=print)[0] == "ran"


def test_without_pyserial_the_error_says_how_to_get_it(monkeypatch):
    monkeypatch.setitem(sys.modules, "serial", None)
    with pytest.raises(jayt.JaytError) as e:
        js.enumerate_ports()
    assert e.value.kind == "driver" and "jayt[serial]" in str(e.value)
    # the rest of the module needs no pyserial: the driver runs on a fake port
    port = FakePort([], Clock())
    assert js.run(StubMachine([[done()]]), port, clock=port.clock)["type"] == "done"


# ---- write machines never reach a port ----------------------------------------------------------------------------------


def write_machines():
    return [
        jayt.Ftx1Write(bytes(129011), live=True, backup_dir_given=True),
        jayt.Ftx1Write(bytes(129011)),  # a dry run is refused as well: the driver does not tell them apart
        jayt.Ft3185Write(bytes(6356), live=True, backup=bytes(6356)),
    ]


@pytest.mark.parametrize("index", range(3))
def test_run_refuses_a_real_write_machine_before_the_port_is_touched(index):
    machine = write_machines()[index]
    port = TrapPort()  # fails the test on any write, read, rate change or wait
    with pytest.raises(jayt.JaytError) as e:
        js.run(machine, port)
    assert e.value.kind == "refused" and "live writes are not enabled" in str(e.value)
    assert port.closed
    # the machine was not even started: its first start() still returns the opening actions
    assert machine.start()


@pytest.mark.parametrize("index", range(3))
def test_run_on_port_refuses_a_real_write_machine_before_a_port_is_opened(index, fake_pyserial, monkeypatch):
    def opened(*a, **k):
        raise AssertionError("open_port was called for a write-path machine")

    monkeypatch.setattr(js, "open_port", opened)
    with pytest.raises(jayt.JaytError) as e:
        js.run_on_port(write_machines()[index], "ftx1", "/dev/does-not-matter")
    assert e.value.kind == "refused"
    assert fake_pyserial.opened == []  # pyserial's Serial was never constructed


def test_the_class_check_refuses_a_write_machine_that_reports_a_read_path(monkeypatch):
    """The check by class is separate from the check by path: an object of a write class is refused even if it says `read`."""

    class Liar:
        path = "read"

        def start(self):
            raise AssertionError("started")

    monkeypatch.setattr(js._jayt, "Ftx1Write", Liar)
    port = TrapPort()
    with pytest.raises(jayt.JaytError) as e:
        js.run(Liar(), port)
    assert e.value.kind == "refused" and port.closed


def test_a_read_machine_still_runs_on_the_same_driver():
    clock = Clock()
    final = js.run(jayt.Ft3185Read(), FakePort([], clock), clock=clock)
    assert final["type"] == "failed"
