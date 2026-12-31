"""`tauri build` refuses a `tauri` crate and an `@tauri-apps/api` package of different major.minor versions. Dependabot raises
cargo and npm separately, and the desktop bundles are not built on every PR, so the unit tier compares the two lock files."""
import pathlib
import re

ROOT = pathlib.Path(__file__).resolve().parents[2]


def test_the_tauri_crate_and_the_npm_api_have_the_same_major_minor():
    cargo = (ROOT / 'Cargo.lock').read_text(encoding='utf-8')
    pnpm = (ROOT / 'pnpm-lock.yaml').read_text(encoding='utf-8')
    crate = re.findall(r'^name = "tauri"\nversion = "(\d+\.\d+)\.', cargo, re.M)
    api = re.findall(r"^  '@tauri-apps/api@(\d+\.\d+)\.[^']*':$", pnpm, re.M)
    assert crate and api
    assert set(crate) == set(api), 'raise or lower both together'
