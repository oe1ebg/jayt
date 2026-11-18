"""Each spec text occurs once in a built wasm module (a `pub const` would be inlined and copied)."""
import pathlib

import pytest

ROOT = pathlib.Path(__file__).resolve().parents[2]
PROBE = 4096
MODULES = [
    'packages/jayt-js/wasm-pkg/jayt_wasm_bg.wasm',
    'packages/jayt-js/wasm-pkg-web/jayt_wasm_bg.wasm',
]


def count_occurrences(haystack, needle):
    """Non-overlapping occurrences of the first PROBE bytes of needle in haystack."""
    needle = needle[:PROBE]
    if not needle:
        return 0
    return haystack.count(needle)


def spec_files():
    files = sorted((ROOT / 'spec' / 'dictionary').glob('*.json'))
    files.append(ROOT / 'spec' / 'schema' / 'radio.schema.json')
    return files


@pytest.mark.integration
@pytest.mark.parametrize('module', MODULES)
def test_every_spec_file_is_embedded_once(module):
    path = ROOT / module
    if not path.is_file():
        pytest.skip(f'{module} is not built; `pnpm -r build` (or `pnpm -F jayt build`) builds it')
    wasm = path.read_bytes()
    for spec in spec_files():
        count = count_occurrences(wasm, spec.read_bytes())
        assert count == 1, f'{spec.relative_to(ROOT).as_posix()} occurs {count} times in {module}, expected 1'


def test_helper_counts_zero_one_two_copies():
    needle = b'needle-bytes'
    assert count_occurrences(b'xx', needle) == 0
    assert count_occurrences(b'xx' + needle + b'yy', needle) == 1
    assert count_occurrences(needle + b'-' + needle, needle) == 2


def test_helper_counts_without_overlap():
    assert count_occurrences(b'aaa', b'aa') == 1


def test_helper_searches_only_the_first_4096_bytes_of_the_needle():
    needle = b'a' * PROBE + b'b' * 100
    assert count_occurrences(b'a' * PROBE, needle) == 1
    assert count_occurrences(needle, needle) == 1


def test_helper_probes_a_short_file_whole():
    short = b'{"a": 1}'
    assert len(short) < PROBE
    assert count_occurrences(b'x' + short + b'y', short) == 1
    assert count_occurrences(b'x' + short + short, short) == 2


def test_helper_gives_zero_for_empty_haystack_and_empty_needle():
    assert count_occurrences(b'', b'abc') == 0
    assert count_occurrences(b'abc', b'') == 0
