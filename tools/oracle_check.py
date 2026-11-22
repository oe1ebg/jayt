"""Oracle check: jayt's decode of the synthetic corpus must equal the reverse-engineering oracle's own decode.

    JAYT_ORACLE_DECODE=<decoder script, relative to the oracle> uv run tools/oracle_check.py --oracle ORACLE_DIR

Runs in the delivery factory, which passes the path of its pinned oracle clone; it cannot run in CI, where the oracle
is not available. The oracle's decoder is named only by the machine variable JAYT_ORACLE_DECODE (it takes
FILE -o OUT [--country C] and writes a YAML radio document). For every synthetic input in conformance/files/, the check
decodes the file with jayt (`jayt export --format json`) and with the oracle (in the oracle's own environment) and compares the two
radio documents value by value. Inputs the oracle does not decode are counted, not compared. Nothing from the oracle
is written to this repository; the report names only differing paths and values of synthetic files.

Exit 0: every compared document agrees. Exit 1: a difference, or jayt fails on an input the oracle decodes.
Exit 2: the oracle is missing or decodes nothing.
"""
import argparse
import json
import os
import pathlib
import re
import subprocess
import sys
import tempfile

import yaml

ROOT = pathlib.Path(__file__).resolve().parents[1]
FILES = ROOT / "conformance" / "files"
INPUT = re.compile(r"synthetic_[a-z0-9_]+\.[A-Za-z0-9-]+")
# the oracle's format names -> jayt's (source.format)
FORMATS = {"ftx-1": "ftx1_adms", "ftx1": "ftx1_rt", "ft3185": "ft3185_rt", "ft3185-image": "ft3185_image",
           "ft3185-raw": "ft3185_wire", "sd-memlist": "ftx1_sd", "sd-menu": "ftx1_sd"}


def normal(node, path=()):
    """String keys, jayt's format names, and no compressed blobs (the two tools compress them differently)."""
    if isinstance(node, dict):
        out = {str(k): normal(v, path + (str(k),)) for k, v in node.items() if str(k) != "b64z"}
        if path == ("source",) and out.get("format") in FORMATS:
            out["format"] = FORMATS[out["format"]]
        return out
    if isinstance(node, list):
        return [normal(x, path) for x in node]
    return node


def differences(oracle, jayt, limit=20):
    found = []

    def walk(o, j, p):
        if len(found) >= limit:
            return
        if isinstance(o, dict) and isinstance(j, dict):
            for key in sorted(set(o) | set(j)):
                if key not in j:
                    found.append(p + "/" + key + ": only in the oracle")
                elif key not in o:
                    found.append(p + "/" + key + ": only in jayt")
                else:
                    walk(o[key], j[key], p + "/" + key)
        elif isinstance(o, list) and isinstance(j, list):
            if len(o) != len(j):
                found.append(p + ": %d entries in the oracle, %d in jayt" % (len(o), len(j)))
            for i, (x, y) in enumerate(zip(o, j)):
                walk(x, y, p + "/" + str(i))
        elif o != j:
            found.append(p + ": oracle " + json.dumps(o)[:80] + ", jayt " + json.dumps(j)[:80])

    walk(oracle, jayt, "")
    return found


def country_of(name):
    m = re.search(r"_country_([a-z]{2})\b", name)
    return m.group(1).upper() if m else None


def jayt_cli():
    subprocess.run(["cargo", "build", "-q", "-p", "jayt-cli", "--bin", "jayt"], cwd=ROOT, check=True)
    meta = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1", "--no-deps"], cwd=ROOT,
                                     check=True, capture_output=True, text=True, encoding="utf-8").stdout)
    return [str(pathlib.Path(meta["target_directory"]) / "debug" / "jayt")]


def oracle_cli(oracle, decoder):
    return ["uv", "run", "-q", "--project", str(oracle), str(oracle / decoder)]


def decode(argv, path, country, out_name):
    with tempfile.TemporaryDirectory() as tmp:
        out = pathlib.Path(tmp) / out_name
        run = subprocess.run([*argv, str(path), "-o", str(out), *(["--country", country] if country else [])],
                             cwd=ROOT, capture_output=True, text=True, encoding="utf-8")
        if run.returncode != 0 or not out.exists():
            return None
        return yaml.safe_load(out.read_text(encoding="utf-8"))


def check(oracle_argv, jayt_argv, files=FILES, export=("export", "--format", "json")):
    """(exit code, report lines)."""
    inputs = sorted(p for p in files.iterdir() if INPUT.fullmatch(p.name) and p.suffix != ".json")
    lines, compared, skipped, failed = [], 0, 0, False
    for path in inputs:
        country = country_of(path.stem)
        oracle = decode(oracle_argv, path, country, "doc.yaml")
        if oracle is None:
            skipped += 1
            continue
        compared += 1
        jayt = decode([*jayt_argv, *export], path, country, "doc.json")
        if jayt is None:
            failed = True
            lines.append(path.name + ": jayt could not decode a file the oracle decodes")
            continue
        diff = differences(normal(oracle), normal(jayt))
        if diff:
            failed = True
            lines.append(path.name + ": " + str(len(diff)) + ("+" if len(diff) >= 20 else "") + " differences")
            lines += ["  " + d for d in diff]
    if not compared:
        return 2, lines + ["oracle check: the oracle decoded none of the %d synthetic inputs" % len(inputs)]
    lines.append("oracle check: %d compared, %d not decoded by the oracle, %s"
                 % (compared, skipped, "differences found" if failed else "all agree"))
    return (1 if failed else 0), lines


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--oracle", required=True, help="path of the oracle checkout")
    a = ap.parse_args(argv)
    oracle = pathlib.Path(a.oracle)
    decoder = os.environ.get("JAYT_ORACLE_DECODE", "")
    if not decoder or ".." in pathlib.PurePath(decoder).parts or not (oracle / decoder).is_file():
        print("oracle check: set JAYT_ORACLE_DECODE to the oracle's decoder script, relative to the oracle")
        return 2
    code, lines = check(oracle_cli(oracle, decoder), jayt_cli())
    print("\n".join(lines))
    return code


if __name__ == "__main__":
    sys.exit(main())
