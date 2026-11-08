"""The one exception type of the package (ADR 0015)."""
from __future__ import annotations

from typing import Optional


class JaytError(Exception):
    """An operation of jayt failed.

    Attributes:
        kind: what went wrong, one of ``parse`` (the bytes are not what the format says; ``offset`` and ``region`` say
            where), ``unknown_format``, ``document`` (an invalid radio document), ``request`` (the arguments cannot be
            served), ``refused`` (a gate said no: a built file with check errors, a frame the protocol gate does not
            admit), ``template_required``, ``missing_country``, ``unsupported``, ``spec`` (a bug in the embedded spec),
            ``json``, or ``driver`` (the serial driver).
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
