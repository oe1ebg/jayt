"""The serial transport of the package (optional extra ``jayt[serial]``, on pyserial).

It only drives a read-path protocol machine (:class:`jayt.Ftx1Identify`, :class:`jayt.Ftx1Read`,
:class:`jayt.Ft3185Read`): it writes the frames of the machine's ``send`` actions and nothing else, feeds what arrives
back to the machine and keeps the time. The decisions (which frame may be sent, what a reply means, when to give up) are
the machine's, from the spec. A write machine (:class:`jayt.Ftx1Write`, :class:`jayt.Ft3185Write`) exists in the
package, but this module refuses it, before a port is opened and before anything is sent: live writes to a radio are not
enabled (AGENTS.md "Radio safety"). There is no flag, option or environment variable that lifts the refusal.

Importing this module needs no pyserial; opening a port does.

>>> import jayt.serial  # doctest: +SKIP
>>> ports = jayt.serial.list_ports()  # doctest: +SKIP
"""
from __future__ import annotations

import re
import time
from collections import deque
from typing import Any, Callable, Dict, List, Optional

from . import _jayt
from .errors import JaytError

__all__ = ["list_ports", "enumerate_ports", "open_port", "run", "run_on_port"]

def _refuse_write(machine: Any) -> None:
    """Refuse a machine that is not on the read path. Two separate checks: the ``path`` the machine reports (anything
    but ``read``, also a missing one) and the write classes of the package, so that an object that lies about its path
    is refused as well."""
    path = getattr(machine, "path", None)
    if path != "read" or isinstance(machine, (_jayt.Ftx1Write, _jayt.Ft3185Write)):
        raise JaytError(
            "refused",
            "live writes are not enabled: a machine of the %r path cannot run on a real port" % (path,),
        )


#: The most calls into the machine one run may make (a full image read needs a few hundred).
MAX_STEPS = 1_000_000
#: The size of one read from the port.
_CHUNK = 8192


def _pyserial() -> Any:
    try:
        import serial  # type: ignore[import-not-found]
        import serial.tools.list_ports  # type: ignore[import-not-found]  # noqa: F401
    except ImportError as e:
        raise JaytError(
            "driver", "pyserial is not installed; install the extra: pip install 'jayt[serial]'"
        ) from e
    return serial


def _interface_of(location: Optional[str]) -> Optional[int]:
    """The USB interface number from a pyserial ``location`` such as ``1-2:1.0`` (Linux), else ``None``."""
    m = re.search(r":\d+\.(\d+)$", location or "")
    return int(m.group(1)) if m else None


def enumerate_ports() -> List[Dict[str, Any]]:
    """The serial ports the operating system lists, as the dicts :func:`jayt.classify_ports` takes. Opens nothing."""
    _pyserial()
    from serial.tools import list_ports as lp  # type: ignore[import-not-found]

    ports = []
    for p in lp.comports():
        usb = p.vid is not None
        hwid = (p.hwid or "").lower()
        ports.append(
            {
                "name": p.device,
                "kind": "usb" if usb else ("bluetooth" if "bluetooth" in hwid else "unknown"),
                "vid": p.vid,
                "pid": p.pid,
                "manufacturer": p.manufacturer,
                "product": p.product,
                "interface": _interface_of(p.location) if usb else None,
            }
        )
    return sorted(ports, key=lambda d: d["name"])


def list_ports(include_all: bool = False) -> List[Dict[str, Any]]:
    """The serial ports that can be a radio's programming port, classified by the core from the spec.

    With ``include_all``, ports no radio's USB id matches are listed too. Opens nothing.
    """
    from . import classify_ports

    classified = classify_ports(enumerate_ports())
    return classified if include_all else [c for c in classified if c["offered"]]


def open_port(radio: str, name: str, baud: Optional[int] = None) -> Any:
    """Open the port ``name`` with the settings of ``radio`` (``"ftx1"`` or ``"ft3185"``) from the spec.

    The caller names the port; nothing is picked here. Only ever opens a port when called.
    """
    serial = _pyserial()
    link = _jayt.link_settings(radio)
    rate = link["default_baud"] if baud is None else baud
    if rate not in link["allowed_bauds"]:
        raise JaytError(
            "request", "baud rate %s is not one the radio offers (%s)" % (rate, link["allowed_bauds"])
        )
    parity = {"none": serial.PARITY_NONE, "even": serial.PARITY_EVEN, "odd": serial.PARITY_ODD}[
        link["parity"]
    ]
    try:
        port = serial.Serial(
            name,
            baudrate=rate,
            bytesize=link["data_bits"],
            parity=parity,
            stopbits=link["stop_bits"],
            xonxoff=link["flow_control"] == "software",
            rtscts=link["flow_control"] == "hardware",
            timeout=1.0,
        )
        if link["assert_dtr_rts"]:
            port.dtr = True
            port.rts = True
    except Exception as e:  # noqa: BLE001 - pyserial raises SerialException, OSError and ValueError alike
        raise JaytError("transport", "cannot open %s: %s" % (name, e)) from e
    return port


def _read(port: Any, timeout: float) -> bytes:
    """What arrives within ``timeout`` seconds: the first byte, then whatever is already waiting."""
    port.timeout = timeout
    first = port.read(1)
    if not first:
        return b""
    waiting = port.in_waiting
    return first + (port.read(min(waiting, _CHUNK)) if waiting else b"")


def run(
    machine: Any,
    port: Any,
    clock: Callable[[], float] = time.monotonic,
    on_progress: Optional[Callable[[Dict[str, Any]], None]] = None,
    max_steps: int = MAX_STEPS,
) -> Dict[str, Any]:
    """Run a read-path ``machine`` over ``port`` to its end; returns its final ``done`` or ``failed`` action.

    ``port`` is a pyserial-like object: ``write(bytes)``, ``read(n)`` (blocking up to its ``timeout``),
    ``in_waiting``, ``timeout`` and ``baudrate`` attributes and ``close()``; it is closed at the end. ``clock`` is the
    time source (injectable for tests). An error of the port is "the radio has gone": the machine is told
    (``disconnected``) and ends the sequence.

    Raises :class:`JaytError` (``refused``) for a machine that is not on the read path, a write machine included
    (nothing is started or sent; the port is closed) and (``driver``) for a machine that asks to store a backup (only
    write machines do), for one that stalls or does not end.
    """
    try:
        _refuse_write(machine)
    except JaytError:
        _close(port)
        raise
    try:
        return _drive(machine, port, clock, on_progress, max_steps)
    finally:
        _close(port)


def _close(port: Any) -> None:
    try:
        port.close()
    except Exception:  # noqa: BLE001 - closing a port that is already gone is not an error
        pass


def _drive(
    machine: Any,
    port: Any,
    clock: Callable[[], float],
    on_progress: Optional[Callable[[Dict[str, Any]], None]],
    max_steps: int,
) -> Dict[str, Any]:
    queue: "deque[Dict[str, Any]]" = deque(machine.start())
    deadline: Optional[float] = None
    since = clock()
    steps = 0

    def gone() -> None:
        nonlocal deadline
        queue.clear()
        deadline = None
        queue.extend(machine.disconnected())

    while True:
        while queue:
            action = queue.popleft()
            kind = action["type"]
            if kind == "send":
                # the only bytes this driver ever writes: the frame of a send action
                try:
                    port.write(action["frame"])
                except Exception:  # noqa: BLE001 - any failure of the port means the radio is gone
                    gone()
            elif kind == "wait":
                since = clock()
                deadline = since + action["seconds"]
            elif kind == "set_baud":
                try:
                    port.baudrate = action["baud"]
                except Exception:  # noqa: BLE001
                    gone()
            elif kind == "progress":
                if on_progress is not None:
                    on_progress(action)
            elif kind in ("done", "failed"):
                return action
            else:  # save_backup: a write machine's request; this driver stores nothing
                raise JaytError("driver", "the machine asked for %r, which a read never does" % kind)
        steps += 1
        if steps > max_steps:
            raise JaytError("driver", "the protocol machine did not end within %d steps" % max_steps)
        if deadline is None:
            raise JaytError("driver", "the protocol machine stalled: no action, no wait")
        limit, deadline = deadline, None
        now = clock()
        if now >= limit:
            queue.extend(machine.tick(max(now - since, 0.0)))
            continue
        try:
            data = _read(port, limit - now)
        except Exception:  # noqa: BLE001
            gone()
            continue
        if data:
            queue.extend(machine.feed(data))
        else:
            deadline = limit


def run_on_port(
    machine: Any,
    radio: str,
    name: str,
    baud: Optional[int] = None,
    on_progress: Optional[Callable[[Dict[str, Any]], None]] = None,
) -> Dict[str, Any]:
    """Open ``name`` for ``radio`` (:func:`open_port`) and :func:`run` ``machine`` on it.

    The machine is checked before the port is opened: a write-path machine never reaches a real port.
    """
    _refuse_write(machine)
    return run(machine, open_port(radio, name, baud), on_progress=on_progress)
