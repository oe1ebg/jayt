"""The shared conformance harness (SPEC R22) over the built extension: every fixture of conformance/files.

For each file: detect equals the expected format, info and the plain and lossless exports equal the expected documents,
building the lossless export gives back the same bytes (also from its YAML form, also with the file as template), and
the check gate agrees with the check of the file.
"""
import pytest

import jayt
from corpus import companion, country_of, fixtures, read_json

FIXTURES = fixtures()


def test_the_corpus_is_there():
    assert len(FIXTURES) >= 40, len(FIXTURES)


@pytest.mark.parametrize("path", FIXTURES, ids=lambda p: p.name)
def test_fixture(path):
    data = path.read_bytes()
    country = country_of(path)
    expected = read_json(companion(path, ".json"))
    lossless = read_json(companion(path, ".lossless.json"))
    info = read_json(companion(path, ".info.json"))

    # detect: by content, never by name
    d = jayt.detect(data)
    assert d["format"] == expected["source"]["format"]
    assert d["size"] == len(data) and d["notes"] == []
    if d["format"] == "ftx1_rt":
        assert d["layout"] == info["layout"]
    if d["format"] == "ftx1_sd":
        assert d["layout"] == info["kind"]
    if d["format"] in ("ftx1_rt", "ft3185_rt"):
        assert d["image_state"] == info["image_state"]

    # info and the documents
    assert jayt.info(data) == info
    assert jayt.export(data, country=country) == expected
    doc = jayt.export(data, lossless=True, country=country)
    assert doc == lossless

    # check: no error finding on a valid fixture is the rule, except the fixtures that hold values on purpose out of
    # range; the gate of build must agree with the check of the file itself
    original_ok = not any(f["severity"] == "error" for f in jayt.check(data)["findings"])

    # build(export(lossless)) is byte-identical (force: a fixture with out-of-range values is built anyway)
    rebuilt = jayt.build(doc, country=country, force=True)
    assert rebuilt["data"] == data
    # ... through the gate: refused exactly when the file itself has check errors
    try:
        gated = jayt.build(doc, country=country)
    except jayt.JaytError as e:
        assert e.kind == "refused" and not original_ok
    else:
        assert original_ok and gated["data"] == data and gated["errors"] == 0
    # ... with the file as template
    assert jayt.build(doc, template=data, country=country, force=True)["data"] == data

    # YAML round trip: the same document, the same bytes
    text = jayt.document_to_yaml(doc)
    again = jayt.document_from_yaml(text)
    assert again == doc
    assert jayt.document_to_yaml(again) == text
    assert jayt.build(again, template=data, country=country, force=True)["data"] == data


@pytest.mark.parametrize("path", FIXTURES[:: max(1, len(FIXTURES) // 12)], ids=lambda p: p.name)
def test_truncated_fixtures_raise_jayt_error_never_crash(path):
    data = path.read_bytes()
    for cut in (0, 1, 7, len(data) // 2, len(data) - 1):
        try:
            jayt.detect(data[:cut])
        except jayt.JaytError:
            pass


def test_diff_of_every_fixture_with_itself_is_empty():
    for path in FIXTURES[:: max(1, len(FIXTURES) // 12)]:
        data = path.read_bytes()
        assert jayt.diff(data, data)["differs"] is False, path.name
