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
import itertools
import json
import os
import pathlib
import queue
import shutil
import subprocess
import sys
import tempfile
import threading
import time

import pytest
from jsonschema import Draft202012Validator
from referencing import Registry, Resource
from referencing.jsonschema import DRAFT202012

ROOT = pathlib.Path(__file__).resolve().parents[2]
SCHEMA_DIR = ROOT / "spec" / "schema"
CONFORMANCE_FILES = ROOT / "conformance" / "files"
SCHEMA_ID_PREFIX = "https://jayt.invalid/spec/schema/"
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


def _try_lock(fd):
    """One non-blocking attempt at an operating-system lock on the open file; True when taken."""
    try:
        if os.name == "nt":
            import msvcrt

            os.lseek(fd, 0, os.SEEK_SET)
            msvcrt.locking(fd, msvcrt.LK_NBLCK, 1)
        else:
            import fcntl

            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        return True
    except OSError:
        return False


@contextlib.contextmanager
def build_lock(name, timeout=3600.0):
    """A cross-process lock: an operating-system lock on an open file in the temporary directory.

    The system drops the lock when the holding process ends, also when it is killed, so a leftover file blocks nothing.
    The file is never deleted: deleting it while another process waits could let two processes lock two files.
    """
    tag = hashlib.sha256(str(ROOT).encode("utf-8")).hexdigest()[:12]
    path = pathlib.Path(tempfile.gettempdir()) / ("jayt-output-schemas-%s-%s.lock" % (tag, name))
    fd = os.open(str(path), os.O_CREAT | os.O_RDWR)
    try:
        deadline = time.monotonic() + timeout
        announced = False
        while not _try_lock(fd):
            if not announced:
                print("waiting for the build lock %s" % path, file=sys.stderr, flush=True)
                announced = True
            if time.monotonic() > deadline:
                raise TimeoutError("waiting for the build lock %s" % path)
            time.sleep(0.1)
        yield
    finally:
        os.close(fd)  # closing the descriptor releases the lock


_LOCK_CHILD = """
import importlib.util, pathlib, sys, time
spec = importlib.util.spec_from_file_location("lock_under_test", sys.argv[1])
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)
name, mode, marker = sys.argv[2], sys.argv[3], pathlib.Path(sys.argv[4])
with mod.build_lock(name):
    if mode == "hold":
        marker.write_text("held", encoding="utf-8")
        time.sleep(120)
    else:
        marker.write_text("start", encoding="utf-8")
        time.sleep(2)
        marker.write_text("end", encoding="utf-8")
"""


def _lock_name(request):
    return "unit-%s-%d" % (request.node.name.replace("_", "-")[:40], os.getpid())


def _start_lock_child(name, mode, marker):
    return subprocess.Popen(
        [sys.executable, "-c", _LOCK_CHILD, str(pathlib.Path(__file__).resolve()), name, mode, str(marker)],
        cwd=str(ROOT),
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )


def _wait_for_marker(marker, text, limit=60.0):
    deadline = time.monotonic() + limit
    while time.monotonic() < deadline:
        try:
            if marker.read_text(encoding="utf-8") == text:
                return
        except OSError:
            pass
        time.sleep(0.05)
    raise AssertionError("marker %s never read %r" % (marker, text))


def test_build_lock_is_free_after_its_holder_is_killed(request, tmp_path):
    name = _lock_name(request)
    marker = tmp_path / "marker"
    child = _start_lock_child(name, "hold", marker)
    try:
        _wait_for_marker(marker, "held")
        child.kill()
        child.wait(timeout=30)
    finally:
        if child.poll() is None:
            child.kill()
            child.wait(timeout=30)
    began = time.monotonic()
    with build_lock(name, timeout=5.0):
        pass
    assert time.monotonic() - began < 5.0


def test_build_lock_ignores_a_leftover_file_without_a_holder(request, capsys):
    name = _lock_name(request)
    with build_lock(name, timeout=5.0):
        pass
    assert capsys.readouterr().err == ""
    began = time.monotonic()
    with build_lock(name, timeout=5.0):  # the file is still there; nobody holds it
        pass
    assert time.monotonic() - began < 1.0
    assert capsys.readouterr().err == ""


def test_build_lock_serialises_two_holders_and_prints_one_wait_line(request, tmp_path, capsys):
    name = _lock_name(request)
    marker = tmp_path / "marker"
    child = _start_lock_child(name, "timed", marker)
    try:
        _wait_for_marker(marker, "start")
        with build_lock(name, timeout=60.0):
            assert marker.read_text(encoding="utf-8") == "end"
        child.wait(timeout=30)
    finally:
        if child.poll() is None:
            child.kill()
            child.wait(timeout=30)
    lines = [line for line in capsys.readouterr().err.splitlines() if line.strip()]
    assert len(lines) == 1 and "lock" in lines[0] and name in lines[0]


def test_build_lock_times_out_while_another_process_holds_it(request, tmp_path):
    name = _lock_name(request)
    marker = tmp_path / "marker"
    child = _start_lock_child(name, "hold", marker)
    try:
        _wait_for_marker(marker, "held")
        began = time.monotonic()
        with pytest.raises(TimeoutError) as info:
            with build_lock(name, timeout=1.0):
                pytest.fail("the lock was taken while another process held it")
        assert time.monotonic() - began < 10.0
        assert "jayt-output-schemas-" in str(info.value) and name in str(info.value)
    finally:
        child.kill()
        child.wait(timeout=30)
    with build_lock(name, timeout=5.0):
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


def jsonable(value):
    """The bytes of an action record as lists of integers (JSON has no bytes type)."""
    if isinstance(value, (bytes, bytearray)):
        return list(value)
    if isinstance(value, dict):
        return {k: jsonable(v) for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        return [jsonable(v) for v in value]
    return value


class SimPort:
    """A scripted fake port on a virtual clock: nothing here opens a serial port. Steps: ("host", bytes) the machine must
    send next, ("host_lost", bytes) a send that fails, ("radio", bytes) the radio answers, ("gone",) the radio goes."""

    def __init__(self, script):
        self.script, self.pos, self.now, self.timeout, self.carry, self.gone = list(script), 0, 0.0, None, b"", False

    def step(self):
        return self.script[self.pos] if self.pos < len(self.script) else None

    def write(self, data):
        step = self.step()
        if self.gone or step is None or step[0] not in ("host", "host_lost") or step[1] != bytes(data):
            raise OSError("unexpected write")
        self.pos += 1
        if step[0] == "host_lost":
            self.gone = True
            raise OSError("the radio had gone")

    def read(self, size):
        if self.gone:
            raise OSError("the radio had gone")
        if not self.carry:
            step = self.step()
            if step is not None and step[0] == "radio":
                self.carry, self.pos = step[1], self.pos + 1
            elif step is not None and step[0] == "gone":
                self.pos, self.gone = self.pos + 1, True
                raise OSError("the radio had gone")
            else:
                self.now += self.timeout or 0.0
                return b""
        out, self.carry = self.carry[:size], self.carry[size:]
        return out


def drive(machine, script):
    """Run a machine over a SimPort to its end; returns every action it produced, in order."""
    from collections import deque

    trace = []

    def call(fn, *args):
        out = fn(*args)
        trace.extend(out)
        return out

    port = SimPort(script)
    queue = deque(call(machine.start))
    deadline, since = None, port.now
    for _ in range(100000):
        while queue:
            action = queue.popleft()
            kind = action["type"]
            if kind == "send":
                try:
                    port.write(action["frame"])
                except OSError:
                    queue.clear()
                    deadline = None
                    queue.extend(call(machine.disconnected))
            elif kind == "wait":
                since = port.now
                deadline = since + action["seconds"]
            elif kind == "save_backup":
                queue.extend(call(machine.backup_saved))
            elif kind in ("done", "failed"):
                return trace
        if deadline is None:
            return trace
        limit, deadline = deadline, None
        if port.now >= limit:
            queue.extend(call(machine.tick, max(port.now - since, 0.0)))
            continue
        port.timeout = limit - port.now
        try:
            data = port.read(8192)
        except OSError:
            queue.clear()
            queue.extend(call(machine.disconnected))
            continue
        if data:
            queue.extend(call(machine.feed, data))
        else:
            deadline = limit
    return trace


def run_deaf(machine):
    """A machine that has no radio: every wait runs out."""
    actions = machine.start()
    for _ in range(1000):
        if actions and actions[-1]["type"] in ("done", "failed"):
            break
        waits = [a for a in actions if a["type"] == "wait"]
        actions = actions + machine.tick(waits[-1]["seconds"] if waits else 1.0)
    return actions


def of_machines_unit():
    """Made-up inputs only: all-zero images, no transport (a machine without a radio waits and times out)."""
    return {
        "Ftx1Identify": jsonable(run_deaf(jayt.Ftx1Identify())),
        "Ftx1Read": jsonable(run_deaf(jayt.Ftx1Read())),
        "Ft3185Read": jsonable(run_deaf(jayt.Ft3185Read())),
        "Ftx1Write": jsonable(run_deaf(jayt.Ftx1Write(bytes(129011)))),
        "Ft3185Write": jsonable(run_deaf(jayt.Ft3185Write(bytes(6356)))),
    }


def of_transcript(entry):
    """Replay one recorded exchange of conformance/protocol over a SimPort (simulated transport only)."""
    sys.path.insert(0, entry["tools"])
    import protocol_fixtures as pf

    conformance = pathlib.Path(entry["conformance"])
    doc = json.loads(pathlib.Path(entry["path"]).read_text(encoding="utf-8"))
    images = pf.load_images(doc["images"], conformance)
    events = pf.decode_events(doc["events"], images)
    script = []
    for ev in events:
        if ev["dir"] == "h2r":
            script.append(("host_lost" if ev.get("lost") else "host", ev["data"]))
        elif ev.get("event") == "disconnect":
            script.append(("gone",))
        else:
            script.append(("radio", ev["data"]))
    args = doc["host"]["args"]

    def image(ref):
        return images[ref["$image"]] if ref is not None else None

    if doc["host"]["call"] == "read":
        if doc["radio"] == "ft3185":
            machine, name = jayt.Ft3185Read(), "Ft3185Read"
        else:
            machine, name = jayt.Ftx1Read(
                baud=args.get("baud"), plan=args.get("plan", "rt"), ex_keys=args.get("ex_keys"), opt_ins=doc["opt_ins"],
                cat=bool(args.get("cat")), p105=bool(args.get("p105")),
            ), "Ftx1Read"
    elif doc["radio"] == "ft3185":
        machine = jayt.Ft3185Write(image(args["target"]), live=bool(args.get("live")), backup=image(args.get("backup")))
        name = "Ft3185Write"
    else:
        keys, powered = [], False
        for ev in events:
            if ev["dir"] != "h2r" or "data" not in ev:
                continue
            if ev["data"].startswith(b"A0W"):
                keys.append(ev["data"][3])
            elif ev["label"] == "PS9":
                powered = True
            elif powered and ev["data"].startswith(b"A0R"):
                keys.append(ev["data"][3])
        machine = jayt.Ftx1Write(
            image(args["target"]), live=bool(args.get("live")), backup_dir_given="backup_dir" in args,
            all_blocks=bool(args.get("force")), opt_ins=doc["opt_ins"], ex_target=args.get("ex_target"),
            cat_target=args.get("cat_target"), backup_ve0=args.get("backup_ve0"), restart_limit=args.get("restart_limit"),
            keys=keys,
        )
        name = "Ftx1Write"
    return {"machine": name, "path": doc["path"], "actions": jsonable(drive(machine, script))}


results = {}
for entry in json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")):
    if entry["kind"] == "machines_unit":
        results[entry["name"]] = of_machines_unit()
    elif entry["kind"] == "transcript":
        results[entry["name"]] = of_transcript(entry)
    elif entry["kind"] == "ft3185_wire":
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


# ================================================================ MCP tool results and machine results
#
# mcp_results.schema.json: one definition per tool of `jayt mcp` (and `error_result`); machine_results.schema.json: the
# action lists of the machines of the Python binding. The server is the built binary spoken to over stdio with JSON-RPC.

MCP_SCHEMA = "mcp_results"
MACHINE_SCHEMA = "machine_results"
NEW_OUTPUT_SCHEMAS = (MCP_SCHEMA, MACHINE_SCHEMA)
MCP_TIMEOUT = 120.0
READ_TOOLS = (
    "file_detect", "file_check", "file_info", "file_export", "file_import", "file_diff", "file_dump",
    "channels_get", "channels_set", "channels_delete", "settings_get", "settings_set", "convert",
    "dict_lookup", "dict_search", "cat_describe", "tones", "spec_version",
    "radio_list_ports", "radio_identify", "radio_read", "radio_get_setting", "radio_get_channel",
)
WRITE_TOOLS = ("radio_write_plan", "radio_write", "radio_set_setting")
CONFORMANCE_PROTOCOL = ROOT / "conformance" / "protocol"
TRANSCRIPTS = sorted(CONFORMANCE_PROTOCOL.glob("*.transcript.json")) if CONFORMANCE_PROTOCOL.is_dir() else []
_COUNTER = itertools.count()


class McpClient:
    """`jayt mcp` over stdio: newline-delimited JSON-RPC, every wait bounded by a timeout so a hang fails the test."""

    def __init__(self, binary, extra=()):
        self.proc = subprocess.Popen(
            [str(binary), "mcp"] + [str(a) for a in extra], cwd=str(ROOT), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.PIPE, text=True, encoding="utf-8", errors="replace", bufsize=1,
        )
        self.lines = queue.Queue()
        self.stderr = []
        self.next_id = 1
        threading.Thread(target=self._pump_out, daemon=True).start()
        threading.Thread(target=self._pump_err, daemon=True).start()
        started = self.request(
            "initialize", {"protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": {"name": "output-schemas", "version": "0"}}
        )
        assert "result" in started, "initialize failed: %s" % started
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def _pump_out(self):
        for line in self.proc.stdout:
            self.lines.put(line)
        self.lines.put(None)

    def _pump_err(self):
        for line in self.proc.stderr:
            self.stderr.append(line)

    def send(self, message):
        self.proc.stdin.write(json.dumps(message) + "\n")
        self.proc.stdin.flush()

    def request(self, method, params=None):
        mid = self.next_id
        self.next_id += 1
        self.send({"jsonrpc": "2.0", "id": mid, "method": method, "params": params or {}})
        deadline = time.monotonic() + MCP_TIMEOUT
        while True:
            try:
                line = self.lines.get(timeout=max(deadline - time.monotonic(), 0.01))
            except queue.Empty:
                raise AssertionError("jayt mcp: no answer to %s within %ss" % (method, MCP_TIMEOUT))
            assert line is not None, "jayt mcp closed stdout (stderr: %s)" % "".join(self.stderr)[-500:]
            message = json.loads(line)
            if message.get("id") == mid and "method" not in message:
                return message

    def tools(self):
        return [t["name"] for t in self.request("tools/list")["result"]["tools"]]

    def call(self, name, **arguments):
        return self.request("tools/call", {"name": name, "arguments": arguments})

    def close(self):
        try:
            self.proc.stdin.close()
        except OSError:
            pass
        try:
            self.proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait(timeout=10)

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()


def mcp_errors(definition, document):
    return errors_of(MCP_SCHEMA, definition, document)


def mcp_ok(client, tool, **arguments):
    """Call a tool that must succeed; the text payload must satisfy the definition named like the tool."""
    resp = client.call(tool, **arguments)
    assert "result" in resp, "%s: %s" % (tool, resp)
    result = resp["result"]
    assert not result.get("isError"), "%s failed: %s" % (tool, result)
    doc = json.loads(result["content"][0]["text"])
    errors = mcp_errors(tool, doc)
    assert not errors, "%s rejected by mcp_results.schema.json#%s: %s" % (tool, tool, describe(errors))
    return doc


def mcp_try(client, tool, **arguments):
    """Call a tool that may refuse: a success is validated against its definition, a refusal against `error_result`."""
    resp = client.call(tool, **arguments)
    assert "result" in resp, "%s: %s" % (tool, resp)
    result = resp["result"]
    if result.get("isError"):
        errors = mcp_errors("error_result", result)
        assert not errors, "%s: error result rejected: %s" % (tool, describe(errors))
        return None
    doc = json.loads(result["content"][0]["text"])
    errors = mcp_errors(tool, doc)
    assert not errors, "%s rejected by mcp_results.schema.json#%s: %s" % (tool, tool, describe(errors))
    return doc


def mcp_error(client, tool, **arguments):
    resp = client.call(tool, **arguments)
    assert "result" in resp, "%s: %s" % (tool, resp)
    result = resp["result"]
    assert result.get("isError") is True, "%s did not fail: %s" % (tool, result)
    errors = mcp_errors("error_result", result)
    assert not errors, "error result rejected: %s" % describe(errors)
    return result


def fresh(work_dir, name):
    """A path in the work directory that does not exist yet (the tools refuse to overwrite)."""
    return str(work_dir / ("mcp-%d-%s" % (next(_COUNTER), name)))


@pytest.fixture(scope="session")
def mcp_read(jayt_binary):
    with McpClient(jayt_binary) as client:
        yield client


@pytest.fixture(scope="session")
def mcp_write(jayt_binary, tmp_path_factory):
    backup = tmp_path_factory.mktemp("jayt-mcp-backup")
    with McpClient(jayt_binary, ["--allow-write", "--backup-dir", backup]) as client:
        yield client


def first_dump(client, detected, **extra):
    for key in region_candidates(detected)[:60]:
        resp = client.call("file_dump", region=key, **extra)
        if "result" in resp and not resp["result"].get("isError"):
            doc = json.loads(resp["result"]["content"][0]["text"])
            errors = mcp_errors("file_dump", doc)
            assert not errors, "file_dump %s rejected: %s" % (key, describe(errors))
            return doc
    return None


# ---------------------------------------------------------------- synthetic documents (made up) for the failure cases

SHA = "0" * 64
PLAN = {
    "command": "write", "radio": "ftx1", "status": "dry_run", "reason": None, "details": {}, "frames": 0, "capture": None,
    "target_format": "ftx1_image", "target_bytes": 4, "target_sha256": SHA, "ranges": ["0x1000-0x1fff"],
    "gate": "every planned frame is admitted by the write set", "note": "made up", "dry_run": "nothing was sent",
    "plan_token": "token-0", "token_valid_seconds": 600, "file": "a.bin", "file_sha256": SHA, "port": "PORT0",
    "bound_to": {"port": "PORT0", "radio": "ftx1", "file_sha256": SHA, "all_blocks": False, "ex": {}, "cat": [], "opt_ins": []},
    "live_writes": "made up",
}
EDIT = {"output": "o.bin", "bytes": 10, "errors": 0, "warnings": 0, "notes": []}
CTCSS = {"enum": "ftx1.ctcss", "radios": ["FTX-1"], "values": ["67.0"]}
MCP_SAMPLES = {
    "error_result": {"content": [{"type": "text", "text": "missing argument `path`"}], "isError": True},
    "file_check": {"format": "ftx1_image", "findings": [], "notes": [], "file": "a.bin", "ok": True},
    "file_export": {"output": "out.json", "bytes": 10},
    "file_import": {"output": "out.bin", "bytes": 4, "errors": 0, "warnings": 0, "notes": [], "stderr": "made up"},
    "channels_get": {"radio": "FTX-1", "list": "channels", "count": 1, "entries": [{"slot": 1}]},
    "channels_set": dict(EDIT, list="channels", slot=1, created=False, changed=["name"]),
    "channels_delete": dict(EDIT, list="channels", removed=1, slots=[1]),
    "settings_get": {"radio": "FT-3185", "setting": "apo", "value": "off"},
    "settings_set": dict(EDIT, setting="apo", old="off", new="1h"),
    "convert": {"output": "o.json", "notes": ["made up"]},
    "dict_lookup": {"count": 1, "entries": [{"dictionary": "menu_ftx1.json", "section": "items", "entry": {"id": "01-01-01"}}]},
    "dict_search": {"total": 1, "shown": 1, "hits": [{"dictionary": "x.json", "section": "items", "key": "apo", "name": "APO"}]},
    "cat_describe": {
        "radio": "ftx1", "code": "ID", "command": {"code": "ID"}, "read_path": {"admitted": True, "entry": "R1"},
        "write_path": {"admitted": False, "reason": "not in the write set"},
    },
    "tones": {"ctcss_hz": CTCSS, "dcs": CTCSS, "tone_modes": {"FTX-1": ["off"]}},
    "radio_list_ports": {"ports": [{
        "name": "PORT0", "class": "candidate", "offered": True, "reason": "made up", "radio": "ftx1", "radio_name": "FTX-1",
        "role": "CAT", "kind": "usb", "vid": "10c4", "pid": "ea70", "interface": 0, "manufacturer": None, "product": None,
        "radios": ["ftx1"],
    }]},
    "radio_identify": {
        "command": "identify", "radio": "ftx1", "status": "completed", "reason": None, "details": {"id": "0000"},
        "frames": 3, "capture": None, "display": "FTX-1 on PORT0",
    },
    "radio_read": {
        "command": "read", "radio": "ftx1", "status": "completed", "reason": None, "details": {}, "frames": 3, "capture": None,
        "image": {"path": "base64", "bytes": 4, "sha256": SHA, "container": "raw", "format": "ftx1_image", "layout": "usage"},
        "image_base64": "AAAAAA==",
    },
    "radio_get_setting": {
        "radio": "FTX-1", "setting": "s", "name": "N", "ex_key": "01-01-01", "answer": "+05", "value": 5, "read": "EX read",
    },
    "radio_get_channel": {"radio": "FTX-1", "list": "channels", "slot": 1, "entry": {"slot": 1}},
    "radio_write_plan": PLAN,
    "radio_write": {
        "command": "write", "radio": "ftx1", "status": "completed", "reason": None, "details": {}, "frames": 9, "capture": None,
        "target_format": "ftx1_image", "target_bytes": 4, "target_sha256": SHA, "ranges": [], "backup": None, "file": "a.bin",
        "file_sha256": SHA, "token": "used",
    },
    "radio_set_setting": dict(PLAN, setting={"ex_key": "01-01-01", "value": "+05"}),
}
# a plain `$ref` to the schema of the command: that schema's own failure cases cover it (the unit and integration tests above)
MCP_ALIASES = {"file_detect", "file_info", "file_diff", "file_dump", "spec_version"}
# definitions with no `required` of their own (a union): the key whose removal no branch accepts
MCP_REMOVE = {"file_export": "output", "convert": "output", "radio_identify": "display", "radio_get_setting": "read"}

SEND = {"type": "send", "frame": [73, 68, 59], "entry": "R1"}
WAIT = {"type": "wait", "seconds": 1.5}
BAUD = {"type": "set_baud", "baud": 38400}
BACKUP = {"type": "save_backup", "image": [0, 1], "ex": {}, "cat": {}, "identity": {"id": "0000"}}
PROGRESS = {"type": "progress", "phase": "read", "unit": "blocks", "done": 1, "total": 4}
DONE = {"type": "done", "status": "completed", "image": None, "details": {}}
FAILED = {"type": "failed", "status": "refused", "reason": "not_admitted", "gate": None, "message": "made up", "details": {}}
MACHINE_SAMPLES = {
    "action_send": SEND, "action_wait": WAIT, "action_set_baud": BAUD, "action_save_backup": BACKUP,
    "action_progress": PROGRESS, "action_done": DONE, "action_failed": FAILED, "action": SEND,
    "Ftx1Identify": [SEND, WAIT, DONE], "Ftx1Read": [SEND, PROGRESS, DONE], "Ft3185Read": [WAIT, FAILED],
    "Ftx1Write": [BACKUP, SEND, DONE], "Ft3185Write": [SEND, DONE],
}
# `Ftx1Read`, `Ft3185Read` and `Ft3185Write` are plain `$ref`s to `Ftx1Identify`: its cases cover them; `bytes` is a list of
# integers, so its two cases are an out-of-range and a non-integer element.
MACHINE_ALIASES = {"Ftx1Read", "Ft3185Read", "Ft3185Write"}


def case_documents(schema_name, definition, sample):
    """The two failure documents of a definition: a required key removed, an extra key added."""
    node = SCHEMAS[schema_name + ".schema.json"]["$defs"][definition]
    if isinstance(sample, list):  # a list of actions: damage its last element (`done` or `failed`, both have `details`)
        last = sample[-1]
        return sample[:-1] + [{k: v for k, v in last.items() if k != "details"}], sample[:-1] + [dict(last, surprise_key=1)]
    key = node["required"][-1] if "required" in node else dict(MCP_REMOVE, action="entry")[definition]
    assert key in sample, "%s: the sample has no key %s" % (definition, key)
    return {k: v for k, v in sample.items() if k != key}, dict(sample, surprise_key=1)


# ---------------------------------------------------------------- the schemas load and are closed


def open_objects(node, where=""):
    """Every subschema that lists `properties` but does not set additionalProperties to false."""
    found = []
    if isinstance(node, dict):
        if "properties" in node and node.get("additionalProperties") is not False:
            found.append(where)
        for k, v in node.items():
            found.extend(open_objects(v, where + "/" + k))
    elif isinstance(node, list):
        for i, v in enumerate(node):
            found.extend(open_objects(v, "%s[%d]" % (where, i)))
    return found


def test_the_mcp_and_machine_schemas_load_and_every_object_with_properties_is_closed():
    for stem in NEW_OUTPUT_SCHEMAS:
        validator_for(stem, None)
        assert SCHEMAS[stem + ".schema.json"]["$id"] == SCHEMA_ID_PREFIX + stem + ".schema.json"
        assert open_objects(SCHEMAS[stem + ".schema.json"]) == [], stem
    # the only open key set: `bound_to.ex` of radio_write_plan (keys are EX items); it has no `properties` list
    ex = SCHEMAS["mcp_results.schema.json"]["$defs"]["radio_write_plan"]["properties"]["bound_to"]["properties"]["ex"]
    assert "properties" not in ex and ex["additionalProperties"] == {"type": "string"}


def test_the_failure_cases_cover_every_definition_of_both_schemas():
    for stem, samples, aliases, extra in (
        (MCP_SCHEMA, MCP_SAMPLES, MCP_ALIASES, set()),
        (MACHINE_SCHEMA, MACHINE_SAMPLES, MACHINE_ALIASES, {"bytes"}),
    ):
        defs = SCHEMAS[stem + ".schema.json"]["$defs"]
        for name in aliases:
            assert set(defs[name]) <= {"$ref", "description"}, "%s#%s is not a plain alias" % (stem, name)
        tested = {n for n in defs if n not in aliases and n not in extra}
        assert tested == {n for n in samples if n not in aliases}, stem
        assert len(tested) + len(aliases) + len(extra) == len(defs), stem


@pytest.mark.parametrize("name", sorted(n for n in MCP_SAMPLES))
def test_mcp_definition_refuses_a_missing_required_key_and_an_extra_key(name):
    sample = MCP_SAMPLES[name]
    assert mcp_errors(name, sample) == [], describe(mcp_errors(name, sample))
    missing, extra = case_documents(MCP_SCHEMA, name, sample)
    assert mcp_errors(name, missing), "%s accepted a document without a required key" % name
    assert mcp_errors(name, extra), "%s accepted an extra key" % name


@pytest.mark.parametrize("name", sorted(MACHINE_SAMPLES))
def test_machine_definition_refuses_a_missing_required_key_and_an_extra_key(name):
    sample = MACHINE_SAMPLES[name]
    assert errors_of(MACHINE_SCHEMA, name, sample) == [], describe(errors_of(MACHINE_SCHEMA, name, sample))
    if name in MACHINE_ALIASES:
        return
    missing, extra = case_documents(MACHINE_SCHEMA, name, sample)
    assert errors_of(MACHINE_SCHEMA, name, missing), "%s accepted a document without a required key" % name
    assert errors_of(MACHINE_SCHEMA, name, extra), "%s accepted an extra key" % name


def test_the_bytes_definition_refuses_out_of_range_and_non_integer_elements():
    assert errors_of(MACHINE_SCHEMA, "bytes", [0, 255]) == []
    assert errors_of(MACHINE_SCHEMA, "bytes", [256])
    assert errors_of(MACHINE_SCHEMA, "bytes", ["x"])


# ---------------------------------------------------------------- unit tier: the server


def test_every_listed_tool_has_a_definition_and_every_tool_definition_a_tool(mcp_read, mcp_write):
    listed_read, listed_write = mcp_read.tools(), mcp_write.tools()
    assert sorted(listed_read) == sorted(READ_TOOLS), "the read-only server lists %s" % sorted(listed_read)
    assert not set(listed_read) & set(WRITE_TOOLS), "the read-only server lists write tools"
    assert sorted(listed_write) == sorted(READ_TOOLS + WRITE_TOOLS)
    defs = set(SCHEMAS["mcp_results.schema.json"]["$defs"]) - {"error_result"}
    assert set(listed_write) - defs == set(), "tools without a definition: %s" % sorted(set(listed_write) - defs)
    assert defs - set(listed_write) == set(), "definitions without a tool: %s" % sorted(defs - set(listed_write))


def test_unit_mcp_file_tools_validate(mcp_read, zero_image, work_root):
    path = str(zero_image)
    detected = mcp_ok(mcp_read, "file_detect", path=path)
    mcp_ok(mcp_read, "file_check", path=path)
    mcp_ok(mcp_read, "file_info", path=path)
    mcp_ok(mcp_read, "file_diff", old=path, new=path)
    assert first_dump(mcp_read, detected, path=path) is not None, "no region of the zero image could be dumped"
    first_dump(mcp_read, detected, path=path, decoded=True)
    written = mcp_ok(mcp_read, "file_export", path=path, output=fresh(work_root, "zero.json"), lossless=True)
    assert set(written) == {"output", "bytes"}


def test_unit_mcp_lookup_tools_validate(mcp_read):
    mcp_ok(mcp_read, "dict_lookup", key="ID")
    mcp_ok(mcp_read, "dict_search", query="ctcss tone", limit=3)
    described = mcp_ok(mcp_read, "cat_describe", command="ID;")
    assert "read_path" in described and "write_path" in described
    assert "tone_modes" in mcp_ok(mcp_read, "tones")
    mcp_ok(mcp_read, "tones", radio="FT-3185")
    mcp_ok(mcp_read, "spec_version")


def test_unit_mcp_radio_read_group_validates_without_opening_a_port(mcp_read):
    mcp_ok(mcp_read, "radio_list_ports")  # lists the ports of this computer, opens none
    refused = mcp_error(mcp_read, "radio_read")  # no `port`: refused before anything runs
    assert "port" in refused["content"][0]["text"]


def test_unit_mcp_error_shape(mcp_read, work_root):
    result = mcp_error(mcp_read, "file_detect", path=str(work_root / "no-such-file.bin"))
    assert result["content"][0]["text"].strip()
    mcp_error(mcp_read, "file_detect")  # a missing argument
    mcp_error(mcp_read, "file_detect", path="x", surprise=1)  # an unknown argument


def test_unit_mcp_write_tier_is_listed_and_refuses_before_any_transport(mcp_read, mcp_write):
    assert set(WRITE_TOOLS) <= set(mcp_write.tools())
    assert "unknown plan token" in mcp_error(mcp_write, "radio_write", token="not-a-token")["content"][0]["text"]
    mcp_error(mcp_write, "radio_write_plan")  # no port, no file
    mcp_error(mcp_write, "radio_set_setting")
    # the read-only server has no such tool: a protocol error, not a tool result
    assert "error" in mcp_read.call("radio_write", token="x")


# ---------------------------------------------------------------- integration tier: every file tool on every fixture


def scalar_leaf(value, prefix=""):
    """The dotted path and value of the first scalar below a settings value."""
    if isinstance(value, dict):
        for k, v in value.items():
            found = scalar_leaf(v, prefix + ("." if prefix else "") + k)
            if found:
                return found
    elif isinstance(value, (str, int, float)) and not isinstance(value, bool) and prefix:
        return prefix, value
    return None


@pytest.mark.integration
@pytest.mark.parametrize("path", FIXTURES, ids=lambda p: p.name)
def test_mcp_file_tools_of_every_fixture_validate(path, mcp_read, work_root):
    p, country = str(path), country_of(path)
    with_country = {"country": country} if country else {}
    detected = mcp_ok(mcp_read, "file_detect", path=p)
    mcp_ok(mcp_read, "file_check", path=p)
    mcp_ok(mcp_read, "file_info", path=p)
    mcp_ok(mcp_read, "file_diff", old=p, new=p)
    assert first_dump(mcp_read, detected, path=p) is not None
    first_dump(mcp_read, detected, path=p, decoded=True)
    mcp_ok(mcp_read, "file_export", path=p, **with_country)
    mcp_try(mcp_read, "file_export", path=p, format="yaml", **with_country)
    lossless = fresh(work_root, path.name + ".lossless.json")
    mcp_ok(mcp_read, "file_export", path=p, output=lossless, lossless=True, **with_country)
    # some fixtures carry unknown bits and out-of-range values on purpose; the build check would refuse them
    mcp_ok(
        mcp_read, "file_import", document=lossless, output=fresh(work_root, "out-" + path.name), template=p,
        ignore_check_errors=True, **with_country,
    )

    channels = mcp_try(mcp_read, "channels_get", path=p)
    slot = channels["entries"][0].get("slot") if channels and channels["entries"] else None
    if slot is not None:
        mcp_try(mcp_read, "channels_set", path=p, output=fresh(work_root, "set-" + path.name), slot=slot, fields={})
        mcp_try(mcp_read, "channels_delete", path=p, output=fresh(work_root, "del-" + path.name), slots=[slot])
    settings = mcp_try(mcp_read, "settings_get", path=p)
    leaf = scalar_leaf(settings["value"]) if settings else None
    if leaf:
        mcp_try(mcp_read, "settings_get", path=p, setting=leaf[0])
        mcp_try(mcp_read, "settings_set", path=p, output=fresh(work_root, "setting-" + path.name), setting=leaf[0], value=leaf[1])

    plain = fresh(work_root, path.name + ".plain.json")
    if mcp_try(mcp_read, "file_export", path=p, output=plain, **with_country):
        other = "FT-3185" if detected["radio"] == "FTX-1" else "FTX-1"
        mcp_try(mcp_read, "convert", document=plain, to_radio=other, output=fresh(work_root, "conv-" + path.name))


# ---------------------------------------------------------------- machine results


@pytest.fixture(scope="session")
def unit_machine_runs(work_root):
    return binding_outputs(work_root / "binding-machines", [{"kind": "machines_unit", "name": "unit"}])["unit"]


@pytest.fixture(scope="session")
def transcript_runs(work_root):
    entries = [
        {"kind": "transcript", "name": p.name, "path": str(p), "tools": str(ROOT / "tools"), "conformance": str(ROOT / "conformance")}
        for p in TRANSCRIPTS
    ]
    return binding_outputs(work_root / "binding-transcripts", entries)


def test_unit_machine_runs_validate(unit_machine_runs):
    assert sorted(unit_machine_runs) == ["Ft3185Read", "Ft3185Write", "Ftx1Identify", "Ftx1Read", "Ftx1Write"]
    for name, actions in unit_machine_runs.items():
        errors = errors_of(MACHINE_SCHEMA, name, actions)
        assert not errors, "%s run rejected by machine_results.schema.json#%s: %s" % (name, name, describe(errors))
        assert actions[-1]["type"] in ("done", "failed"), name
    assert unit_machine_runs["Ftx1Write"][-1]["status"] == "dry_run"


def test_the_transcript_listing_is_not_empty():
    assert TRANSCRIPTS, "conformance/protocol lists no transcript"


@pytest.mark.integration
@pytest.mark.parametrize("path", TRANSCRIPTS, ids=lambda p: p.name)
def test_machine_transcript_replay_validates(path, transcript_runs):
    run = transcript_runs[path.name]
    errors = errors_of(MACHINE_SCHEMA, run["machine"], run["actions"])
    assert not errors, "%s: %s rejected: %s" % (path.name, run["machine"], describe(errors))
    assert run["actions"][-1]["type"] in ("done", "failed")
    if run["machine"] in ("Ftx1Read", "Ft3185Read"):
        assert run["path"] == "read"
