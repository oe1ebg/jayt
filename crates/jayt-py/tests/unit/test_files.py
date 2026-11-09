"""Files in, documents out: every function on tiny synthetic inputs (built by the package itself, no corpus)."""
import json

import pytest

import jayt
from support import ft3185_wire, ftx1_image


def test_detect_identifies_by_content_and_accepts_any_bytes_like():
    d = jayt.detect(ftx1_image())
    assert (d["format"], d["radio"], d["layout"], d["size"]) == ("ftx1_image", "FTX-1", "new", 129011)
    assert set(d) == {"format", "layout", "radio", "size", "image_state", "sd_kind", "notes"}
    assert jayt.detect(bytearray(ftx1_image()))["format"] == "ftx1_image"
    assert jayt.detect(memoryview(ft3185_wire()))["format"] == "ft3185_wire"


def test_detect_refuses_what_is_no_file_with_a_kinded_error():
    with pytest.raises(jayt.JaytError) as e:
        jayt.detect(b"abc")
    assert e.value.kind == "unknown_format"
    assert e.value.offset is None and e.value.region is None
    assert "not a recognised file" in str(e.value)


def test_a_str_is_not_bytes():
    with pytest.raises(TypeError):
        jayt.detect("abc")  # type: ignore[arg-type]


def test_check_reports_findings_as_data_with_ok():
    report = jayt.check(ftx1_image())
    assert report["format"] == "ftx1_image"
    assert report["ok"] is True and report["findings"] == []
    stream = bytearray(ft3185_wire())
    stream[394] ^= 1  # the checksum of a frame
    bad = jayt.check(bytes(stream))
    assert bad["ok"] is False
    f = bad["findings"][0]
    assert f["severity"] == "error" and f["offset"] == 394 and f["region"] == "ft3185_wire.frames"
    assert set(f) >= {"code", "severity", "rule", "offset", "region", "message"}


def test_check_strict_agrees_with_lenient_on_a_file_without_findings():
    assert jayt.check(ftx1_image(), strict=True)["ok"] is jayt.check(ftx1_image())["ok"] is True


def test_check_takes_a_radio_document_too():
    doc = jayt.export(ft3185_wire())
    report = jayt.check(json.dumps(doc).encode("utf-8"))
    assert report["format"] is None and report["ok"] in (True, False)


def test_info_and_export_and_build_round_trip():
    data = ftx1_image()
    facts = jayt.info(data)
    assert facts["format"] == "ftx1_image" and facts["file_size"] == 129011
    doc = jayt.export(data, lossless=True)
    assert doc["radio"] == "FTX-1" and "unknown_hex" in doc
    plain = jayt.export(data)
    assert plain["radio"] == "FTX-1" and plain["source"]["format"] == "ftx1_image"
    built = jayt.build(doc)
    assert built["data"] == data
    assert built["bytes"] == len(data) and built["errors"] == 0 and built["warnings"] == 0
    assert isinstance(built["notes"], list) and all(isinstance(n, str) for n in built["notes"])
    assert jayt.build(doc, template=data)["data"] == data


def test_build_takes_a_document_as_template_and_to():
    data = ft3185_wire()
    doc = jayt.export(data, lossless=True)
    built = jayt.build(doc, template=doc, to="ft3185_wire")
    assert built["data"] == data


def test_build_without_a_format_is_a_document_error():
    with pytest.raises(jayt.JaytError) as e:
        jayt.build({"radio": "FTX-1"})
    assert e.value.kind == "document"


def test_build_unknown_format_is_unsupported():
    with pytest.raises(jayt.JaytError) as e:
        jayt.build({"radio": "FTX-1"}, to="nope")
    assert e.value.kind == "unsupported"


def test_build_needs_the_region_of_an_ft3185_and_names_it():
    with pytest.raises(jayt.JaytError) as e:
        jayt.build({"radio": "FT-3185", "source": {"format": "ft3185_wire"}})
    assert e.value.kind == "request" and "region" in str(e.value)
    built = jayt.build({"radio": "FT-3185", "source": {"format": "ft3185_wire"}}, region="usa")
    assert jayt.detect(built["data"])["format"] == "ft3185_wire"
    assert any("USA" in n for n in built["notes"])


def test_build_template_required_and_missing_country_kinds():
    with pytest.raises(jayt.JaytError) as e:
        jayt.build({"radio": "FTX-1", "source": {"format": "ftx1_rt"}}, country="US")
    assert e.value.kind == "template_required"
    with pytest.raises(jayt.JaytError) as e:
        jayt.build({"radio": "FTX-1", "source": {"format": "ftx1_rt"}})
    assert e.value.kind == "missing_country"


def test_build_refuses_a_file_with_check_errors_unless_forced():
    image = jayt.build({"radio": "FT-3185", "source": {"format": "ft3185_image"}}, region="USA")["data"]
    doc = jayt.export(image, lossless=True)
    doc["pmg"]["count"] = 6  # the PMG count is 0 to 5: a check error in the built file
    with pytest.raises(jayt.JaytError) as e:
        jayt.build(doc, template=image)
    assert e.value.kind == "refused"
    assert "field_range" in str(e.value) and "force" in str(e.value)
    forced = jayt.build(doc, template=image, force=True)
    assert forced["errors"] == 1 and forced["bytes"] == len(forced["data"])
    assert jayt.check(forced["data"])["ok"] is False


def test_bad_arguments_are_request_errors():
    with pytest.raises(jayt.JaytError) as e:
        jayt.build({"radio": object()})  # type: ignore[dict-item]
    assert e.value.kind == "request"
    for bad in (float("nan"), 2**70, {1: 2}, {"a": {3}}):
        with pytest.raises(jayt.JaytError) as e:
            jayt.build({"radio": "FTX-1", "x": bad})  # type: ignore[dict-item]
        assert e.value.kind == "request"
    with pytest.raises(jayt.JaytError) as e:
        jayt.export(ftx1_image(), country="XX")
    assert e.value.kind == "document" and "RadioCountry" in str(e.value)


def test_a_parse_error_carries_offset_and_region():
    stream = bytearray(ft3185_wire())
    stream[394] ^= 1
    with pytest.raises(jayt.JaytError) as e:
        jayt.export(bytes(stream))
    assert (e.value.kind, e.value.offset, e.value.region) == ("parse", 394, "ft3185_wire.frames")
    assert "394" in str(e.value)


def test_diff_names_differences_and_byte_ranges():
    a = ft3185_wire()
    same = jayt.diff(a, a)
    assert same["differs"] is False and same["named"] == [] and same["ranges"] == []
    doc = jayt.export(a, lossless=True)
    doc["settings"]["apo"] = "3.0H" if doc["settings"]["apo"] != "3.0H" else "OFF"
    b = jayt.build(doc, template=a, force=True)["data"]
    d = jayt.diff(a, b)
    assert d["differs"] is True
    assert any(n["path"].endswith("apo") for n in d["named"])
    assert d["ranges"] and set(d["ranges"][0]) >= {"offset", "length", "region"}
    assert d["radio"] == "FT-3185"
    with pytest.raises(jayt.JaytError):
        jayt.diff(a, ftx1_image())  # files of different radios


def test_dump_hex_and_decoded():
    data = ftx1_image()
    h = jayt.dump(data, "ftx1_image.home")
    assert h["region"] == "ftx1_image.home" and len(h["hex"]) == 2 * h["size"]
    dec = jayt.dump(data, "ftx1_image.home", decoded=True)
    assert isinstance(dec, list) and dec
    with pytest.raises(jayt.JaytError) as e:
        jayt.dump(data, "no.such.region")
    assert "regions" in str(e.value)


def test_regions_lists_the_tiling():
    rows = jayt.regions(ftx1_image())
    assert len(rows) > 5
    keys = {r["key"] for r in rows}
    assert set(rows[0]) == {"key", "name", "kind", "format", "offset", "size", "parent", "space", "note"}
    assert all(r["space"] == "file" for r in rows)
    assert all(r["parent"] is None or r["parent"] in keys for r in rows)
    by_key = {r["key"]: r for r in rows}
    assert by_key["ftx1_image.mem_ch_new.normal"]["parent"] == "ftx1_image.mem_ch_new"
    h = jayt.dump(ftx1_image(), "ftx1_image.home")
    assert (h["offset"], h["size"]) == (by_key["ftx1_image.home"]["offset"], by_key["ftx1_image.home"]["size"])
    with pytest.raises(jayt.JaytError) as e:
        jayt.regions(b"\x00\x01\x02")
    assert e.value.kind == "unknown_format"


def test_yaml_round_trip_and_json_is_yaml():
    doc = jayt.export(ft3185_wire(), lossless=True)
    text = jayt.document_to_yaml(doc)
    assert isinstance(text, str) and text.endswith("\n")
    assert jayt.document_from_yaml(text) == doc
    assert jayt.document_from_yaml(json.dumps(doc)) == doc
    with pytest.raises(jayt.JaytError):
        jayt.document_from_yaml("a: [unclosed")


def test_convert_between_the_radios():
    doc = jayt.export(ft3185_wire(), lossless=True)
    out = jayt.convert(doc, "FTX-1")
    assert out["document"]["radio"] == "FTX-1" and isinstance(out["notes"], list)
    back = jayt.convert(out["document"], "FT-3185", template=doc, region="Europe")
    assert back["document"]["radio"] == "FT-3185"
    # a template can be the bytes of a file jayt can export, or of a document
    wire = ft3185_wire()
    assert jayt.convert(out["document"], "FT-3185", template=wire)["document"]["radio"] == "FT-3185"
    as_json = json.dumps(doc).encode("utf-8")
    assert jayt.convert(out["document"], "FT-3185", template=as_json)["document"]["radio"] == "FT-3185"
    with pytest.raises(jayt.JaytError) as e:
        jayt.convert(doc, "FT-3185")
    assert e.value.kind == "document"
    with pytest.raises(jayt.JaytError) as e:
        jayt.convert(doc, "FTX-1", region="Mars")
    assert e.value.kind == "request"
    with pytest.raises(jayt.JaytError):
        jayt.convert(doc, "FTX-1", template=b"\x00\x01")  # bytes that are no file
    with pytest.raises(jayt.JaytError):
        jayt.convert(doc, "FTX-1", template=b"{radio: [unclosed")  # a broken document as template
