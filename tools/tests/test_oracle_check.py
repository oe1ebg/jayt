"""tools/oracle_check.py with stand-in decoders: what counts as agreement, what fails, what is skipped."""
import json
import pathlib
import sys

import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import oracle_check as oc  # noqa: E402

# A stand-in decoder: writes the document stored next to the input (<input>.<side>) to the -o path.
DECODER = (
    "import pathlib, shutil, sys\n"
    "side, src, out = sys.argv[1], pathlib.Path(sys.argv[2]), sys.argv[sys.argv.index('-o') + 1]\n"
    "doc = src.with_name(src.name + '.' + side)\n"
    "if not doc.exists(): sys.exit('cannot decode')\n"
    "shutil.copy(doc, out)\n")


@pytest.fixture
def corpus(tmp_path):
    files = tmp_path / "files"
    files.mkdir()
    decoder = tmp_path / "decoder.py"
    decoder.write_text(DECODER, encoding="utf-8")
    return files, [sys.executable, str(decoder), "oracle"], [sys.executable, str(decoder), "jayt"]


def add(files, name, oracle, jayt):
    (files / name).write_bytes(b"synthetic")
    if oracle is not None:
        (files / (name + ".oracle")).write_text(oracle, encoding="utf-8")
    if jayt is not None:
        (files / (name + ".jayt")).write_text(json.dumps(jayt), encoding="utf-8")


def run(corpus):
    files, oracle, jayt = corpus
    return oc.check(oracle, jayt, files=files, export=())


def test_agreement_after_normalisation(corpus):
    files = corpus[0]
    # YAML integer keys, 1 vs true, the oracle's format name and differently compressed blobs all agree
    add(files, "synthetic_ftx1_adms_basic.FTX-1",
        "source: {format: ftx-1}\nchannels: [{slot: 1, freq_hz: 433500000, skip: 1}]\ncomments: {1: {text: a}}\n"
        "vendor: {pad: {b64z: AAA, length: 4}}\n",
        {"source": {"format": "ftx1_adms"}, "channels": [{"slot": 1, "freq_hz": 433500000, "skip": True}],
         "comments": {"1": {"text": "a"}}, "vendor": {"pad": {"b64z": "BBB", "length": 4}}})
    code, lines = run(corpus)
    assert code == 0, lines
    assert lines[-1] == "oracle check: 1 compared, 0 not decoded by the oracle, all agree"


def test_a_value_difference_fails(corpus):
    files = corpus[0]
    add(files, "synthetic_ft3185_image_basic.bin", "channels: [{slot: 1, dcs: '023'}]\n",
        {"channels": [{"slot": 1, "dcs": "025"}]})
    code, lines = run(corpus)
    assert code == 1
    assert '  /channels/0/dcs: oracle "023", jayt "025"' in lines


def test_missing_fields_and_lengths_are_reported(corpus):
    files = corpus[0]
    add(files, "synthetic_ftx1_rt_values.FTX1", "a: 1\nlist: [1, 2]\n", {"b": 1, "list": [1]})
    code, lines = run(corpus)
    assert code == 1
    text = "\n".join(lines)
    assert "/a: only in the oracle" in text and "/b: only in jayt" in text and "/list: 2 entries in the oracle, 1 in jayt" in text


def test_inputs_the_oracle_cannot_decode_are_skipped_but_jayt_failures_fail(corpus):
    files = corpus[0]
    add(files, "synthetic_ftx1_image_basic.bin", None, {"x": 1})
    add(files, "synthetic_ftx1_sd_memlist.dat", "x: 1\n", None)
    code, lines = run(corpus)
    assert code == 1
    assert "synthetic_ftx1_sd_memlist.dat: jayt could not decode a file the oracle decodes" in lines
    assert lines[-1].startswith("oracle check: 1 compared, 1 not decoded by the oracle")


def test_nothing_decoded_by_the_oracle_is_an_error(corpus):
    files = corpus[0]
    add(files, "synthetic_ftx1_image_basic.bin", None, {"x": 1})
    code, _ = run(corpus)
    assert code == 2


def test_only_synthetic_inputs_and_country(corpus):
    files = corpus[0]
    add(files, "real_radio.FTX-1", "x: 1\n", {"x": 2})
    add(files, "synthetic_ftx1_adms_country_uk.FTX-1", "x: 1\n", {"x": 1})
    code, lines = run(corpus)
    assert code == 0, lines
    assert oc.country_of("synthetic_ftx1_adms_country_uk") == "UK" and oc.country_of("synthetic_ftx1_rt_values") is None


def test_main_needs_the_decoder_variable(tmp_path, capsys, monkeypatch):
    monkeypatch.delenv("JAYT_ORACLE_DECODE", raising=False)
    assert oc.main(["--oracle", str(tmp_path)]) == 2
    monkeypatch.setenv("JAYT_ORACLE_DECODE", "../outside.py")
    assert oc.main(["--oracle", str(tmp_path)]) == 2
    monkeypatch.setenv("JAYT_ORACLE_DECODE", "missing.py")
    assert oc.main(["--oracle", str(tmp_path)]) == 2
    assert "set JAYT_ORACLE_DECODE" in capsys.readouterr().out
