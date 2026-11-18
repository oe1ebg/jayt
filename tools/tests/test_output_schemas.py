"""The JSON that the `jayt` command line and the Python binding emit validates against spec/schema/ (SPEC R9-R11, R13, R22).

The validator is the real jsonschema Draft202012Validator over a referencing registry of every file in spec/schema/
(built as tools/spec_check.py does). Each output is checked against a `$ref` to one named definition.

Sources:
 * CLI: the `jayt` binary (`cargo build -p jayt-cli`), run with `--json` for detect, check, info, diff, dump (hex and
   --decoded) and, in the integration tier, export --lossless followed by import --json.
 * Python binding: the `jayt` package built by `uv run --project crates/jayt-py maturin develop`, driven by a helper script
   written to a temporary directory at test time (detect, check, info, diff, dump, build). The binding and the CLI emit
   the outputs from the same core API; the JavaScript binding is covered by the generated TypeScript types.

Tiers: the unit tier uses a synthetic zero FTX-1 image written to a temporary directory and a minimal synthetic FT-3185
clone stream built by the package itself (no file of conformance/); the integration tier (`-m integration`) is
parametrised over the real listing of conformance/files. The failure cases take a valid document, remove one required
key or add one extra key, and assert that the validator refuses it and names the key.

The two builds are taken under a lock file (standard library), so `pytest -n auto` builds once, and they are incremental,
so the test passes on a clean tree and on a built one. No shared target directory is ever deleted.
"""
import contextlib
import hashlib
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import time

import pytest
from jsonschema import Draft202012Validator
from referencing import Registry, Resource
from referencing.jsonschema import DRAFT202012

ROOT = pathlib.Path(__file__).resolve().parents[2]
SCHEMA_DIR = ROOT / "spec" / "schema"
CONFORMANCE_FILES = ROOT / "conformance" / "files"
SCHEMA_ID_PREFIX = "https://jayt.invalid/spec/schema/"
STALE_LOCK_SECONDS = 3600
OUTPUT_STEMS = ("detect", "check_report", "info", "diff", "dump", "build_result", "convert")

# ---------------------------------------------------------------- the real validator over the whole schema directory


def _load_registry():
    schemas, resources = {}, []
    for p in sorted(SCHEMA_DIR.glob("*.json")):
        s = json.loads(p.read_text(encoding="utf-8"))
        schemas[p.name] = s
        res = Resource.from_contents(s, default_specification=DRAFT202012)
        resources.append((p.name, res))
        if "$id" in s:
            resources.append((s["$id"], res))
    return Registry().with_resources(resources), schemas


REGISTRY, SCHEMAS = _load_registry()
_CHECKED = set()
_VALIDATORS = {}


def validator_for(schema, definition):
    """Validator of `$ref` to `<schema>.schema.json` (whole file) or to one of its `$defs`."""
    key = (schema, definition)
    if key not in _VALIDATORS:
        name = schema + ".schema.json"
        if name not in _CHECKED:
            Draft202012Validator.check_schema(SCHEMAS[name])
            _CHECKED.add(name)
        ref = SCHEMA_ID_PREFIX + name + ("#/$defs/" + definition if definition else "")
        _VALIDATORS[key] = Draft202012Validator({"$ref": ref}, registry=REGISTRY)
    return _VALIDATORS[key]


def errors_of(schema, definition, document):
    return list(validator_for(schema, definition).iter_errors(document))


def describe(errors):
    return "; ".join(
        "%s: %s" % ("/".join(str(p) for p in e.absolute_path) or "(root)", str(e.message)[:160]) for e in errors[:6]
    )


class Output:
    """One emitted document and the schema definition it must satisfy."""

    def __init__(self, source, command, schema, definition, document):
        self.source, self.command, self.schema, self.definition, self.document = (
            source, command, schema, definition, document,
        )

    @property
    def label(self):
        return "%s %s (%s.schema.json#%s)" % (self.source, self.command, self.schema, self.definition or "")

    def negative_definition(self):
        """The definition the failure cases use: `info` has one per format, named like the `format` key."""
        return self.document["format"] if self.schema == "info" else self.definition


def assert_valid(out):
    errors = errors_of(out.schema, out.definition, out.document)
    assert not errors, "%s rejected: %s" % (out.label, describe(errors))
    if out.schema == "info":  # the format definition must accept it too, so the failure cases start from a valid document
        errors = errors_of("info", out.document["format"], out.document)
        assert not errors, "%s rejected by info.schema.json#%s: %s" % (out.label, out.document["format"], describe(errors))


# one required key to remove per definition (the CLI-only `file`, `output` among them)
REMOVE_KEY = {
    "detected": "size",
    "detected_cli": "file",
    "check_report": "ok",
    "check_report_cli": "file",
    "diff_report": "differs",
    "diff_report_cli": "differs",
    "region_dump": "hex",
    "build_result": "warnings",
    "build_result_cli": "output",
}
INFO_REMOVE_KEY = "file_size"


def assert_refused_without_key(out):
    definition = out.negative_definition()
    if out.definition == "region_decoded":
        return
    key = INFO_REMOVE_KEY if out.schema == "info" else REMOVE_KEY[out.definition]
    assert key in out.document, "%s: the document has no key %s to remove" % (out.label, key)
    damaged = {k: v for k, v in out.document.items() if k != key}
    errors = errors_of(out.schema, definition, damaged)
    assert errors, "%s.schema.json#%s accepted a document without the required key %r" % (out.schema, definition, key)
    assert any("'%s'" % key in e.message for e in errors), (
        "%s.schema.json#%s refused the document without %r but not for that key: %s" % (out.schema, definition, key, describe(errors))
    )


def assert_refused_with_extra_key(out):
    if out.definition == "region_decoded":
        return
    definition = out.negative_definition()
    damaged = dict(out.document, surprise_key=1)
    errors = errors_of(out.schema, definition, damaged)
    assert errors, "%s.schema.json#%s accepted an extra key (additionalProperties must be false)" % (out.schema, definition)
    assert any("'surprise_key'" in e.message for e in errors), (
        "%s.schema.json#%s refused the extra key for another reason: %s" % (out.schema, definition, describe(errors))
    )


# ---------------------------------------------------------------- builds under a lock


@contextlib.contextmanager
def build_lock(name, timeout=3600.0):
    """A cross-process lock on a file in the temporary directory (O_EXCL; a lock older than an hour is stale)."""
    tag = hashlib.sha256(str(ROOT).encode("utf-8")).hexdigest()[:12]
    path = pathlib.Path(tempfile.gettempdir()) / ("jayt-output-schemas-%s-%s.lock" % (tag, name))
    deadline = time.monotonic() + timeout
    while True:
        try:
            os.close(os.open(str(path), os.O_CREAT | os.O_EXCL | os.O_WRONLY))
            break
        except FileExistsError:
            try:
                if time.time() - path.stat().st_mtime > STALE_LOCK_SECONDS:
                    path.unlink()
                    continue
            except OSError:
                continue  # the holder released it in the meantime
            if time.monotonic() > deadline:
                raise TimeoutError("waiting for the build lock %s (remove it if no test run is active)" % path)
            time.sleep(0.5)
    try:
        yield
    finally:
        try:
            path.unlink()
        except OSError:
            pass


def need_tool(name):
    if shutil.which(name) is None:
        pytest.skip("%s is not installed; this test needs it to build jayt" % name)


def run(argv, **kwargs):
    return subprocess.run(
        argv, cwd=str(ROOT), stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8", errors="replace", **kwargs
    )


@pytest.fixture(scope="session")
def jayt_binary():
    need_tool("cargo")
    with build_lock("cargo"):
        built = run(["cargo", "build", "-p", "jayt-cli"])
        assert built.returncode == 0, "cargo build -p jayt-cli failed:\n%s" % built.stderr[-3000:]
        meta = run(["cargo", "metadata", "--format-version", "1", "--no-deps"])
        assert meta.returncode == 0, "cargo metadata failed:\n%s" % meta.stderr[-2000:]
    target = pathlib.Path(json.loads(meta.stdout)["target_directory"])
    binary = target / "debug" / ("jayt.exe" if sys.platform == "win32" else "jayt")
    assert binary.is_file(), "no jayt binary at %s" % binary
    return binary


HELPER = '''\
"""Prints the outputs of the jayt Python binding as JSON (written by tools/tests/test_output_schemas.py)."""
import json
import pathlib
import sys

import jayt


def first_decoded(data):
    for region in jayt.regions(data):
        try:
            return jayt.dump(data, region["key"], decoded=True)
        except jayt.JaytError as e:
            # a region without decoded fields, or one the decoder cannot read on its own
            if e.kind in ("request", "parse") or "record field without element" in str(e):
                continue
            raise
    return None


def as_result(built):
    return dict(built, data=list(built["data"]))


def of_file(data, country):
    out = {
        "detect": jayt.detect(data),
        "check": jayt.check(data),
        "info": jayt.info(data),
        "diff": jayt.diff(data, data),
        "dump_hex": jayt.dump(data, jayt.regions(data)[0]["key"]),
        "dump_decoded": first_decoded(data),
    }
    doc = jayt.export(data, lossless=True, country=country)
    out["build"] = as_result(jayt.build(doc, template=data, country=country, force=True))
    return out


def of_wire(out_path):
    built = jayt.build({"radio": "FT-3185", "source": {"format": "ft3185_wire"}}, region="USA")
    data = built["data"]
    if out_path:  # the same stream, for the command line tests
        pathlib.Path(out_path).write_bytes(bytes(data))
    return {
        "detect": jayt.detect(data),
        "check": jayt.check(data),
        "info": jayt.info(data),
        "diff": jayt.diff(data, data),
        "build": as_result(built),
    }


def of_minimal(data):
    return {
        "detect": jayt.detect(data),
        "check": jayt.check(data),
        "info": jayt.info(data),
        "diff": jayt.diff(data, data),
        "dump_hex": jayt.dump(data, jayt.regions(data)[0]["key"]),
        "dump_decoded": first_decoded(data),
    }


results = {}
for entry in json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")):
    if entry["kind"] == "ft3185_wire":
        results[entry["name"]] = of_wire(entry.get("out"))
    elif entry["kind"] == "minimal":
        results[entry["name"]] = of_minimal(pathlib.Path(entry["path"]).read_bytes())
    else:
        results[entry["name"]] = of_file(pathlib.Path(entry["path"]).read_bytes(), entry["country"])
sys.stdout.write(json.dumps(results))
'''


def binding_outputs(work_dir, entries):
    """Build the binding once (under the lock) and run the helper over `entries`; returns {name: {key: document}}."""
    need_tool("uv")
    need_tool("cargo")
    work_dir.mkdir(parents=True, exist_ok=True)
    script = work_dir / "binding_outputs.py"
    script.write_text(HELPER, encoding="utf-8")
    spec = work_dir / "entries.json"
    spec.write_text(json.dumps(entries), encoding="utf-8")
    project = str(ROOT / "crates" / "jayt-py")
    with build_lock("maturin"):
        built = run(["uv", "run", "--project", project, "maturin", "develop", "-m", str(ROOT / "crates" / "jayt-py" / "Cargo.toml")])
        assert built.returncode == 0, "maturin develop failed:\n%s" % (built.stderr[-3000:] + built.stdout[-1000:])
        ran = run(["uv", "run", "--project", project, "python", str(script), str(spec)], env=dict(os.environ, PYTHONIOENCODING="utf-8"))
    assert ran.returncode == 0, "the binding helper failed:\n%s" % ran.stderr[-3000:]
    return json.loads(ran.stdout)


BINDING_DEFS = (
    ("detect", "detect", "detected"),
    ("check", "check_report", "check_report"),
    ("info", "info", None),
    ("diff", "diff", "diff_report"),
    ("dump_hex", "dump", "region_dump"),
    ("dump_decoded", "dump", "region_decoded"),
    ("build", "build_result", "build_result"),
)


def binding_list(source, produced):
    outs = []
    for key, schema, definition in BINDING_DEFS:
        if key in produced and produced[key] is not None:
            outs.append(Output(source, key, schema, definition, produced[key]))
    return outs


# ---------------------------------------------------------------- the CLI


def fields_regions():
    data = json.loads((ROOT / "spec" / "dictionary" / "fields.json").read_text(encoding="utf-8"))
    return data["regions"]


def region_candidates(detected):
    """Region keys of the detected format (and of the FTX-1 image, whose regions an ADMS or microSD file contains)."""
    formats = [detected["format"]]
    if detected.get("radio") == "FTX-1" and "ftx1_image" not in formats:
        formats.append("ftx1_image")
    return [r["key"] for f in formats for r in fields_regions() if r["format"] == f]


def cli_json(binary, args, what):
    done = subprocess.run(
        [str(binary), "--json"] + [str(a) for a in args],
        cwd=str(ROOT), stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8", errors="replace",
    )
    return done.returncode, done.stdout, done.stderr


def cli_document(binary, args):
    code, out, err = cli_json(binary, args, args[0])
    assert code in (0, 1), "jayt --json %s: exit %d: %s" % (" ".join(str(a) for a in args), code, err[-500:])
    try:
        return json.loads(out.strip())
    except ValueError as e:
        raise AssertionError("jayt --json %s printed no JSON (%s): %s" % (" ".join(str(a) for a in args), e, out[:300]))


def cli_outputs(binary, path, work_dir, country=None, with_import=False):
    source = "cli:" + path.name
    outs = []
    detected = cli_document(binary, ["detect", path])
    outs.append(Output(source, "detect", "detect", "detected_cli", detected))
    outs.append(Output(source, "check", "check_report", "check_report_cli", cli_document(binary, ["check", path])))
    outs.append(Output(source, "info", "info", None, cli_document(binary, ["info", path])))
    outs.append(Output(source, "diff", "diff", "diff_report_cli", cli_document(binary, ["diff", path, path])))

    candidates = region_candidates(detected)
    hex_done = decoded_done = False
    for key in candidates[:60]:
        if not hex_done:
            code, out, _ = cli_json(binary, ["dump", path, key], "dump")
            if code == 0:
                outs.append(Output(source, "dump " + key, "dump", "region_dump", json.loads(out.strip())))
                hex_done = True
        if not decoded_done:
            code, out, _ = cli_json(binary, ["dump", path, key, "--decoded"], "dump --decoded")
            if code == 0:
                outs.append(Output(source, "dump --decoded " + key, "dump", "region_decoded", json.loads(out.strip())))
                decoded_done = True
        if hex_done and decoded_done:
            break
    assert hex_done, "%s: no region of %s could be dumped in the hex form" % (path.name, candidates[:5])

    if with_import:
        doc = work_dir / (path.name + ".doc.json")
        extra = ["--country", country] if country else []
        done = subprocess.run(
            [str(binary), "export", str(path), "--lossless", "-o", str(doc)] + extra,
            cwd=str(ROOT), stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8", errors="replace",
        )
        assert done.returncode == 0, "jayt export --lossless %s: %s" % (path.name, done.stderr[-500:])
        built = cli_document(
            binary,
            ["import", doc, "-o", work_dir / ("out-" + path.name), "--template", path, "--force"] + extra,
        )
        outs.append(Output(source, "import", "build_result", "build_result_cli", built))
    return outs


# ---------------------------------------------------------------- inputs


@pytest.fixture(scope="session")
def work_root(tmp_path_factory):
    return tmp_path_factory.mktemp("jayt-output-schemas")


@pytest.fixture(scope="session")
def zero_image(work_root):
    path = work_root / "zero.bin"
    path.write_bytes(bytes(129011))
    return path


@pytest.fixture(scope="session")
def wire_file(work_root):
    return work_root / "wire.bin"


@pytest.fixture(scope="session")
def unit_cli_outputs(jayt_binary, zero_image, wire_file, unit_binding_outputs, work_root):
    # the FT-3185 stream is written by the binding helper (unit_binding_outputs), so it exists here
    assert wire_file.is_file(), "the binding helper wrote no FT-3185 stream to %s" % wire_file
    return cli_outputs(jayt_binary, zero_image, work_root) + cli_outputs(jayt_binary, wire_file, work_root, with_import=True)


@pytest.fixture(scope="session")
def unit_binding_outputs(zero_image, wire_file, work_root):
    produced = binding_outputs(
        work_root / "binding-unit",
        [
            {"kind": "minimal", "name": "zero", "path": str(zero_image)},
            {"kind": "ft3185_wire", "name": "wire", "out": str(wire_file)},
        ],
    )
    return binding_list("binding:zero", produced["zero"]) + binding_list("binding:ft3185_wire", produced["wire"])


def country_of(path):
    """The RadioCountry a fixture is exported with (RT files do not store it; the ADMS `country_uk` case is UK)."""
    if "_rt_" in path.name:
        return "US" if "country_us" in path.name else "4"
    if "country_uk" in path.name:
        return "UK"
    return None


def fixtures():
    if not CONFORMANCE_FILES.is_dir():
        return []
    return sorted(p for p in CONFORMANCE_FILES.iterdir() if p.suffix != ".json" and not p.name.startswith("."))


FIXTURES = fixtures()


@pytest.fixture(scope="session")
def corpus_binding_outputs(work_root):
    entries = [{"kind": "file", "name": p.name, "path": str(p), "country": country_of(p)} for p in FIXTURES]
    return binding_outputs(work_root / "binding-corpus", entries)


# ---------------------------------------------------------------- unit tier


def test_the_schema_directory_loads_and_the_output_schemas_are_valid_draft_2020_12():
    for stem in OUTPUT_STEMS:
        validator_for(stem, None)
        assert SCHEMAS[stem + ".schema.json"]["$id"] == SCHEMA_ID_PREFIX + stem + ".schema.json"
    for stem, definition in (
        ("detect", "detected"), ("detect", "detected_cli"), ("check_report", "check_report"), ("check_report", "check_report_cli"),
        ("diff", "diff_report"), ("diff", "diff_report_cli"), ("dump", "region_dump"), ("dump", "region_decoded"),
        ("build_result", "build_result"), ("build_result", "build_result_cli"), ("info", "ftx1_image"),
        ("convert", "convert_result"),
    ):
        assert definition in SCHEMAS[stem + ".schema.json"]["$defs"], "%s.schema.json has no $defs/%s" % (stem, definition)
        validator_for(stem, definition)


def test_every_object_definition_with_properties_is_closed():
    """additionalProperties is false on every definition that lists properties, so an extra key is refused (the only open
    definition is the map without `properties`, dump `region_decoded`; info `counts` is closed to the slot categories)."""
    open_defs = []
    for stem in OUTPUT_STEMS:
        for name, d in SCHEMAS[stem + ".schema.json"]["$defs"].items():
            if "properties" in d and d.get("additionalProperties") is not False:
                open_defs.append("%s#%s" % (stem, name))
            elif name == "counts" and d.get("additionalProperties") is not False:
                open_defs.append("%s#%s" % (stem, name))
    assert open_defs == [], "definitions that allow extra keys: %s" % open_defs
    # dump#region_decoded is the one open definition: it lists no properties
    assert "properties" not in SCHEMAS["dump.schema.json"]["$defs"]["region_decoded"]
    counts = SCHEMAS["info.schema.json"]["$defs"]["counts"]
    assert counts["additionalProperties"] is False and "open" not in counts["description"]


def test_no_info_key_is_left_without_a_type():
    text = (SCHEMA_DIR / "info.schema.json").read_text(encoding="utf-8")
    assert "No fixed type" not in text and "without a `type`" not in text


def test_the_info_slot_categories_are_the_categories_of_the_dictionary():
    """The closed `counts` of info.schema.json lists the slot categories of the FTX-1 layouts: the labels of the
    `rt_document_slots` rule of the normalisation dictionary."""
    norm = json.loads((ROOT / "spec" / "dictionary" / "normalisation.json").read_text(encoding="utf-8"))
    rules = [r for r in _walk_rules(norm) if r.get("key") == "rt_document_slots"]
    assert len(rules) == 1
    labels = set(rules[0]["params"]["labels"])
    assert labels == set(SCHEMAS["info.schema.json"]["$defs"]["counts"]["properties"])


def _walk_rules(node):
    if isinstance(node, dict):
        if "key" in node and "params" in node:
            yield node
        for v in node.values():
            yield from _walk_rules(v)
    elif isinstance(node, list):
        for v in node:
            yield from _walk_rules(v)


# ---------------------------------------------------------------- info: types, slot categories, kinds (unit tier)

SD_MEMLIST = {
    "format": "ftx1_sd", "radio": "FTX-1", "kind": "memlist", "file_size": 101592,
    "banner": {"name": "MemList", "version": 80, "checksum": "1200E83C"},
    "body": {"offset": 576, "length": 101016, "type": 0, "version": 80},
    "slots_used": {"normal": 65, "pms": 0}, "used_bits_without_record": 0, "pad_zero": True,
}
SD_MENU = {
    "format": "ftx1_sd", "radio": "FTX-1", "kind": "menu", "file_size": 101592,
    "banner": {"name": "Menu", "version": 80, "checksum": "2F973F7F"},
    "body": {"offset": 576, "length": 101016, "type": 1, "version": 80},
    "items_shown": 398, "items_raw": 5, "tail_zero": False,
}
FT_IMAGE = {
    "format": "ft3185_image", "radio": "FT-3185", "model_code": "AH087N", "file_size": 6356,
    "slots_used": {"channels": 1, "pms": 0}, "home_used": False,
}
FT_WIRE = {
    "format": "ft3185_wire", "radio": "FT-3185", "model_code": "AH087N", "file_size": 100, "frames": 3, "data_bytes": 90,
}
FT_RT = {
    "format": "ft3185_rt", "radio": "FT-3185", "file_size": 74113, "image_state": "READIMAGE", "model_code": "AH087N",
    "slots_used": {"channels": 1, "pms": 0}, "pmg_count": 3, "vendor_entries": 1,
}
FTX_RT = {
    "format": "ftx1_rt", "radio": "FTX-1", "layout": "new", "file_size": 559460, "image_state": "READIMAGE",
    "radio_specific_offset": 352934, "radio_specific_size": 77493, "image_offset": 430436, "image_length": 129011,
    "tail_length": 0, "slots_used": {"normal": 119, "pms": 0, "five_mhz": 3, "emg": 0}, "vfo_used": 0, "home_count": 5,
    "image_slots_used": {"normal": 0, "pms": 0, "five_mhz": 0, "emg": 0, "wx": 3},
}
FTX_IMAGE = {
    "format": "ftx1_image", "radio": "FTX-1", "layout": "new", "file_size": 129011,
    "slots_used": {"normal": 2, "pms": 4, "five_mhz": 2, "emg": 1, "wx": 2}, "home_count": 5,
}
FTX_ADMS = {
    "format": "ftx1_adms", "radio": "FTX-1", "layout": "new", "model_code": "AH084M", "file_size": 136969,
    "image_offset": 541, "image_length": 129011,
    "slots_used": {"normal": 2, "pms": 4, "five_mhz": 2, "emg": 1, "wx": 2}, "home_count": 5, "comments_non_empty": 0,
}
ALL_INFO = (SD_MEMLIST, SD_MENU, FT_IMAGE, FT_WIRE, FT_RT, FTX_RT, FTX_IMAGE, FTX_ADMS)


def changed(doc, path, value=None, remove=False):
    out = json.loads(json.dumps(doc))
    node = out
    for part in path[:-1]:
        node = node[part]
    if remove:
        del node[path[-1]]
    else:
        node[path[-1]] = value
    return out


def test_info_accepts_a_synthetic_document_of_every_format():
    for doc in ALL_INFO:
        assert errors_of("info", doc["format"], doc) == [], doc["format"]
        assert errors_of("info", None, doc) == [], doc["format"]


@pytest.mark.parametrize(
    "doc, path, bad",
    [
        (SD_MEMLIST, ("banner", "name"), 7),
        (SD_MEMLIST, ("banner", "version"), "80"),
        (SD_MEMLIST, ("body", "type"), 0.5),
        (SD_MEMLIST, ("body", "type"), "0"),
        (SD_MEMLIST, ("body", "version"), "80"),
        (SD_MEMLIST, ("used_bits_without_record", ), "0"),
        (SD_MEMLIST, ("used_bits_without_record", ), -1),
        (FT_IMAGE, ("model_code", ), 7),
        (FT_IMAGE, ("home_used", ), "false"),
        (FT_WIRE, ("model_code", ), None),
        (FT_RT, ("image_state", ), 1),
        (FT_RT, ("pmg_count", ), "3"),
        (FT_RT, ("pmg_count", ), -1),
    ],
)
def test_info_refuses_a_wrong_type_for_every_tightened_key(doc, path, bad):
    assert errors_of("info", doc["format"], changed(doc, path, bad)), "%s %s accepted %r" % (doc["format"], path, bad)


@pytest.mark.parametrize(
    "doc, key",
    [
        (FTX_IMAGE, "slots_used"), (FTX_ADMS, "slots_used"), (FTX_RT, "slots_used"), (FTX_RT, "image_slots_used"),
        (SD_MEMLIST, "slots_used"), (FT_IMAGE, "slots_used"), (FT_RT, "slots_used"),
    ],
)
def test_info_refuses_an_unknown_slot_category_and_a_bad_count(doc, key):
    errors = errors_of("info", doc["format"], changed(doc, (key, "bogus"), 1))
    assert any("'bogus'" in e.message for e in errors), describe(errors)
    first = next(iter(doc[key]))
    for bad in (-1, "1", 1.5):
        assert errors_of("info", doc["format"], changed(doc, (key, first), bad)), bad


def test_info_of_a_microsd_file_has_the_keys_of_its_kind_only():
    sd = "ftx1_sd"
    for key, value in (("items_shown", 1), ("items_raw", 1), ("tail_zero", True)):
        assert errors_of("info", sd, changed(SD_MEMLIST, (key,), value)), "%s on a MEM LIST file" % key
    for key, value in (("slots_used", {"normal": 1, "pms": 0}), ("used_bits_without_record", 0), ("pad_zero", True)):
        assert errors_of("info", sd, changed(SD_MENU, (key,), value)), "%s on a MENU file" % key
    for key in ("slots_used", "used_bits_without_record", "pad_zero"):
        assert errors_of("info", sd, changed(SD_MEMLIST, (key,), remove=True)), key
    for key in ("items_shown", "items_raw", "tail_zero"):
        assert errors_of("info", sd, changed(SD_MENU, (key,), remove=True)), key
    for kind in ("other", "MemList", "Menu", "", None):
        for doc in (SD_MEMLIST, SD_MENU):
            assert errors_of("info", sd, changed(doc, ("kind",), kind)), kind
    assert errors_of("info", sd, changed(SD_MENU, ("kind",), remove=True))


# ---------------------------------------------------------------- convert (unit tier)

CONVERT_DOC = '{"radio":"FTX-1","channels":[{"slot":0,"name":"abc","freq_hz":145600000,"mode":"FM","rpt":"-"}]}'


def test_convert_accepts_both_shapes_and_refuses_damaged_ones():
    plain = {"output": "out.json", "notes": ["a note"]}
    built = {"output": "out.bin", "bytes": 6356, "errors": 0, "warnings": 1, "notes": ["n"]}
    assert errors_of("convert", None, plain) == []
    assert errors_of("convert", "convert_result", plain) == []
    assert errors_of("convert", None, {"output": "o", "notes": []}) == []
    assert errors_of("convert", None, built) == []
    assert errors_of("convert", None, dict(built, check_failed="why")) == []
    assert errors_of("build_result", "build_result_cli", built) == []
    for bad in (
        {"notes": []},
        {"output": 7, "notes": []},
        {"output": "o", "notes": "text"},
        {"output": "o", "notes": [1]},
        {"output": "o"},
        {"output": "o", "notes": [], "surprise_key": 1},
        dict(built, surprise_key=1),
        dict(built, bytes="6356"),
        [],
    ):
        assert errors_of("convert", None, bad), bad
    errors = errors_of("convert", "convert_result", {"notes": []})
    assert any("'output' is a required property" in e.message for e in errors), describe(errors)
    errors = errors_of("convert", "convert_result", dict(plain, surprise_key=1))
    assert any("'surprise_key'" in e.message for e in errors), describe(errors)


def convert_run(binary, args):
    done = subprocess.run(
        [str(binary), "--json", "convert"] + [str(a) for a in args],
        cwd=str(ROOT), stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, encoding="utf-8", errors="replace",
    )
    assert done.returncode == 0, "jayt convert %s: exit %d: %s" % (args, done.returncode, done.stderr[-500:])
    return json.loads(done.stdout.strip())


def test_a_real_convert_result_validates_in_both_forms(jayt_binary, work_root):
    doc = work_root / "convert-in.json"
    doc.write_text(CONVERT_DOC, encoding="utf-8")
    out = work_root / "convert-out"
    plain = convert_run(jayt_binary, [doc, "--to-radio", "FT-3185", "-o", out])
    assert errors_of("convert", None, plain) == [] and errors_of("convert", "convert_result", plain) == []
    assert errors_of("build_result", "build_result_cli", plain)  # the document form is the other branch
    built = convert_run(jayt_binary, [doc, "--to-radio", "FT-3185", "--to", "ft3185_image", "--region", "USA", "-o", out])
    assert errors_of("convert", None, built) == [] and errors_of("build_result", "build_result_cli", built) == []
    assert errors_of("convert", "convert_result", built)


def test_unit_cli_outputs_validate(unit_cli_outputs):
    for source in ("cli:zero.bin", "cli:wire.bin"):
        commands = {o.command.split(" ")[0] for o in unit_cli_outputs if o.source == source}
        assert {"detect", "check", "info", "diff", "dump"} <= commands, "%s: %s" % (source, sorted(commands))
    assert any(o.source == "cli:wire.bin" and o.command == "import" for o in unit_cli_outputs)
    for out in unit_cli_outputs:
        assert_valid(out)


def test_unit_binding_outputs_validate(unit_binding_outputs):
    commands = {(o.source, o.command) for o in unit_binding_outputs}
    for source in ("binding:zero", "binding:ft3185_wire"):
        for command in ("detect", "check", "info", "diff"):
            assert (source, command) in commands, "no %s output from %s" % (command, source)
    assert ("binding:ft3185_wire", "build") in commands
    for out in unit_binding_outputs:
        assert_valid(out)


def test_unit_outputs_without_a_required_key_are_refused(unit_cli_outputs, unit_binding_outputs):
    checked = set()
    for out in unit_cli_outputs + unit_binding_outputs:
        assert_valid(out)
        assert_refused_without_key(out)
        checked.add(out.definition or out.negative_definition())
    assert {"detected_cli", "check_report_cli", "diff_report_cli", "region_dump", "detected", "check_report", "diff_report", "build_result"} <= checked


def test_unit_outputs_with_an_extra_key_are_refused(unit_cli_outputs, unit_binding_outputs):
    for out in unit_cli_outputs + unit_binding_outputs:
        assert_valid(out)
        assert_refused_with_extra_key(out)


def test_the_failure_cases_name_schema_and_key_and_cannot_pass_on_a_broken_registry(unit_cli_outputs):
    detected = next(o for o in unit_cli_outputs if o.definition == "detected_cli")
    assert_valid(detected)
    # the CLI shape needs `file`; the binding shape refuses it as an extra key
    without_file = {k: v for k, v in detected.document.items() if k != "file"}
    errors = errors_of("detect", "detected_cli", without_file)
    assert any("'file' is a required property" in e.message for e in errors), describe(errors)
    errors = errors_of("detect", "detected", detected.document)
    assert any("'file'" in e.message and "unexpected" in e.message for e in errors), describe(errors)
    # a ref that does not resolve must raise, not validate everything
    broken = Draft202012Validator({"$ref": SCHEMA_ID_PREFIX + "detect.schema.json#/$defs/missing"}, registry=REGISTRY)
    with pytest.raises(Exception):
        list(broken.iter_errors({}))
    # the decoded form is an object or a list
    assert errors_of("dump", "region_decoded", [{"a": 1}]) == []
    assert errors_of("dump", "region_decoded", {"a": 1}) == []
    assert errors_of("dump", "region_decoded", "text") != []


# ---------------------------------------------------------------- integration tier


def test_the_fixture_listing_is_not_empty():
    assert FIXTURES, "conformance/files lists no fixture"


@pytest.mark.integration
@pytest.mark.parametrize("path", FIXTURES, ids=lambda p: p.name)
def test_cli_outputs_of_every_fixture_validate(path, jayt_binary, work_root):
    outs = cli_outputs(jayt_binary, path, work_root, country=country_of(path), with_import=True)
    assert {"detect", "check", "info", "diff", "import"} <= {o.command for o in outs}
    for out in outs:
        assert_valid(out)
    for out in outs:
        if out.command in ("detect", "import"):
            assert_refused_without_key(out)


@pytest.mark.integration
@pytest.mark.parametrize("path", FIXTURES, ids=lambda p: p.name)
def test_binding_outputs_of_every_fixture_validate(path, corpus_binding_outputs):
    produced = corpus_binding_outputs[path.name]
    outs = binding_list("binding:" + path.name, produced)
    assert {"detect", "check", "info", "diff", "dump_hex", "build"} <= {o.command for o in outs}
    for out in outs:
        assert_valid(out)
    for out in outs:
        if out.command in ("detect", "check", "info"):
            assert_refused_without_key(out)
            assert_refused_with_extra_key(out)


@pytest.mark.integration
def test_every_conversion_of_the_corpus_validates_against_the_convert_schema(jayt_binary, work_root):
    """The conversions the corpus and the CLI tests drive: a conformance document of each radio to the other (document
    form) and a document to the three FT-3185 file formats (`--to` form)."""
    out = work_root / "corpus-converted"
    seen = 0
    for stem, to_radio in (("synthetic_ft3185_image_basic", "FTX-1"), ("synthetic_ftx1_image_basic", "FT-3185")):
        doc = CONFORMANCE_FILES / (stem + ".json")
        result = convert_run(jayt_binary, [doc, "--to-radio", to_radio, "-o", out])
        assert errors_of("convert", None, result) == [], stem
        assert errors_of("convert", "convert_result", result) == [], stem
        seen += 1
    doc = work_root / "corpus-convert-in.json"
    doc.write_text(CONVERT_DOC, encoding="utf-8")
    for to in ("ft3185_image", "ft3185_wire", "ft3185_rt"):
        result = convert_run(jayt_binary, [doc, "--to-radio", "FT-3185", "--to", to, "--region", "Europe", "-o", out])
        assert errors_of("convert", None, result) == [], to
        assert errors_of("build_result", "build_result_cli", result) == [], to
        seen += 1
    assert seen == 5
