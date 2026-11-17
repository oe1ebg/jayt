"""The sdist of jayt-py builds and imports on its own (SPEC R5, jayt-spec crate): the spec files travel inside it.

Everything happens in temporary directories outside the repository, with its own cargo target directory and its own
virtual environment. Only uv and maturin run; nothing is installed into the system Python.
"""
import os
import pathlib
import subprocess
import sys
import tarfile
import tempfile

import pytest

CRATE = pathlib.Path(__file__).resolve().parents[2]
REPO = CRATE.parent.parent

DICTIONARY = [
    "binding_api", "check", "enums", "fields", "menu_ft3185", "menu_ftx1",
    "normalisation", "protocol_ft3185", "protocol_ftx1", "undecoded", "version",
]
SPEC_FILES = (
    ["spec/Cargo.toml", "spec/src/lib.rs", "spec/schema/radio.schema.json"]
    + [f"spec/dictionary/{name}.json" for name in DICTIONARY]
)
ROOT_FILES = ["Cargo.toml", "Cargo.lock"]


def run(argv, cwd, env=None):
    result = subprocess.run(
        [str(a) for a in argv], cwd=str(cwd), env=env, capture_output=True, text=True, encoding="utf-8"
    )
    assert result.returncode == 0, f"{argv}\nstdout:\n{result.stdout}\nstderr:\n{result.stderr}"
    return result


def maturin(*args, cwd, env=None):
    return run(["uv", "run", "--project", CRATE, "maturin", *args], cwd, env)


@pytest.fixture(scope="module")
def sdist():
    with tempfile.TemporaryDirectory(prefix="jayt-sdist-") as tmp:
        work = pathlib.Path(tmp)
        out = work / "dist"
        maturin("sdist", "-m", CRATE / "Cargo.toml", "-o", out, cwd=work)
        archives = list(out.glob("*.tar.gz"))
        assert len(archives) == 1, archives
        yield work, archives[0]


def test_sdist_member_paths(sdist):
    _, archive = sdist
    with tarfile.open(archive, "r:gz") as tar:
        names = tar.getnames()
    top = names[0].split("/")[0]
    for name in names:
        parts = name.replace("\\", "/").split("/")
        assert ".." not in parts, name
        assert not pathlib.PurePosixPath(name).is_absolute() and not pathlib.PureWindowsPath(name).is_absolute(), name
        assert parts[0] == top, name
    members = {n.split("/", 1)[1] for n in names if "/" in n}
    for wanted in SPEC_FILES + ROOT_FILES:
        assert wanted in members, f"{wanted} missing from the sdist"


def test_sdist_builds_and_imports_on_its_own(sdist):
    work, archive = sdist
    unpacked = work / "unpacked"
    unpacked.mkdir()
    with tarfile.open(archive, "r:gz") as tar:
        # The member paths were checked in the previous test; `filter` exists only on newer Python patch releases.
        if hasattr(tarfile, "data_filter"):
            tar.extractall(unpacked, filter="data")
        else:
            tar.extractall(unpacked)
    (root,) = [p for p in unpacked.iterdir() if p.is_dir()]

    env = dict(os.environ)
    env["CARGO_TARGET_DIR"] = str(work / "target")
    wheels = work / "wheels"
    # maturin takes a Cargo.toml, not the pyproject.toml. With path dependencies the sdist keeps the workspace layout,
    # so the crate manifest sits at its repository-relative path; the root Cargo.toml is the workspace manifest.
    manifest = root / "crates" / "jayt-py" / "Cargo.toml"
    assert manifest.is_file(), f"crate manifest not found in the sdist: {manifest}"
    maturin("build", "--release", "-m", manifest, "-o", wheels, cwd=work, env=env)
    (wheel,) = list(wheels.glob("jayt-*.whl"))

    venv = work / "venv"
    run(["uv", "venv", "--python", sys.executable, venv], work)
    py = venv / ("Scripts" if os.name == "nt" else "bin") / ("python.exe" if os.name == "nt" else "python")
    run(["uv", "pip", "install", "--python", py, wheel], work)

    scratch = work / "scratch"
    scratch.mkdir()
    result = run([py, "-I", "-c", "import jayt; print(jayt.__name__)"], scratch)
    assert result.stdout.strip() == "jayt"
