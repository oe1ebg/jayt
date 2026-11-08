#!/usr/bin/env python3
"""Install the pinned developer tools of tools/build_deps.json (entries of kind `cargo-install`), locally and in CI.

    uv run tools/install_dev_tools.py           install what is missing or at another version
    uv run tools/install_dev_tools.py --check   exit 1 if a tool is missing or at another version, install nothing
    uv run tools/install_dev_tools.py --llvm-env print `export LLVM_COV=... LLVM_PROFDATA=...` when needed (see below)

For each tool: `rustup component add` of its components, then `cargo install --locked <crate> --version <pin>` unless
`cargo <subcommand> --version` already reports the pinned version. Without rustup (a Rust from a package manager), the
rustup components are skipped and cargo-llvm-cov uses an `llvm-cov`/`llvm-profdata` whose LLVM major version equals
rustc's (e.g. Homebrew's `llvm`); `--llvm-env` prints the variables that point it there (tools/ci.sh uses it).
"""
import os
import shutil
import argparse
import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]
DEPS = json.loads((ROOT / 'tools' / 'build_deps.json').read_text(encoding='utf-8'))


def tools(deps=DEPS):
    return {k: v for k, v in sorted(deps.items()) if not k.startswith('_') and v.get('kind') == 'cargo-install'}


def installed_version(crate, run=subprocess.run):
    """The version `cargo <sub> --version` reports for a `cargo-<sub>` crate, or None."""
    sub = crate[len('cargo-'):] if crate.startswith('cargo-') else crate
    try:
        r = run(['cargo', sub, '--version'], capture_output=True, text=True, encoding='utf-8', cwd=ROOT)
    except OSError:
        return None
    if r.returncode != 0:
        return None
    m = re.search(r'(\d+\.\d+\.\d+)', r.stdout)
    return m.group(1) if m else None


def llvm_major(text):
    m = re.search(r'LLVM version:? (\d+)', text) or re.search(r'LLVM version (\d+)', text)
    return m.group(1) if m else None


def llvm_env(run=subprocess.run, which=shutil.which, candidates=None):
    """The LLVM_COV/LLVM_PROFDATA a rustup-less Rust needs, or {} (rustup present, variables set, or nothing found)."""
    if which('rustup') or os.environ.get('LLVM_COV'):
        return {}
    try:
        rust = llvm_major(run(['rustc', '-vV'], capture_output=True, text=True, encoding='utf-8').stdout)
    except OSError:
        return {}
    dirs = candidates if candidates is not None else ['/opt/homebrew/opt/llvm/bin', '/usr/local/opt/llvm/bin',
                                                      '/usr/lib/llvm-%s/bin' % rust]
    for d in dirs:
        cov, prof = pathlib.Path(d) / 'llvm-cov', pathlib.Path(d) / 'llvm-profdata'
        if cov.is_file() and prof.is_file():
            try:
                have = llvm_major(run([str(cov), '--version'], capture_output=True, text=True, encoding='utf-8').stdout)
            except OSError:
                continue
            if have == rust:
                return {'LLVM_COV': str(cov), 'LLVM_PROFDATA': str(prof)}
    return {}


def main(argv=None, run=subprocess.run):
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('--check', action='store_true', help='report only; exit 1 if anything is missing or differs')
    ap.add_argument('--llvm-env', action='store_true', help='print the LLVM_COV/LLVM_PROFDATA exports a rustup-less Rust needs')
    a = ap.parse_args(argv)
    if a.llvm_env:
        for k, v in llvm_env(run).items():
            print('export %s=%s' % (k, v))
        return 0
    bad = 0
    for name, t in tools().items():
        have = installed_version(t['crate'], run)
        if have == t['version']:
            print('%s %s: installed' % (t['crate'], have))
            continue
        if a.check:
            print('%s: have %s, pinned %s' % (t['crate'], have or 'nothing', t['version']))
            bad += 1
            continue
        if shutil.which('rustup'):
            for c in t.get('rustup_components', []):
                run(['rustup', 'component', 'add', c], check=True, cwd=ROOT)
        else:
            print('no rustup: skipping %s; coverage uses an LLVM matching rustc (--llvm-env)' % ', '.join(t.get('rustup_components', [])))
        run(['cargo', 'install', '--locked', t['crate'], '--version', t['version']], check=True, cwd=ROOT)
        print('%s %s: installed now' % (t['crate'], t['version']))
    return 1 if bad else 0


if __name__ == '__main__':
    sys.exit(main())
