#!/usr/bin/env python3
"""Prove that the production bundle of apps/web holds no protocol dictionary (SPEC M6 web phase 2, R-USB).

Usage: uv run tools/check_web_bundle.py [--dist DIR] [--no-build]

Builds apps/web (`pnpm -F web build`, unless `--no-build`) and scans every text file of its output (`apps/web/dist`) for
the content of `spec/dictionary/protocol_ftx1.json` and `protocol_ft3185.json`: the file names and the keys that only
those dictionaries have (`read_allowlist`, `write_set`). The WebAssembly module travels inside the page as a base64 data
URL, so what the check sees is the JavaScript, CSS and HTML: a protocol dictionary imported by the web sources would
show up there. Prints the raw and gzip size of the output. Exit code 1 when a marker is found.
"""
import argparse
import gzip
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DEFAULT_DIST = ROOT / "apps" / "web" / "dist"
MARKERS = ("protocol_ftx1", "protocol_ft3185", "read_allowlist", "write_set")
# what `pnpm -F jayt build` leaves and the web build aliases; the check requires it and builds nothing of jayt itself
JAYT_BUILD_OUTPUT = ("packages/jayt-js/dist/index.js", "packages/jayt-js/wasm-pkg-web/jayt_wasm.js")
TEXT_SUFFIXES = {".html", ".js", ".mjs", ".css", ".json"}


def find_markers(dist: Path) -> list:
    """(file, marker) for every marker found in a text file below `dist`."""
    found = []
    for path in sorted(dist.rglob("*")):
        if not path.is_file() or path.suffix not in TEXT_SUFFIXES:
            continue
        text = path.read_text(encoding="utf-8", errors="replace")
        found.extend((path.relative_to(dist).as_posix(), m) for m in MARKERS if m in text)
    return found


def sizes(dist: Path) -> tuple:
    """(raw bytes, gzip bytes) of the JavaScript, CSS and HTML below `dist`; each file is compressed alone."""
    raw = packed = 0
    for path in sorted(dist.rglob("*")):
        if path.is_file() and path.suffix in TEXT_SUFFIXES:
            data = path.read_bytes()
            raw += len(data)
            packed += len(gzip.compress(data, mtime=0))
    return raw, packed


def missing_jayt_build() -> list:
    """The files of the built jayt package that the web build needs and that do not exist (repository-relative)."""
    return [p for p in JAYT_BUILD_OUTPUT if not (ROOT / p).is_file()]


def main(argv=None, run=subprocess.run) -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dist", default=str(DEFAULT_DIST), help="the build output to scan")
    ap.add_argument("--no-build", action="store_true", help="scan an existing output, build nothing")
    args = ap.parse_args(argv)
    dist = Path(args.dist)
    if not args.no_build:
        missing = missing_jayt_build()
        if missing:
            print(f"FAIL: the jayt package is not built (missing {', '.join(missing)}); "
                  "run `pnpm -F jayt build` first", file=sys.stderr)
            return 1
        # on Windows pnpm is a `.cmd` file, which subprocess finds only by its full path
        run([shutil.which("pnpm") or "pnpm", "-F", "web", "build"], cwd=ROOT, check=True)
    if not dist.is_dir() or not any(dist.iterdir()):
        print(f"FAIL: no build output in {dist}", file=sys.stderr)
        return 1
    raw, packed = sizes(dist)
    print(f"web bundle: {raw} bytes raw, {packed} bytes gzip")
    found = find_markers(dist)
    for name, marker in found:
        print(f"FAIL: {name} contains {marker!r}", file=sys.stderr)
    if found:
        return 1
    print("ok: the web bundle holds no protocol dictionary content")
    return 0


if __name__ == "__main__":
    sys.exit(main())
