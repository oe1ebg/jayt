"""Unit tier: branch completeness of tools/protocol_gate.py (SPEC R22: 100 % of the gate branches).
Synthetic protocol documents exercise the branches the shipped spec data never takes."""
import json
import pathlib
import sys

import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import protocol_gate as pg  # noqa: E402
from protocol_gate import Gate, Refused  # noqa: E402

NONE = frozenset()


def write_spec(tmp_path, monkeypatch, entries=(), deny=(), opt_ins=None):
    doc = {'read_allowlist': list(entries), 'write_set': [], 'deny': list(deny)}
    if opt_ins is not None:
        doc['opt_ins'] = opt_ins
    (tmp_path / 'protocol_t.json').write_text(json.dumps(doc), encoding='utf-8')
    monkeypatch.setattr(pg, 'SPEC_DIR', tmp_path)


def clone_frame(addr, data):
    body = bytes([0x52, len(data) + 3]) + addr.to_bytes(2, 'big') + data
    return body + bytes([sum(body) & 0xFF])


def clone_entry(equals_target):
    return {'id': 'C1', 'match': {'kind': 'clone_data', 'max_len': 8, 'image_size': 64,
                                  'equals_target': equals_target, 'forbidden': []}}


def test_radio_key_from_program_key_numbering():
    item = {'key': 'k', 'numbering': {'radio': 'program_key', 'program_key': '01-02-03'}}
    assert pg._radio_key(item) == '01-02-03'
    assert pg._radio_key({'key': 'k', 'numbering': {'radio': 'sequential'}}) == 'k'
    assert pg._radio_key({'key': 'k', 'radio': {'key': 'r'}}) == 'r'


def test_value_checker_enum_with_non_int_codes_cannot_be_validated():
    item = {'radio': {'cat_width': 2}, 'value': {'type': 'enum', 'values': [{'code': 'A'}]}}
    assert pg._value_checker(item) is None


def test_value_checker_text_with_other_charset_cannot_be_validated():
    item = {'radio': {'cat_width': 4}, 'value': {'type': 'text', 'charset': 'utf-8'}}
    assert pg._value_checker(item) is None


def test_compile_refuses_unknown_match_kind():
    with pytest.raises(ValueError, match='unknown match kind'):
        pg._compile({'kind': 'nonsense'}, NONE, None, {})


def test_clone_data_without_equals_target_admits_any_data_in_range(tmp_path, monkeypatch):
    write_spec(tmp_path, monkeypatch, entries=[clone_entry(False)])
    gate = Gate.load('t')
    assert gate.check(clone_frame(4, b'\x01\x02')) == 'C1'
    with pytest.raises(Refused):
        gate.check(clone_frame(63, b'\x01\x02'))          # beyond the image


def test_clone_data_equals_target_needs_a_matching_target(tmp_path, monkeypatch):
    write_spec(tmp_path, monkeypatch, entries=[clone_entry(True)])
    frame = clone_frame(4, b'\x01\x02')
    with pytest.raises(Refused):
        Gate.load('t').check(frame)                       # no target
    with pytest.raises(Refused):
        Gate.load('t', target=bytes(10)).check(frame)     # wrong size
    target = bytearray(64)
    target[4:6] = b'\x01\x02'
    assert Gate.load('t', target=target).check(frame) == 'C1'


def test_load_refuses_entry_naming_an_undeclared_opt_in(tmp_path, monkeypatch):
    entry = {'id': 'X1', 'opt_in': 'ghost', 'match': {'kind': 'literal', 'frames': ['A;']}}
    write_spec(tmp_path, monkeypatch, entries=[entry], opt_ins=[{'key': 'real'}])
    with pytest.raises(ValueError, match='undeclared opt-in'):
        Gate.load('t')


def test_load_refuses_deny_entry_of_an_unsupported_kind(tmp_path, monkeypatch):
    allow = {'id': 'A1', 'match': {'kind': 'literal', 'frames': ['A;']}}
    deny = {'id': 'D1', 'match': {'kind': 'clone_data', 'max_len': 1, 'image_size': 1,
                                  'equals_target': False, 'forbidden': []}}
    write_spec(tmp_path, monkeypatch, entries=[allow], deny=[deny])
    with pytest.raises(ValueError, match='unsupported match kind'):
        Gate.load('t')
