#!/usr/bin/env python3
"""Combine the coverage data of a test run, write the reports and enforce the floors.

Usage: uv run --group dev tools/check_coverage.py [--floors tools/coverage_floors.json]

Reads the parallel data files written under coverage/ by `coverage run`, writes coverage/python.xml,
coverage/html/ and coverage/python.json, prints a table for the files named in the floors file and
exits 1 when any floor is missed. The floors live in tools/coverage_floors.json (SPEC R22).
"""
import argparse
import fnmatch
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


def coverage(*args):
    return subprocess.run([sys.executable, "-m", "coverage", *args], cwd=ROOT, check=False).returncode


def percent(covered, total):
    return 100.0 if total == 0 else 100.0 * covered / total


def evaluate(report, floors):
    """Return (rows, failures) for coverage's json report and the parsed floors file."""
    files = {k.replace("\\", "/"): v for k, v in report["files"].items()}
    rows, failures = [], []
    for floor in floors["floors"]:
        matched = sorted(f for f in files if fnmatch.fnmatchcase(f, floor["pattern"]))
        if not matched:
            failures.append(f"{floor['pattern']}: no measured file matches (not imported by any test?)")
        for name in matched:
            s = files[name]["summary"]
            if floor["kind"] == "branch":
                total = s["num_statements"] + s.get("num_branches", 0)
                got = percent(s["covered_lines"] + s.get("covered_branches", 0), total)
            else:
                got = percent(s["covered_lines"], s["num_statements"])
            ok = got >= floor["min"]
            rows.append((name, floor["kind"], got, floor["min"], ok))
            if not ok:
                failures.append(f"{name}: {floor['kind']} coverage {got:.1f} % < floor {floor['min']} %")
    return rows, failures


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--floors", default=str(ROOT / "tools" / "coverage_floors.json"))
    args = ap.parse_args(argv)
    floors = json.loads(Path(args.floors).read_text(encoding="utf-8"))
    cov = ROOT / "coverage"
    coverage("combine", "--quiet")
    if not (cov / ".coverage").exists():
        print("check_coverage: no coverage data (run the tests under `coverage run` first)", file=sys.stderr)
        return 1
    coverage("xml", "-o", str(cov / "python.xml"), "--quiet")
    coverage("html", "-d", str(cov / "html"), "--quiet")
    coverage("json", "-o", str(cov / "python.json"), "--quiet")
    report = json.loads((cov / "python.json").read_text(encoding="utf-8"))
    rows, failures = evaluate(report, floors)
    print(f"{'file':40} {'kind':7} {'got %':>7} {'floor %':>8}")
    for name, kind, got, mn, ok in rows:
        print(f"{name:40} {kind:7} {got:7.1f} {mn:8} {'ok' if ok else 'MISSED'}")
    print(f"total (all measured files): {report['totals']['percent_covered']:.1f} %")
    for f in failures:
        print(f"FAIL {f}", file=sys.stderr)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
