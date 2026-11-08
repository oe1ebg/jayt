"""The API contract (`spec/dictionary/binding_api.json`) as the tests of the Python package use it.

``load()`` reads the contract, ``Samples`` builds its named inputs the way every binding's tests do (recipes `op` of the
contract), ``resolve()`` replaces ``{"$sample": name}`` in an example, and ``check_type()`` / ``check_result()`` check a
value against a type of the contract. Nothing here knows a function of the package: the tests do the calling.
"""
from __future__ import annotations

import copy
import json
import pathlib
import re
from typing import Any, Dict, List, Optional

import jayt

ROOT = pathlib.Path(__file__).resolve().parents[3]
CONTRACT_PATH = ROOT / "spec" / "dictionary" / "binding_api.json"


def load() -> Dict[str, Any]:
    return json.loads(CONTRACT_PATH.read_text(encoding="utf-8"))


def _set_path(doc: Dict[str, Any], path: str, value: Any) -> None:
    node = doc
    parts = path.split(".")
    for p in parts[:-1]:
        node = node[p]
    node[parts[-1]] = value


class Samples:
    """The named inputs of the contract, built on demand from their recipes."""

    def __init__(self, contract: Dict[str, Any]) -> None:
        self.recipes = contract["samples"]
        self.cache: Dict[str, Any] = {}

    def get(self, name: str) -> Any:
        if name not in self.cache:
            self.cache[name] = self._make(self.recipes[name])
        return copy.deepcopy(self.cache[name])

    def _make(self, r: Dict[str, Any]) -> Any:
        op = r["op"]
        if op == "bytes":
            return bytes(r["value"])
        if op == "zeros":
            return bytes(r["size"])
        if op == "literal":
            return r["value"]
        if op == "build":
            return jayt.build(r["document"], region=r.get("region"))["data"]
        if op == "export":
            return jayt.export(self.get(r["of"]), lossless=r.get("lossless", False))
        if op == "xor":
            data = bytearray(self.get(r["of"]))
            data[r["offset"]] ^= r["mask"]
            return bytes(data)
        if op == "set":
            doc = self.get(r["of"])
            _set_path(doc, r["path"], r["value"])
            return doc
        raise AssertionError("unknown sample op %r" % op)

    def resolve(self, value: Any) -> Any:
        if isinstance(value, dict):
            if set(value) == {"$sample"}:
                return self.get(value["$sample"])
            return {k: self.resolve(v) for k, v in value.items()}
        if isinstance(value, list):
            return [self.resolve(v) for v in value]
        return value


_BASE = re.compile(r"^(?P<base>bytes\|document|[^\[?]+)(?P<list>\[\])?(?P<null>\?)?$")


def check_type(value: Any, type_: str, contract: Dict[str, Any], where: str) -> None:
    """Assert that ``value`` is of the contract type ``type_`` (a union with null for a trailing ``?``)."""
    m = _BASE.match(type_)
    assert m, "%s: bad type %r" % (where, type_)
    if value is None and m["null"]:
        return
    if m["list"]:
        assert isinstance(value, list), "%s: %r is not a list" % (where, value)
        for i, item in enumerate(value):
            check_type(item, m["base"], contract, "%s[%d]" % (where, i))
        return
    base = m["base"]
    if base == "string":
        assert isinstance(value, str), "%s: %r is not a string" % (where, value)
    elif base == "int":
        assert isinstance(value, int) and not isinstance(value, bool), "%s: %r is not an int" % (where, value)
    elif base == "number":
        assert isinstance(value, (int, float)) and not isinstance(value, bool), "%s: %r is not a number" % (where, value)
    elif base == "bool":
        assert isinstance(value, bool), "%s: %r is not a bool" % (where, value)
    elif base == "bytes":
        assert isinstance(value, bytes), "%s: %r is not bytes" % (where, value)
    elif base == "bytes|document":
        assert isinstance(value, (bytes, dict)), "%s: %r is not bytes or a document" % (where, value)
    elif base in ("object", "document"):
        assert isinstance(value, dict), "%s: %r is not an object" % (where, value)
    elif base == "finding":
        assert isinstance(value, dict) and {"code", "severity", "rule", "region", "message"} <= set(value), (
            "%s: %r is not a finding" % (where, value)
        )
    elif base == "any":
        pass
    elif base == "baud":
        assert value in ("default", "auto") or (isinstance(value, int) and not isinstance(value, bool)), where
    elif base == "action":
        check_action(value, contract, where)
    elif base.startswith("enum:"):
        assert value in base[len("enum:"):].split("|"), "%s: %r is not one of %s" % (where, value, base)
    elif base.startswith("$"):
        check_shape(value, contract["shapes"][base[1:]], contract, where)
    else:
        raise AssertionError("%s: unknown type %r" % (where, type_))


def check_keys(value: Any, keys: Dict[str, str], optional: Dict[str, str], contract: Dict[str, Any], where: str) -> None:
    """The keys of ``value`` are exactly the required ones plus some of the optional ones, each of its type."""
    assert isinstance(value, dict), "%s: %r is not an object" % (where, value)
    missing = set(keys) - set(value)
    extra = set(value) - set(keys) - set(optional)
    assert not missing, "%s: missing keys %s" % (where, sorted(missing))
    assert not extra, "%s: undeclared keys %s" % (where, sorted(extra))
    for k, v in value.items():
        check_type(v, keys.get(k) or optional[k], contract, "%s.%s" % (where, k))


def check_shape(value: Any, shape: Dict[str, Any], contract: Dict[str, Any], where: str) -> None:
    check_keys(value, shape["keys"], shape.get("optional_keys", {}), contract, where)


def check_action(value: Any, contract: Dict[str, Any], where: str) -> None:
    assert isinstance(value, dict) and "type" in value, "%s: %r is not an action" % (where, value)
    record = contract["actions"]["records"].get(value["type"])
    assert record is not None, "%s: unknown action type %r" % (where, value["type"])
    check_keys({k: v for k, v in value.items() if k != "type"}, record["keys"], {}, contract, "%s (%s)" % (where, value["type"]))


def check_result(value: Any, result: Dict[str, Any], args: Dict[str, Any], contract: Dict[str, Any], where: str) -> None:
    """Check a function's result; ``args`` are the arguments of the call (a result may depend on one of them)."""
    while "by_arg" in result:
        result = result["true" if args.get(result["by_arg"]) else "false"]
    t = result["type"]
    if result.get("open"):
        assert isinstance(value, dict), "%s: %r is not an object" % (where, value)
    else:
        check_type(value, t, contract, where)


def optional_args(function: Dict[str, Any]) -> List[Dict[str, Any]]:
    return [a for a in function["args"] if a.get("optional")]


def required_args(function: Dict[str, Any]) -> List[Dict[str, Any]]:
    return [a for a in function["args"] if not a.get("optional")]


def example_args(function: Dict[str, Any], samples: Samples, with_optional: Optional[str] = None) -> Dict[str, Any]:
    """The example arguments: the required ones, plus the optional one named ``with_optional``."""
    out = {a["name"]: samples.resolve(a["example"]) for a in required_args(function)}
    if with_optional is not None:
        a = next(a for a in function["args"] if a["name"] == with_optional)
        for name in [with_optional] + a.get("requires", []):
            b = next(b for b in function["args"] if b["name"] == name)
            out[name] = samples.resolve(b["example"])
    return out
