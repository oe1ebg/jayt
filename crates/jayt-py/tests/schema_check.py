"""A small validator for the subset of JSON Schema (draft 2020-12) that the output schemas of spec/schema/ use.

Test code only; standard library only (the package and its test environment take no JSON Schema library as a
dependency). Supported: type, enum, const, required, properties, additionalProperties, items, minimum, maximum, pattern,
anyOf, oneOf, allOf and $ref (to ``#/...`` and to the other files of spec/schema/ by relative name). An unknown keyword
is an error, so a schema that grows past this subset fails loudly instead of being validated too leniently.
"""
from __future__ import annotations

import json
import pathlib
import re
from typing import Any, Dict, List, Optional

SCHEMA_DIR = pathlib.Path(__file__).resolve().parents[3] / "spec" / "schema"

_ANNOTATIONS = {"$schema", "$id", "$defs", "title", "description", "doc", "default", "examples"}
_KNOWN = _ANNOTATIONS | {
    "$ref", "type", "enum", "const", "required", "properties", "additionalProperties", "items",
    "minimum", "maximum", "pattern", "anyOf", "oneOf", "allOf",
}
_cache: Dict[str, Any] = {}


def load_schema(file: str) -> Dict[str, Any]:
    """A schema file of spec/schema/ by file name (``detect.schema.json``)."""
    if file not in _cache:
        _cache[file] = json.loads((SCHEMA_DIR / file).read_text(encoding="utf-8"))
    return _cache[file]


def _pointer(root: Dict[str, Any], fragment: str) -> Any:
    node: Any = root
    for part in (p for p in fragment.split("/") if p):
        node = node[part.replace("~1", "/").replace("~0", "~")]
    return node


def _type_of(v: Any) -> str:
    if v is None:
        return "null"
    if isinstance(v, bool):
        return "boolean"
    if isinstance(v, int):
        return "integer"
    if isinstance(v, float):
        return "integer" if v.is_integer() else "number"
    if isinstance(v, str):
        return "string"
    if isinstance(v, list):
        return "array"
    return "object"


def _type_matches(want: str, v: Any) -> bool:
    got = _type_of(v)
    return want == got or (want == "number" and got == "integer")


def validate(value: Any, schema: Dict[str, Any], file: str, at: str = "$") -> List[str]:
    """The errors of ``value`` against ``schema`` (found in ``file``); an empty list means it is valid."""
    for k in schema:
        if k not in _KNOWN:
            raise ValueError("%s: keyword %s is not supported by the test validator" % (file, k))
    if "$ref" in schema:
        name, _, fragment = schema["$ref"].partition("#")
        target = name or file
        errors = validate(value, _pointer(load_schema(target), fragment), target, at)
        if errors:
            return errors
    errors = []
    if "const" in schema and schema["const"] != value:
        errors.append("%s: not the constant %r" % (at, schema["const"]))
    if "enum" in schema and value not in schema["enum"]:
        errors.append("%s: not one of %r" % (at, schema["enum"]))
    if "type" in schema:
        types = schema["type"] if isinstance(schema["type"], list) else [schema["type"]]
        if not any(_type_matches(t, value) for t in types):
            errors.append("%s: is %s, not %s" % (at, _type_of(value), " or ".join(types)))
    if isinstance(value, str) and "pattern" in schema and not re.search(schema["pattern"], value):
        errors.append("%s: does not match %s" % (at, schema["pattern"]))
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        if "minimum" in schema and value < schema["minimum"]:
            errors.append("%s: below %s" % (at, schema["minimum"]))
        if "maximum" in schema and value > schema["maximum"]:
            errors.append("%s: above %s" % (at, schema["maximum"]))
    if isinstance(value, list) and "items" in schema:
        for i, item in enumerate(value):
            errors.extend(validate(item, schema["items"], file, "%s[%d]" % (at, i)))
    if isinstance(value, dict):
        props = schema.get("properties", {})
        for key in schema.get("required", []):
            if key not in value:
                errors.append("%s: missing required key %s" % (at, key))
        extra = schema.get("additionalProperties")
        for key, v in value.items():
            if key in props:
                errors.extend(validate(v, props[key], file, "%s.%s" % (at, key)))
            elif extra is False:
                errors.append("%s: unexpected key %s" % (at, key))
            elif isinstance(extra, dict):
                errors.extend(validate(v, extra, file, "%s.%s" % (at, key)))
    for s in schema.get("allOf", []):
        errors.extend(validate(value, s, file, at))
    if "anyOf" in schema:
        branches = [validate(value, s, file, at) for s in schema["anyOf"]]
        if not any(not b for b in branches):
            errors.append("%s: matches none of the alternatives: %s" % (at, " | ".join(b[0] for b in branches)))
    if "oneOf" in schema:
        branches = [validate(value, s, file, at) for s in schema["oneOf"]]
        hits = sum(1 for b in branches if not b)
        if hits != 1:
            errors.append("%s: matches %d of the alternatives, not one: %s" % (at, hits, " | ".join(b[0] for b in branches if b)))
    return errors


def validate_file(value: Any, file: str, definition: Optional[str] = None) -> List[str]:
    """The errors of ``value`` against a whole schema file of spec/schema/, or against one of its named ``$defs``."""
    schema = load_schema(file)
    return validate(value, schema if definition is None else schema["$defs"][definition], file)
