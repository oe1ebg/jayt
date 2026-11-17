"""Document edits and look-ups of the spec, on a tiny synthetic FT-3185 document."""
import copy
import json
from pathlib import Path

import pytest

import jayt
from support import ft3185_wire


@pytest.fixture()
def doc():
    return jayt.export(ft3185_wire(), lossless=True)


def test_channels_set_makes_a_channel_and_does_not_touch_the_input(doc):
    before = copy.deepcopy(doc)
    out = jayt.channels_set(doc, 0, {"freq_hz": 145500000, "mode": "FM", "name": "TEST"})
    assert doc == before
    assert out["created"] is True and sorted(out["changed"]) == ["freq_hz", "name"]
    assert (out["list"], out["slot"]) == ("channels", 0)
    entry = out["document"]["channels"][0]
    assert entry["freq_hz"] == 145500000 and entry["name"] == "TEST" and entry["slot"] == 0
    again = jayt.channels_set(out["document"], 0, {"name": "NEXT"})
    assert again["created"] is False and again["changed"] == ["name"]


def test_channels_get_all_or_some(doc):
    edited = jayt.channels_set(doc, 3, {"freq_hz": 145500000, "mode": "FM"})["document"]
    got = jayt.channels_get(edited)
    assert got["count"] == 1 and got["radio"] == "FT-3185" and got["list"] == "channels"
    assert jayt.channels_get(edited, slots=[3])["entries"][0]["slot"] == 3
    assert jayt.channels_get(edited, "pms")["count"] == 0
    assert jayt.channels_get(edited, slots=iter([3]))["count"] == 1
    with pytest.raises(jayt.JaytError) as e:
        jayt.channels_get(edited, slots=[99])
    assert e.value.kind == "request"
    with pytest.raises(jayt.JaytError):
        jayt.channels_get(edited, "nope")
    with pytest.raises(jayt.JaytError) as e:
        jayt.channels_get(edited, slots=["a"])  # type: ignore[list-item]
    assert e.value.kind == "request"


def test_channel_lists_and_edits_of_every_kind_of_list(doc):
    lists = {l["list"]: l for l in jayt.channel_lists("ft3185")["lists"]}
    assert set(lists) == {"channels", "pms", "special.wx", "home", "vfo", "pmg.channels"}
    assert lists["channels"]["create"] is True and lists["channels"]["delete"] is True
    assert lists["special.wx"] == {"list": "special.wx", "address": "position", "fixed_size": 10, "create": False, "delete": False}
    assert lists["home"]["address"] == "index" and lists["home"]["delete"] is False
    ftx1 = {l["list"]: l for l in jayt.channel_lists("ftx1")["lists"]}
    assert ftx1["band_stack.vfo_b"]["fixed_size"] == 45 and ftx1["special.emg"]["delete"] is True
    with pytest.raises(jayt.JaytError) as e:
        jayt.channel_lists("FT-3185")
    assert e.value.kind == "request"
    # a fixed list: entries are changed in place, by their index or position, and never removed
    out = jayt.channels_set(doc, 0, {"step": "25k"}, "home")
    assert out["list"] == "home" and out["created"] is False and out["changed"] == ["step"]
    assert jayt.channels_get(out["document"], "home", [0])["entries"][0]["step"] == "25k"
    wx = jayt.channels_set(doc, 2, {"name": "WXTWO"}, "special.wx")["document"]
    assert wx["special"]["wx"][2]["name"] == "WXTWO"
    assert jayt.channels_get(wx, "special.wx", [2])["entries"][0]["number"] == "WX-3"
    with pytest.raises(jayt.JaytError) as e:
        jayt.channels_delete(doc, [0], "home")
    assert e.value.kind == "request" and "cannot be removed" in str(e.value)
    with pytest.raises(jayt.JaytError):
        jayt.channels_set(doc, 0, {"index": 1}, "vfo")


def test_channels_delete(doc):
    edited = jayt.channels_set(doc, 3, {"freq_hz": 145500000, "mode": "FM"})["document"]
    out = jayt.channels_delete(edited, [3])
    assert out["removed"] == 1 and out["slots"] == [3] and out["document"]["channels"] == []
    assert len(edited["channels"]) == 1
    with pytest.raises(jayt.JaytError) as e:
        jayt.channels_delete(edited, [4])
    assert e.value.kind == "request"


def test_channels_set_refusals(doc):
    with pytest.raises(jayt.JaytError) as e:
        jayt.channels_set(doc, 0, {"slot": 1})
    assert e.value.kind == "request" and "address" in str(e.value)
    with pytest.raises(jayt.JaytError) as e:
        jayt.channels_set(doc, 0, [1])  # type: ignore[arg-type]
    assert e.value.kind == "request"
    with pytest.raises(jayt.JaytError):
        jayt.channels_set(doc, 0, {"freq_hz": "not a number"})


def test_settings_get_and_set(doc):
    everything = jayt.settings_get(doc)
    assert everything["setting"] is None and "apo" in everything["value"] and everything["radio"] == "FT-3185"
    one = jayt.settings_get(doc, "apo")
    assert one["setting"] == "apo" and isinstance(one["value"], str)
    other = "OFF" if one["value"] != "OFF" else "3.0H"
    before = copy.deepcopy(doc)
    out = jayt.settings_set(doc, "apo", other)
    assert doc == before
    assert out["old"] == one["value"] and out["new"] == other
    assert out["document"]["settings"]["apo"] == other
    with pytest.raises(jayt.JaytError) as e:
        jayt.settings_get(doc, "no_such_setting")
    assert e.value.kind == "request" and "below settings" in str(e.value)
    with pytest.raises(jayt.JaytError):
        jayt.settings_set(doc, "apo", 9999)  # a number that is no code of the item
    with pytest.raises(jayt.JaytError):
        jayt.settings_set(doc, "apo", True)  # another kind
    # a number that is a code of the item is stored as the canonical name
    coded = jayt.settings_set(doc, "apo", 5)
    assert isinstance(coded["document"]["settings"]["apo"], str)


def test_an_edited_document_builds_a_valid_file(doc):
    edited = jayt.channels_set(doc, 1, {"freq_hz": 145500000, "mode": "FM", "name": "EDIT"})["document"]
    built = jayt.build(edited, template=ft3185_wire())
    assert jayt.check(built["data"])["ok"] is True
    assert jayt.channels_get(jayt.export(built["data"]))["entries"][0]["name"] == "EDIT"


def test_dict_lookup_and_search():
    hit = jayt.dict_lookup("FA", 1)
    assert hit["count"] == 1 and set(hit["entries"][0]) == {"dictionary", "section", "entry"}
    assert jayt.dict_lookup("FA")["count"] >= 1
    search = jayt.dict_search("apo")
    assert search["total"] >= search["shown"] >= 1 and "hits" in search
    assert jayt.dict_search("apo", 1)["shown"] == 1
    assert jayt.dict_search("apo", 0)["shown"] == 1  # clamped to 1..200
    assert jayt.dict_search("apo", 10**9)["shown"] <= 200
    with pytest.raises(jayt.JaytError) as e:
        jayt.dict_lookup("")
    assert e.value.kind == "request"
    with pytest.raises(jayt.JaytError):
        jayt.dict_search("   ")


def test_cat_describe_tones_and_spec_version():
    assert jayt.cat_describe("FA")["code"] == "FA"
    with pytest.raises(jayt.JaytError):
        jayt.cat_describe("FA", "no such radio")
    assert jayt.tones("FTX-1") and jayt.tones()
    v = jayt.spec_version()
    assert v["spec_version"] and v["radios"] == ["FTX-1", "FT-3185"]


def test_link_settings_come_from_the_spec():
    ftx1 = jayt.link_settings("ftx1")
    assert ftx1["default_baud"] in ftx1["allowed_bauds"] and ftx1["parity"] == "none"
    ft = jayt.link_settings("ft3185")
    assert ft["radio_name"] == "FT-3185" and ft["flow_control"] in ("none", "software", "hardware")
    with pytest.raises(jayt.JaytError) as e:
        jayt.link_settings("ft991")
    assert e.value.kind == "request"


def test_link_settings_usb_ids_come_from_the_dictionary():
    dictionaries = Path(__file__).resolve().parents[4] / "spec" / "dictionary"
    for radio in ("ftx1", "ft3185"):
        text = (dictionaries / f"protocol_{radio}.json").read_text(encoding="utf-8")
        transport = json.loads(text)["link"]["transport"]
        want = {"vid": int(transport["vid"], 16), "pid": int(transport["pid"], 16)}
        assert jayt.link_settings(radio)["usb_ids"] == want


def test_classify_ports_is_pure_and_uses_the_spec():
    ports = [
        {"name": "/dev/ttyUSB0", "kind": "usb", "vid": 0x10C4, "pid": 0xEA70, "interface": 0},
        {"name": "/dev/ttyUSB1", "kind": "usb", "vid": 0x10C4, "pid": 0xEA70, "interface": 1},
        {"name": "/dev/ttyUSB2", "kind": "usb", "vid": 0x10C4, "pid": 0xEA70},
        {"name": "/dev/ttyS0", "kind": "pci"},
        {"name": "/dev/rfcomm0", "kind": "bluetooth"},
        {"name": "COM9", "vid": 0x0403, "pid": 0x6001, "manufacturer": "FTDI", "product": "FT232R"},
    ]
    out = {p["name"]: p for p in jayt.classify_ports(ports)}
    assert out["/dev/ttyUSB0"]["class"] == "candidate" and out["/dev/ttyUSB0"]["offered"] is True
    assert out["/dev/ttyUSB0"]["radio"] == "ftx1" and "programming port" in out["/dev/ttyUSB0"]["role_text"]
    assert out["/dev/ttyUSB1"]["class"] == "not_programming" and out["/dev/ttyUSB1"]["offered"] is False
    assert out["/dev/ttyUSB2"]["class"] == "interface_unknown" and out["/dev/ttyUSB2"]["offered"] is True
    assert out["/dev/ttyS0"]["class"] == "other" and out["/dev/ttyS0"]["radio"] is None
    assert out["/dev/rfcomm0"]["kind"] == "bluetooth"
    assert out["COM9"]["kind"] == "unknown" and out["COM9"]["manufacturer"] == "FTDI"
    assert jayt.classify_ports([]) == []
    # on macOS only the callout device of a pair is listed
    twins = jayt.classify_ports([{"name": "/dev/cu.X", "kind": "usb"}, {"name": "/dev/tty.X", "kind": "usb"}])
    assert [p["name"] for p in twins] == ["/dev/cu.X"]
    for bad in ("x", [1], [{"kind": "usb"}]):
        with pytest.raises(jayt.JaytError) as e:
            jayt.classify_ports(bad)  # type: ignore[arg-type]
        assert e.value.kind == "request"
