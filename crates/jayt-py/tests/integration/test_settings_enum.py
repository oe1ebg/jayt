"""An enum setting the file holds as a number: set by name, or by a number that is one of its codes (R-A1, R-B1).

Over the synthetic FT-3185 image `settings_raw`, whose apo, beep, prg_p1 and tot hold codes the menu has no name for
(and whose pager codes are out of range, so every build is forced).
"""
import copy

import pytest

import jayt
from corpus import CONFORMANCE

# (setting, canonical name, its code)
CASES = [("apo", "3.0H", 3), ("beep", "HIGH", 2), ("prg_p1", "HOME", 2), ("tot", "2MIN", 2)]


@pytest.fixture(scope="module")
def data():
    return (CONFORMANCE / "files" / "synthetic_ft3185_image_settings_raw.bin").read_bytes()


@pytest.fixture(scope="module")
def doc(data):
    return jayt.export(data, lossless=True)


@pytest.mark.parametrize("key,name,code", CASES)
def test_set_by_name_over_a_raw_number_stores_the_name(doc, key, name, code):
    assert isinstance(doc["settings"][key], int)
    out = jayt.settings_set(doc, key, name)
    assert out["document"]["settings"][key] == name
    rebuilt = jayt.build(out["document"], force=True)["data"]
    assert jayt.export(rebuilt, lossless=True)["settings"][key] == name


@pytest.mark.parametrize("key,name,code", CASES)
def test_a_number_that_names_a_code_builds_the_bytes_of_its_name(doc, key, name, code):
    by_name = copy.deepcopy(doc)
    by_name["settings"][key] = name
    by_number = copy.deepcopy(doc)
    by_number["settings"][key] = code
    a = jayt.build(by_name, force=True)["data"]
    b = jayt.build(by_number, force=True)["data"]
    assert a == b
    # settings_set with the number stores the canonical name
    assert jayt.settings_set(doc, key, code)["document"]["settings"][key] == name


def test_a_name_the_item_does_not_know_is_still_an_error(doc):
    with pytest.raises(jayt.JaytError) as e:
        jayt.settings_set(doc, "apo", "NOPE")
    assert e.value.kind == "request"
    bad = copy.deepcopy(doc)
    bad["settings"]["apo"] = "NOPE"
    with pytest.raises(jayt.JaytError):
        jayt.build(bad, force=True)
