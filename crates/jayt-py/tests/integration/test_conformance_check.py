"""Conformance of `check` over the built extension: every mutant of conformance/check reports exactly the findings of its
`.findings.json` (code, severity, rule, offset, region, path; the message is not compared)."""
import pytest

import jayt
from corpus import check_cases, finding_key, mutant_of, read_json

CASES = check_cases()


def test_the_corpus_is_there():
    assert len(CASES) >= 81, len(CASES)


@pytest.mark.parametrize("case", CASES, ids=lambda p: p.name[: -len(".findings.json")])
def test_mutant(case):
    expected = read_json(case)
    mutant = mutant_of(case).read_bytes()
    report = jayt.check(mutant)
    got = [finding_key(f) for f in report["findings"]]
    want = [finding_key(f) for f in expected["findings"]]
    assert got == want
    assert report["ok"] is (not any(f["severity"] == "error" for f in expected["findings"]))
    strict = jayt.check(mutant, strict=True)
    assert strict["ok"] is (not expected["findings"])
