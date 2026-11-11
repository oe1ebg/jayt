"""The package as a whole: it imports, its version follows the workspace, its API is the ADR's and its write machines are the only write names."""
import pathlib
import pickle
import re

import jayt
from jayt import _jayt

ROOT = pathlib.Path(__file__).resolve().parents[4]

ADR_API = [
    "detect", "check", "info", "export", "build", "convert", "diff", "dump", "document_to_yaml", "document_from_yaml",
    "spec_version", "dict_lookup", "dict_search", "cat_describe", "tones", "channels_get", "channels_set",
    "channels_delete", "settings_get", "settings_set",
]


def test_import_and_every_exported_name_exists():
    for name in jayt.__all__:
        assert hasattr(jayt, name), name
    for name in ADR_API:
        assert callable(getattr(jayt, name)), name
        assert getattr(jayt, name).__doc__, name
        assert name in jayt.__all__


def test_the_package_version_is_the_workspace_version():
    cargo = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    workspace = re.search(r'^\[workspace\.package\]\s*\nversion = "([^"]+)"', cargo, re.M).group(1)
    pyproject = (ROOT / "crates" / "jayt-py" / "pyproject.toml").read_text(encoding="utf-8")
    assert re.search(r'^version = "%s"' % re.escape(workspace), pyproject, re.M)


def test_the_only_write_names_are_the_two_gated_write_machines():
    names = [n for n in dir(jayt) + dir(_jayt) if not n.startswith("__")]
    # no send function, no raw write, no way to widen a list: the write path is two classes that the core builds
    assert sorted({n for n in names if "write" in n.lower()}) == ["Ft3185Write", "Ftx1Write"]
    assert not [n for n in names if n.lower().startswith(("send", "sent", "raw", "unsafe", "allow"))], names
    assert {"Ftx1Identify", "Ftx1Read", "Ft3185Read", "Ftx1Write", "Ft3185Write"} <= set(names)
    for n in ("Ftx1Write", "Ft3185Write"):
        assert n in jayt.__all__


def test_typed_package_marker_and_stub_ship_with_the_package():
    here = pathlib.Path(jayt.__file__).parent
    assert (here / "py.typed").exists()
    assert (here / "_jayt.pyi").exists()


def test_the_error_type_keeps_its_attributes_through_pickle():
    e = jayt.JaytError("parse", "bad", 7, "r")
    again = pickle.loads(pickle.dumps(e))
    assert (again.kind, again.message, again.offset, again.region) == ("parse", "bad", 7, "r")
    assert str(again) == "bad"
    assert "kind='parse'" in repr(e)
    assert isinstance(e, Exception)
