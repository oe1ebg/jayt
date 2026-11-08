"""Helpers of both test tiers: tiny synthetic files built by the package itself, and fake serial ports.

Nothing here opens a serial port. A fake port plays the radio.
"""
from __future__ import annotations

from typing import Any, Dict, List, Optional

import jayt


def ft3185_wire(region: str = "USA") -> bytes:
    """A small FT-3185 clone stream, built from the minimal document (no corpus file)."""
    return jayt.build({"radio": "FT-3185", "source": {"format": "ft3185_wire"}}, region=region)["data"]


def ftx1_image() -> bytes:
    """An all-zero FTX-1 image: the smallest file that detects and parses."""
    return bytes(129011)


class Clock:
    """A virtual clock: a fake port advances it when a read times out, so nothing sleeps."""

    def __init__(self) -> None:
        self.now = 0.0

    def __call__(self) -> float:
        return self.now


class FakePort:
    """A pyserial-like port that plays a script and records what the driver did.

    ``script`` is a list of steps: ``("host", bytes)`` (the driver must write exactly this next), ``("radio", bytes)``
    (the radio puts these bytes on the wire once every host step before it has been written), ``("host_lost", bytes)``
    (a host write that fails because the radio had gone), ``("gone",)`` (the radio goes away). A read that finds nothing released takes its whole timeout on the virtual ``clock`` and returns ``b""``.
    """

    def __init__(self, script: Optional[List[tuple]] = None, clock: Optional[Clock] = None) -> None:
        self.script = list(script or [])
        self.pos = 0
        self.clock = clock or Clock()
        self.timeout: Optional[float] = None
        self.baud_changes: List[int] = []
        self.fail_write = False
        self.fail_baud = False
        self._baudrate = 0
        self.written: List[bytes] = []
        self.violations: List[str] = []
        self.closed = False
        self.gone = False
        self._carry = b""

    # -- pyserial surface ----------------------------------------------------------------------------------------
    @property
    def in_waiting(self) -> int:
        return len(self._carry)

    @property
    def baudrate(self) -> int:
        return self._baudrate

    @baudrate.setter
    def baudrate(self, value: int) -> None:
        if self.fail_baud:
            raise OSError("baud rate refused")
        self._baudrate = value
        self.baud_changes.append(value)

    def write(self, data: bytes) -> int:
        if self.gone or self.fail_write:
            raise OSError("the radio had gone")
        self.written.append(bytes(data))
        step = self.script[self.pos] if self.pos < len(self.script) else None
        if step is not None and step[0] in ("host", "host_lost") and step[1] == bytes(data):
            self.pos += 1
            if step[0] == "host_lost":  # the write fails: the radio had gone
                self.gone = True
                raise OSError("the radio had gone")
        else:
            self.violations.append("unexpected write %s at step %d" % (bytes(data)[:16].hex(), self.pos))
            raise OSError("unexpected write")
        return len(data)

    def read(self, size: int = 1) -> bytes:
        if self.gone:
            raise OSError("the radio disconnected")
        if not self._carry:
            step = self.script[self.pos] if self.pos < len(self.script) else None
            if step is not None and step[0] == "radio":
                self._carry = step[1]
                self.pos += 1
            elif step is not None and step[0] == "gone":
                self.pos += 1
                self.gone = True
                raise OSError("the radio disconnected")
            else:
                self.clock.now += self.timeout or 0.0
                return b""
        out, self._carry = self._carry[:size], self._carry[size:]
        return out

    def close(self) -> None:
        self.closed = True


class StubMachine:
    """A scripted machine for the driver tests: ``replies`` are the action lists of the successive calls into it."""

    def __init__(self, replies: List[List[Dict[str, Any]]], path: str = "read") -> None:
        self.replies = list(replies)
        self.path = path
        self.calls: List[tuple] = []

    def _next(self, *call: Any) -> List[Dict[str, Any]]:
        self.calls.append(call)
        return self.replies.pop(0) if self.replies else []

    def start(self) -> List[Dict[str, Any]]:
        return self._next("start")

    def feed(self, data: bytes) -> List[Dict[str, Any]]:
        return self._next("feed", bytes(data))

    def tick(self, seconds: float) -> List[Dict[str, Any]]:
        return self._next("tick", round(seconds, 6))

    def disconnected(self) -> List[Dict[str, Any]]:
        return self._next("disconnected")


def wait(seconds: float) -> Dict[str, Any]:
    return {"type": "wait", "seconds": seconds}


def send(frame: bytes, entry: str = "R1") -> Dict[str, Any]:
    return {"type": "send", "frame": frame, "entry": entry}


def done(status: str = "completed") -> Dict[str, Any]:
    return {"type": "done", "status": status, "image": None, "details": {}}


def failed(reason: str = "disconnect") -> Dict[str, Any]:
    return {"type": "failed", "status": "aborted", "reason": reason, "gate": None, "details": {}}

