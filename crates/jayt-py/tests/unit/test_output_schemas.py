"""The outputs of the functions on tiny synthetic files validate against the output schemas of spec/schema/, and a value
with a required key missing is refused (no corpus files)."""
import jayt
from schema_check import validate_file
from support import ft3185_wire, ftx1_image


def without(value, key):
    return {k: v for k, v in value.items() if k != key}


def test_detect_validates_and_a_missing_key_is_refused():
    for data in (ftx1_image(), ft3185_wire()):
        d = jayt.detect(data)
        assert validate_file(d, "detect.schema.json") == []
        assert validate_file(d, "detect.schema.json", "detected") == []
        assert validate_file(without(d, "size"), "detect.schema.json") != []
    # the command line shape needs its `file`
    d = jayt.detect(ftx1_image())
    assert validate_file(d, "detect.schema.json", "detected_cli") != []
    assert validate_file(dict(d, file="a.bin"), "detect.schema.json", "detected_cli") == []


def test_check_validates_with_findings_and_a_missing_key_is_refused():
    clean = jayt.check(ftx1_image())
    assert validate_file(clean, "check_report.schema.json", "check_report") == []
    stream = bytearray(ft3185_wire())
    stream[394] ^= 1  # the checksum of a frame: an error finding
    bad = jayt.check(bytes(stream))
    assert bad["findings"], "the broken stream must have findings"
    assert validate_file(bad, "check_report.schema.json", "check_report") == []
    assert validate_file(without(bad, "ok"), "check_report.schema.json", "check_report") != []
    broken = dict(bad, findings=[without(bad["findings"][0], "rule")])
    assert validate_file(broken, "check_report.schema.json") != []


def test_diff_validates_and_a_missing_key_is_refused():
    image = ftx1_image()
    d = jayt.diff(image, image)
    assert validate_file(d, "diff.schema.json", "diff_report") == []
    changed = bytearray(image)
    changed[0] ^= 1
    assert validate_file(jayt.diff(image, bytes(changed)), "diff.schema.json", "diff_report") == []
    assert validate_file(without(d, "differs"), "diff.schema.json") != []


def test_dump_validates_in_the_hex_form_and_refuses_a_missing_key():
    image = ftx1_image()
    region = jayt.regions(image)[0]["key"]
    hex_form = jayt.dump(image, region)
    assert validate_file(hex_form, "dump.schema.json", "region_dump") == []
    assert validate_file(without(hex_form, "hex"), "dump.schema.json", "region_dump") != []
    assert validate_file([{"a": 1}], "dump.schema.json", "region_decoded") == []
    assert validate_file("text", "dump.schema.json", "region_decoded") != []


def test_info_validates_for_both_radios_and_a_missing_core_key_is_refused():
    for data in (ftx1_image(), ft3185_wire()):
        facts = jayt.info(data)
        assert validate_file(facts, "info.schema.json") == []
        assert validate_file(without(facts, "file_size"), "info.schema.json") != []


def test_build_result_validates_and_a_missing_key_is_refused():
    built = jayt.build({"radio": "FT-3185", "source": {"format": "ft3185_wire"}}, region="USA")
    result = dict(built, data=list(built["data"]))
    assert validate_file(result, "build_result.schema.json", "build_result") == []
    assert validate_file(without(result, "warnings"), "build_result.schema.json") != []
    assert validate_file(dict(result, data=[256]), "build_result.schema.json", "build_result") != []
