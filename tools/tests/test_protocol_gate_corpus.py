"""Unit tier for tools/protocol_gate_corpus.py: the differential corpus of the protocol gate is deterministic and its recorded
decisions are the reference gate's. (The Rust side replays the file: crates/jayt-core/tests/protocol.rs.)"""
import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import protocol_gate as pg  # noqa: E402
import protocol_gate_corpus as pgc  # noqa: E402


def test_corpus_is_deterministic_and_well_formed():
    first = pgc.generate()
    assert pgc.generate() == first
    doc = json.loads(first.decode('utf-8'))
    assert doc['seed'] == pgc.SEED
    assert len(doc['ftx1']['frames']) >= 3000 and len(doc['ft3185']['frames']) >= 1000
    for radio in ('ftx1', 'ft3185'):
        n = len(doc[radio]['configs'])
        for f in doc[radio]['frames']:
            assert len(f['admit']) == n
            bytes.fromhex(f['hex'])


def test_recorded_decisions_are_the_reference_gates():
    doc = json.loads(pgc.generate().decode('utf-8'))
    size = 6356
    for radio in ('ftx1', 'ft3185'):
        gates = [pg.Gate.load(radio, c['path'], frozenset(c['opt_ins']), pgc.target_image(size) if c['target'] else None)
                 for c in doc[radio]['configs']]
        for f in doc[radio]['frames'][::37]:
            frame = bytes.fromhex(f['hex'])
            for g, expected in zip(gates, f['admit']):
                try:
                    got = g.check(frame)
                except pg.Refused:
                    got = None
                assert got == expected
    # the corpus reaches the admitted forms of both radios, not only refusals
    assert any(a for f in doc['ftx1']['frames'] for a in f['admit'])
    assert any(a == 'W2' for f in doc['ft3185']['frames'] for a in f['admit'])
