#!/usr/bin/env python3
"""Build the abi3 wheel of the Python package `jayt` and import it from fresh virtual environments (SPEC R13 acceptance).

Usage: uv run tools/check_python_wheel.py [--python 3.9 --python 3.12 ...] [--out DIR] [--tests]

maturin builds one wheel (`jayt-<version>-cp39-abi3-<platform>.whl`); for every requested Python a new venv is created
outside the repository, the wheel (and nothing else of the repository) is installed into it and `import jayt` is run from
a directory that is not the repository, in isolated mode. With `--tests` the test suite of the package (both tiers,
crates/jayt-py/tests) is then run against the installed wheel in that venv: the conformance harness over the wheel. The oldest Python the package supports (3.9) is the default
first entry: an abi3 wheel built once must load on it and on the current one. Nothing is published.
"""
import argparse
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_PYTHONS = ["3.9", "3.12"]
SMOKE = (
    "import jayt, sys\n"
    "assert 'crates' not in jayt.__file__, jayt.__file__\n"
    "v = jayt.spec_version()\n"
    "assert v['spec_version'], v\n"
    "assert jayt.detect(bytes(129011))['format'] == 'ftx1_image'\n"
    "import jayt.serial\n"
    "print('jayt', v['spec_version'], 'imports on', sys.version.split()[0], 'from', jayt.__file__)\n"
)


def venv_python(venv: Path) -> Path:
    return venv / ("Scripts/python.exe" if os.name == "nt" else "bin/python")


def build_wheel(out: Path, run=subprocess.run) -> Path:
    run(
        ["uv", "run", "--project", "crates/jayt-py", "maturin", "build", "--release", "-m", "crates/jayt-py/Cargo.toml", "--out", str(out)],
        cwd=ROOT,
        check=True,
    )
    wheels = sorted(out.glob("jayt-*.whl"))
    if len(wheels) != 1:
        raise SystemExit(f"expected one wheel in {out}, found {[w.name for w in wheels]}")
    if "-abi3-" not in wheels[0].name:
        raise SystemExit(f"{wheels[0].name} is not an abi3 wheel")
    return wheels[0]


def import_in_fresh_venv(wheel: Path, python: str, work: Path, run=subprocess.run, tests: bool = False) -> None:
    venv = work / f"venv-{python}"
    run(["uv", "venv", str(venv), "--python", python], check=True)
    interpreter = venv_python(venv)
    run(["uv", "pip", "install", "--python", str(interpreter), str(wheel)], check=True)
    # isolated mode, from a directory outside the repository: only the installed wheel can satisfy the import
    run([str(interpreter), "-I", "-c", SMOKE], check=True, cwd=work)
    if tests:
        run(["uv", "pip", "install", "--python", str(interpreter), "pytest", "pyserial"], check=True)
        run([str(interpreter), "-m", "pytest", "crates/jayt-py/tests", "-q", "-p", "no:cacheprovider"], check=True, cwd=ROOT)


def main(argv=None, run=subprocess.run) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--python", action="append", dest="pythons", help="a Python version to test (repeatable)")
    ap.add_argument("--out", help="keep the wheel in this directory (default: a temporary one)")
    ap.add_argument("--tests", action="store_true", help="also run crates/jayt-py/tests against the installed wheel")
    args = ap.parse_args(argv)
    pythons = args.pythons or DEFAULT_PYTHONS
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        out = Path(args.out) if args.out else work / "wheels"
        out.mkdir(parents=True, exist_ok=True)
        wheel = build_wheel(out, run)
        print(f"built {wheel.name}")
        for py in pythons:
            import_in_fresh_venv(wheel, py, work, run, tests=args.tests)
    print("ok: the abi3 wheel imports in a fresh venv on " + ", ".join(pythons))
    return 0


if __name__ == "__main__":
    sys.exit(main())
