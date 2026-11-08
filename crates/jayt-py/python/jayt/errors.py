"""The one exception type of the package (ADR 0015)."""
from __future__ import annotations

from typing import Optional, Tuple

from . import _jayt

#: Every ``kind`` a :class:`JaytError` can have, from ``error_kinds`` of ``spec/dictionary/binding_api.json`` (the JavaScript
#: package has the same list).
ERROR_KINDS: Tuple[str, ...] = tuple(_jayt.error_kinds())


class JaytError(Exception):
    """An operation of jayt failed.

    Attributes:
        kind: what went wrong, one of :data:`ERROR_KINDS`: ``parse`` (the bytes are not what the format says; ``offset``
            and ``region`` say where), ``unknown_format``, ``document`` (an invalid radio document), ``request`` (the
            arguments cannot be served), ``refused`` (a gate said no: a built file with check errors, a write-path
            machine on a real port), ``template_required``, ``missing_country``, ``unsupported``, ``spec`` and ``json``
            (bugs in the embedded spec or the binding), ``transport`` (a serial port that cannot be opened or goes
            away), ``driver`` (the driver cannot run a machine to its end) and ``internal`` (the binding itself failed).
        message: the text of the error (also ``str(error)``).
        offset: the byte offset of a ``parse`` error, else ``None``.
        region: the name of the region of a ``parse`` error, else ``None``.

    Check findings are data (see :func:`jayt.check`), never errors.
    """

    def __init__(
        self,
        kind: str,
        message: str,
        offset: Optional[int] = None,
        region: Optional[str] = None,
    ) -> None:
        super().__init__(message)
        self.kind = kind
        self.message = message
        self.offset = offset
        self.region = region

    def __str__(self) -> str:
        return self.message

    def __repr__(self) -> str:
        return "JaytError(kind=%r, message=%r, offset=%r, region=%r)" % (
            self.kind,
            self.message,
            self.offset,
            self.region,
        )

    def __reduce__(self):  # keeps the attributes through pickle and multiprocessing
        return (JaytError, (self.kind, self.message, self.offset, self.region))
