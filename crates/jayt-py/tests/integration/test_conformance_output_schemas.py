"""The real outputs of the extension on every fixture of conformance/files validate against the output schemas of
spec/schema/ (detect, check, diff, dump in both forms, info, build facts)."""
import pytest

import jayt
from corpus import country_of, fixtures
from schema_check import validate_file

pytestmark = pytest.mark.integration

FIXTURES = fixtures()


@pytest.mark.parametrize("path", FIXTURES, ids=lambda p: p.name)
def test_outputs_validate(path):
    data = path.read_bytes()
    country = country_of(path)
    assert validate_file(jayt.detect(data), "detect.schema.json", "detected") == []
    assert validate_file(jayt.check(data), "check_report.schema.json", "check_report") == []
    assert validate_file(jayt.info(data), "info.schema.json") == []
    assert validate_file(jayt.diff(data, data), "diff.schema.json", "diff_report") == []

    # the hex form of the first region; the decoded form of the first region that has decoded fields
    regions = jayt.regions(data)
    assert validate_file(jayt.dump(data, regions[0]["key"]), "dump.schema.json", "region_dump") == []
    for r in regions:
        try:
            decoded = jayt.dump(data, r["key"], decoded=True)
        except jayt.JaytError as e:
            # a region without decoded fields ("request"), or one the decoder cannot read on its own, such as
            # the ADMS prefix ("parse"), or the ADMS trailer, whose record body is a variable-size element the
            # decoder cannot read on its own ("spec: record field without element"); the next region is tried
            assert e.kind in ("request", "parse") or "record field without element" in str(e)
            continue
        assert validate_file(decoded, "dump.schema.json", "region_decoded") == []
        break

    doc = jayt.export(data, lossless=True, country=country)
    built = jayt.build(doc, template=data, country=country, force=True)
    result = dict(built, data=list(built["data"]))
    assert validate_file(result, "build_result.schema.json", "build_result") == []


def test_a_fixture_output_with_a_missing_key_is_refused():
    data = FIXTURES[0].read_bytes()
    facts = jayt.info(data)
    assert validate_file({k: v for k, v in facts.items() if k != "format"}, "info.schema.json") != []
    d = jayt.detect(data)
    assert validate_file({k: v for k, v in d.items() if k != "notes"}, "detect.schema.json") != []
