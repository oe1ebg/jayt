"""jayt: Yaesu FTX-1 and FT-3185 codeplug files and radio protocols (SPEC R13, ADR 0015).

Everything is plain data: files are ``bytes``, radio documents are ``dict`` / ``list`` / ``str`` / ``int`` / ``float`` /
``bool`` / ``None`` as described by ``spec/schema/radio.schema.json``, and the results of ``detect``, ``check``, ``diff``,
``dump``, ``info`` and ``build`` have the shapes of ``spec/schema/detect.schema.json``, ``check_report.schema.json``,
``diff.schema.json``, ``dump.schema.json``, ``info.schema.json`` and ``build_result.schema.json``. All work is done by the Rust core from the spec embedded in the package; this module
adds docstrings and type hints. Failures raise :class:`JaytError`; check findings are data.

>>> import jayt
>>> jayt.spec_version()["spec_version"] is not None
True

The protocol machines (:class:`Ftx1Identify`, :class:`Ftx1Read`, :class:`Ft3185Read` of the read path,
:class:`Ftx1Write`, :class:`Ft3185Write` of the write path) do no I/O: they are driven by events and answer with lists
of action dicts. A write machine is a dry run unless ``live=True``. ``jayt.serial`` (optional extra ``jayt[serial]``, on
pyserial) drives a read machine over a real port and refuses a write machine there: live writes to a radio are not
enabled.
"""
from __future__ import annotations

from typing import Any, Dict, Iterable, List, Optional, Union

from . import _jayt
from ._jayt import Ft3185Read, Ft3185Write, Ftx1Identify, Ftx1Read, Ftx1Write
from .errors import ERROR_KINDS, JaytError

__all__ = [
    "JaytError",
    "ERROR_KINDS",
    "Document",
    "detect",
    "check",
    "info",
    "export",
    "build",
    "convert",
    "diff",
    "dump",
    "regions",
    "document_to_yaml",
    "document_from_yaml",
    "spec_version",
    "dict_lookup",
    "dict_search",
    "cat_describe",
    "tones",
    "channels_get",
    "channels_set",
    "channel_lists",
    "channels_delete",
    "settings_get",
    "settings_set",
    "classify_ports",
    "link_settings",
    "Ftx1Identify",
    "Ftx1Read",
    "Ft3185Read",
    "Ftx1Write",
    "Ft3185Write",
]

#: A radio document: plain data (``dict`` / ``list`` / scalars).
Document = Dict[str, Any]
#: A file: bytes (a ``bytearray`` or ``memoryview`` also works).
Data = Union[bytes, bytearray, memoryview]


def detect(data: Data) -> Dict[str, Any]:
    """Identify the format of ``data`` by content.

    Returns ``format``, ``layout``, ``radio``, ``size``, ``image_state``, ``sd_kind`` and ``notes``.
    Raises :class:`JaytError` (``unknown_format``) if no known format matches.
    """
    return _jayt.detect(data)


def check(data: Data, strict: bool = False) -> Dict[str, Any]:
    """Run the check rules over ``data`` (a file, or a radio document as JSON/YAML text bytes).

    Returns ``format``, ``findings`` (each with ``code``, ``severity``, ``rule``, ``offset``, ``region``, ``path``,
    ``message``), ``notes`` and ``ok``: true when there is no error finding (with ``strict``, no finding at all).
    Findings are data, not errors.
    """
    return _jayt.check(data, strict)


def info(data: Data) -> Dict[str, Any]:
    """The facts of a file (what ``jayt info --json`` prints)."""
    return _jayt.info(data)


def export(data: Data, lossless: bool = False, country: Optional[str] = None) -> Document:
    """The radio document of a file.

    ``lossless`` adds the keys (``unknown_hex`` and the like) that make ``build`` byte-identical; ``country`` names the
    RT Systems RadioCountry (a name such as ``"US"`` or its number) for the ARS tables of FTX-1 RT files.
    """
    return _jayt.export(data, lossless, country)


def build(
    document: Document,
    template: Union[None, Data, Document] = None,
    to: Optional[str] = None,
    country: Optional[str] = None,
    region: Optional[str] = None,
    force: bool = False,
) -> Dict[str, Any]:
    """Build a file from a radio document (the CLI's ``import``).

    ``to`` is the format key to build (default: ``document["source"]["format"]``); ``template`` is the bytes of a file
    (or a lossless document) that supplies what the document lacks; ``country`` is the RT RadioCountry; ``region`` is
    the FT-3185 region whose factory defaults a template-free build uses.

    The built file is checked first. With errors, or if it cannot be checked, :class:`JaytError` (``refused``) is
    raised unless ``force`` is true.

    ``template`` is the bytes of a file or a radio document. Returns ``{"data": bytes, "bytes": int, "errors": int,
    "warnings": int, "notes": [str], "findings": [...]}`` (plus ``check_failed`` when the check could not run and
    ``force`` was given).
    """
    return _jayt.build(document, template, to, country, region, force)


def convert(
    document: Document,
    to_radio: str,
    template: Union[None, Data, Document] = None,
    region: Optional[str] = None,
    to: Optional[str] = None,
    force: bool = False,
) -> Dict[str, Any]:
    """Convert a radio document to the other radio (``"FTX-1"`` or ``"FT-3185"``).

    ``template`` is a document or the bytes of a file of the target radio. ``region`` names the FT-3185 region
    (validated). With ``to`` (a format key such as ``"ft3185_image"``) the converted document is also built as a file,
    checked like :func:`build` and refused on errors unless ``force``.

    Returns ``{"document": ..., "notes": [str]}`` and, with ``to``, ``"file"``: the result of :func:`build`.
    """
    return _jayt.convert(document, to_radio, template, region, to, force)


def diff(old: Data, new: Data) -> Dict[str, Any]:
    """Compare two files: ``named`` differences, byte ``ranges``, ``bytes_skipped``, ``differs``."""
    return _jayt.diff(old, new)


def regions(data: Data) -> List[Dict[str, Any]]:
    """The regions of a file in the spec's tiling: ``key``, ``name``, ``kind``, ``format``, ``offset``, ``size``, ``parent``
    (nesting from the spec), ``space`` (``"file"`` or the derived byte string the offset belongs to) and ``note``."""
    return _jayt.regions(data)


def dump(data: Data, region: str, decoded: bool = False) -> Dict[str, Any]:
    """One region of a file: its bytes as ``hex`` with offset and size, or with ``decoded`` its decoded fields."""
    return _jayt.dump(data, region, decoded)


def document_to_yaml(document: Document) -> str:
    """The YAML text of a radio document (stable layout)."""
    return _jayt.document_to_yaml(document)


def document_from_yaml(text: str) -> Document:
    """The radio document in a YAML (or JSON) text."""
    return _jayt.document_from_yaml(text)


def spec_version() -> Dict[str, Any]:
    """The version of the spec embedded in the package."""
    return _jayt.spec_version()


def dict_lookup(key: str, limit: Optional[int] = None) -> Dict[str, Any]:
    """The dictionary entries (fields, menu items, CAT commands, check codes) with this key. ``limit``: 1 to 200, default 20."""
    return _jayt.dict_lookup(key, limit)


def dict_search(query: str, limit: Optional[int] = None) -> Dict[str, Any]:
    """The dictionary entries that match every word of ``query``. ``limit``: 1 to 200, default 20."""
    return _jayt.dict_search(query, limit)


def cat_describe(command: str, radio: str = "FTX-1") -> Dict[str, Any]:
    """What a CAT command means on ``radio``."""
    return _jayt.cat_describe(command, radio)


def tones(radio: Optional[str] = None) -> Dict[str, Any]:
    """The CTCSS and DCS tone tables."""
    return _jayt.tones(radio)


def channels_get(
    document: Document, list: str = "channels", slots: Optional[Iterable[int]] = None
) -> Dict[str, Any]:
    """The entries of ``list`` (any of ``channel_lists(radio)``, default ``"channels"``) of a document, all or those whose address (slot, index or position) is in ``slots``."""
    return _jayt.channels_get(document, list, slots)


def channels_set(
    document: Document, slot: int, fields: Dict[str, Any], list: str = "channels"
) -> Dict[str, Any]:
    """Set ``fields`` of the entry at address ``slot`` of ``list`` (a new channel entry is made for an empty ``channels`` slot; other lists change existing entries only).

    The input document is not changed. Returns ``list``, ``slot``, ``created``, ``changed`` and the edited ``document``.
    """
    return _jayt.channels_set(document, slot, fields, list)


def channels_delete(
    document: Document, slots: Iterable[int], list: str = "channels"
) -> Dict[str, Any]:
    """Remove the entries in ``slots`` from a ``list`` that allows it (``channel_lists``: ``delete``). The input document is not changed. Returns ``removed``, ``slots``, ``document``."""
    return _jayt.channels_delete(document, slots, list)


def settings_get(document: Document, setting: Optional[str] = None) -> Dict[str, Any]:
    """The settings of a document, or the one at the dotted path ``setting`` (``"apo"``, ``"radio_setting.mode_ssb.lcut_freq"``)."""
    return _jayt.settings_get(document, setting)


def settings_set(document: Document, setting: str, value: Any) -> Dict[str, Any]:
    """Set one setting. The input document is not changed. Returns ``old``, ``new`` and the edited ``document``."""
    return _jayt.settings_set(document, setting, value)


def classify_ports(ports: List[Dict[str, Any]]) -> List[Dict[str, Any]]:
    """Which of the described serial ports can be a radio's programming port. Pure: opens nothing.

    Each port is a dict with ``name`` and, where known, ``kind`` (``usb``, ``pci``, ``bluetooth``), ``vid``, ``pid``,
    ``manufacturer``, ``product`` and ``interface`` (the USB interface number). The result adds ``class``
    (``candidate``, ``interface_unknown``, ``not_programming``, ``other``), ``offered``, ``radio``, ``role`` and
    ``reason``.
    """
    return _jayt.classify_ports(ports)


def channel_lists(radio: str) -> Dict[str, Any]:
    """The lists of a radio's (``"ftx1"`` or ``"ft3185"``) document that ``channels_*`` address (``channels``, ``pms``,
    ``special.*``, ``home``, ``vfo``, ``pmg``, ``qmb``, ``band_stack.*``, ... as the radio has them), with ``address``,
    ``fixed_size``, ``create`` and ``delete`` of each, from the document schema."""
    return _jayt.channel_lists(radio)


def link_settings(radio: str) -> Dict[str, Any]:
    """The serial settings of ``"ftx1"`` or ``"ft3185"`` from the spec: ``default_baud``, ``allowed_bauds``, ``data_bits``,
    ``parity``, ``stop_bits``, ``flow_control``, ``assert_dtr_rts`` and ``usb_ids`` (``{"vid": int, "pid": int}``)."""
    return _jayt.link_settings(radio)

