"""Tests of the protocol corpus conformance/protocol/ (SPEC R8, R22) and of tools/protocol_fixtures.py.

Unit tier: the corpus is what the generator makes, every transcript validates, every host frame is admitted by the gate of its path
and opt-ins, no PS9 follows a missing acknowledgement, the outcomes are the expected ones, the small transcripts replay through the
reference host, the frame fixtures agree with the builders. Integration tier: every transcript is replayed through the host against
a scripted radio, and re-run against the fake radio to prove the corpus and the fakes still agree."""
import copy
import json
import pathlib
import shutil
import sys

import pytest
from jsonschema import Draft202012Validator

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import fake_radio as fr  # noqa: E402
import protocol_fixtures as pf  # noqa: E402
import protocol_gate as pg  # noqa: E402
import protocol_host as ph  # noqa: E402
import spec_check  # noqa: E402
from protocol_frames import Ft3185Spec, Ftx1Spec  # noqa: E402

REAL = pathlib.Path(__file__).resolve().parents[2]
PDIR = REAL / 'conformance' / 'protocol'
SP, FT = Ftx1Spec(), Ft3185Spec()

# What each scenario must end with, written out here and not read from the corpus.
EXPECTED = {
    'ftx1_read_ok': ('completed', None), 'ftx1_read_cat_settings': ('completed', None), 'ftx1_read_p105': ('completed', None),
    'ftx1_read_p105_gated': ('refused', 'not_admitted'), 'ftx1_read_resync': ('completed', None),
    'ftx1_read_wrong_radio': ('aborted', 'wrong_radio'), 'ftx1_read_no_answer': ('aborted', 'no_answer'),
    'ftx1_read_block_timeout': ('aborted', 'block_timeout'), 'ftx1_read_short_answer': ('aborted', 'block_echo'),
    'ftx1_read_bad_checksum': ('aborted', 'block_bcc'),
    'ftx1_write_dry_run': ('dry_run', None), 'ftx1_write_ok': ('completed', None), 'ftx1_write_cat_settings': ('completed', None),
    'ftx1_write_force_unchanged': ('completed', None), 'ftx1_write_rt_extra': ('completed', None),
    'ftx1_write_no_ack': ('aborted', 'no_ack'), 'ftx1_write_disconnect': ('aborted', 'disconnect'),
    'ftx1_write_restart_timeout': ('aborted', 'restart_timeout'), 'ftx1_write_readback_differs': ('written_different', None),
    'ftx1_write_refused_model': ('refused', 'model_mismatch'), 'ftx1_write_refused_firmware': ('refused', 'firmware_too_old'),
    'ftx1_write_refused_firmware_mismatch': ('refused', 'firmware_mismatch'),
    'ftx1_write_refused_backup_dir_missing': ('refused', 'backup_dir_missing'),
    'ftx1_write_refused_link_change': ('refused', 'link_change'),
    'ft3185_read_ok': ('completed', None), 'ft3185_read_bad_checksum': ('aborted', 'bad_checksum'),
    'ft3185_read_truncated': ('aborted', 'truncated'), 'ft3185_read_write_mode_request': ('aborted', 'unexpected_frame'),
    'ft3185_read_start_repeat': ('completed', None), 'ft3185_write_start_repeat': ('completed', None),
    'ft3185_write_ok': ('completed', None), 'ft3185_write_request_in_gap': ('aborted', 'request_in_gap'),
    'ft3185_write_still_transmit': ('aborted', 'radio_in_transmit_mode'), 'ft3185_write_disconnect': ('aborted', 'disconnect'),
    'ft3185_write_refused_model': ('refused', 'wrong_model'),
}
SCHEMA = json.loads((REAL / 'spec' / 'schema' / 'protocol_transcript.schema.json').read_text(encoding='utf-8'))
VALIDATOR = Draft202012Validator(SCHEMA)


def load(name):
    return json.loads((PDIR / (name + '.transcript.json')).read_text(encoding='utf-8'))


DOCS = {n: load(n) for n in EXPECTED}


def host_events(doc):
    return [e for e in doc['events'] if e['dir'] == 'h2r']


# ---------------------------------------------------------------- the corpus
def test_the_corpus_has_exactly_the_expected_scenarios():
    on_disk = {p.name[:-len('.transcript.json')] for p in PDIR.glob('*.transcript.json')}
    assert on_disk == set(EXPECTED) == {s['scenario'] for s in pf.all_scenarios()}
    assert len(on_disk) <= 35


def test_the_corpus_is_what_the_generator_makes():
    import make_fixtures as mf
    fresh = pf.generate(mf.Dictionary())
    for rel, data in fresh.items():
        assert (REAL / 'conformance' / rel).read_bytes() == data, rel
    on_disk = {p.relative_to(REAL / 'conformance').as_posix() for p in PDIR.rglob('*') if p.is_file()}
    assert on_disk == set(fresh)


def test_generation_is_deterministic():
    import make_fixtures as mf
    sc = next(s for s in pf.all_scenarios() if s['scenario'] == 'ft3185_write_ok')
    pool = pf.ft3185_images()
    assert pf.dump_transcript(pf.build_transcript(sc, pool)) == pf.dump_transcript(pf.build_transcript(sc, pool))
    assert pf.frame_fixtures() == pf.frame_fixtures()
    assert mf  # generate() is covered above


@pytest.mark.parametrize('name', sorted(EXPECTED))
def test_transcript_validates_and_names_itself(name):
    doc = DOCS[name]
    errs = [e.message for e in VALIDATOR.iter_errors(doc)]
    assert errs == []
    assert doc['scenario'] == name and doc['radio'] == name.split('_')[0]
    assert set(doc['opt_ins']) <= {o['key'] for o in SP.doc['opt_ins']}
    pf.load_images(doc['images'])                                        # files exist, digests agree, derivations resolve


def test_the_schema_lists_the_reasons_of_the_host():
    enum = SCHEMA['$defs']['outcome']['properties']['reason']['anyOf'][1]['enum']
    assert enum == ph.REASONS


def test_events_are_one_per_line_and_blocks_are_not_repeated_as_hex():
    for name, doc in DOCS.items():
        text = (PDIR / (name + '.transcript.json')).read_text(encoding='utf-8')
        assert text.count('\n    {"dir"') == len(doc['events'])
        assert all(len(e.get('hex', '')) <= 2 * 1036 for e in doc['events'])
    ok = DOCS['ftx1_write_ok']
    assert sum('block' in e for e in ok['events']) >= 126 + 3 and sum(len(e.get('hex', '')) > 200 for e in ok['events']) <= 2


# ---------------------------------------------------------------- outcomes
@pytest.mark.parametrize('name', sorted(EXPECTED))
def test_outcome_is_the_expected_one(name):
    out = DOCS[name]['outcome']
    assert (out['status'], out['reason']) == EXPECTED[name]


def test_completed_reads_return_the_radio_image_and_writes_end_with_the_target():
    for name in ('ftx1_read_ok', 'ft3185_read_ok'):
        out = DOCS[name]['outcome']
        images = pf.load_images(DOCS[name]['images'])
        radio = DOCS[name]['radio_config']
        assert out['radio_image_sha256'] == pf.sha256(pf.apply_patches(images[radio['image']], radio.get('patches', [])))
    assert DOCS['ftx1_read_ok']['outcome']['image_sha256'] == DOCS['ftx1_read_ok']['outcome']['radio_image_sha256']
    w = DOCS['ft3185_write_ok']
    images = pf.load_images(w['images'])
    got = bytearray(images['base'])
    for e in pf.decode_events(w['events'], images):                    # apply the host data frames to the radio's image
        if e['dir'] == 'h2r' and e['data'][0] == 0x52:
            a = int.from_bytes(e['data'][2:4], 'big')
            got[a:a + len(e['data']) - 5] = e['data'][4:-1]
    assert pf.sha256(got) == w['outcome']['radio_image_sha256']
    assert bytes(got[:16]) == images['target'][:16] and bytes(got[48:]) == images['target'][48:]
    f = DOCS['ftx1_write_force_unchanged']
    assert f['outcome']['radio_image_sha256'] != f['images']['base']['sha256']      # the radio-owned bit went away at PS9
    assert DOCS['ftx1_write_ok']['outcome']['details']['blocks_written'] == 4


# ---------------------------------------------------------------- safety properties of every transcript
def gate_for(doc, images):
    target = images['target'] if doc['radio'] == 'ft3185' and doc['path'] == 'write' else None
    return pg.Gate.load(doc['radio'], doc['path'], frozenset(doc['opt_ins']), target)


@pytest.mark.parametrize('name', sorted(EXPECTED))
def test_every_host_frame_is_admitted_by_the_gate_of_its_path_and_opt_ins(name):
    doc = DOCS[name]
    images = pf.load_images(doc['images'])
    gate = gate_for(doc, images)
    for ev in pf.decode_events(doc['events'], images):
        if ev['dir'] == 'h2r':
            assert gate.check(ev['data']) == ev['entry'], (ev['label'], ev['data'][:16].hex())


@pytest.mark.parametrize('name', sorted(n for n in EXPECTED if DOCS[n]['opt_ins']))
def test_a_stricter_gate_would_refuse_what_needs_an_opt_in(name):
    """The opt-ins of a transcript are needed: with none, a frame that came from an opt-in entry is refused."""
    doc = DOCS[name]
    images = pf.load_images(doc['images'])
    plain = pg.Gate.load('ftx1', doc['path'])
    refused = 0
    for ev in pf.decode_events(doc['events'], images):
        if ev['dir'] == 'h2r':
            try:
                plain.check(ev['data'])
            except pg.Refused:
                refused += 1
    assert refused >= 1


def ack_follows(events, i):
    return i + 1 < len(events) and events[i + 1]['dir'] == 'r2h' and 'data' in events[i + 1] and SP.is_a0w_ack(events[i + 1]['data'])


@pytest.mark.parametrize('name', sorted(n for n in EXPECTED if n.startswith('ftx1')))
def test_ps9_is_never_sent_after_a_missing_acknowledgement(name):
    doc = DOCS[name]
    events = pf.decode_events(doc['events'], pf.load_images(doc['images']))
    unacked = False
    for i, ev in enumerate(events):
        if ev['dir'] == 'h2r' and ev['data'].startswith(SP.a0w):
            unacked = unacked or not ack_follows(events, i)
        if ev['dir'] == 'h2r' and ev['data'] == SP.ps9:
            assert not unacked, 'PS9 after a block without a valid acknowledgement'
    if EXPECTED[name][1] in ('no_ack', 'disconnect'):
        assert not any(e['dir'] == 'h2r' and e['data'] == SP.ps9 for e in events)
        assert not ack_follows(events, max(i for i, e in enumerate(events) if e['dir'] == 'h2r' and e['data'].startswith(SP.a0w)))


@pytest.mark.parametrize('name', sorted(n for n in EXPECTED if EXPECTED[n][0] == 'refused' and 'write' in n))
def test_a_refused_write_sends_no_write_frame(name):
    doc = DOCS[name]
    proto = json.loads((REAL / 'spec' / 'dictionary' / ('protocol_%s.json' % doc['radio'])).read_text(encoding='utf-8'))
    write_only = {e['id'] for e in proto['write_set']} - {e['id'] for e in proto['read_allowlist']}
    assert not [e for e in host_events(doc) if e.get('entry') in write_only]
    if doc['radio'] == 'ft3185' or 'model' in name or 'firmware' in name:   # includes firmware_mismatch
        assert not any(e.get('block', {}).get('frame') == 'a0r_answer' for e in doc['events'])   # refused before the backup
    if name.endswith(('backup_dir_missing', 'link_change', 'wrong_model')):
        assert [e for e in doc['events'] if e['dir'] == 'h2r'] == []


def test_the_dry_run_sends_nothing_and_the_gated_p105_read_stops_before_the_p105_frame():
    assert DOCS['ftx1_write_dry_run']['events'] == []
    ev = host_events(DOCS['ftx1_read_p105_gated'])
    assert ev and all(e['label'] != 'P1 05 read' for e in ev)
    assert [e['label'] for e in host_events(DOCS['ftx1_read_p105'])].count('P1 05 read') == 10


def test_clone_frames_the_host_must_not_answer_are_not_answered():
    for name, host_frames in (('ft3185_read_bad_checksum', 5), ('ft3185_read_write_mode_request', 1), ('ft3185_write_request_in_gap', 10),
                              ('ft3185_write_still_transmit', 1)):
        evs = DOCS[name]['events']
        assert sum(e['dir'] == 'h2r' for e in evs) == host_frames and evs[-1]['dir'] == 'r2h', name
    doc = DOCS['ft3185_write_ok']
    reqs = [e for e in pf.decode_events(doc['events'], pf.load_images(doc['images'])) if e['dir'] == 'r2h' and e['data'][:1] == b'\x52']
    assert len(reqs) == 203 and not any(FT.touches_gap(int.from_bytes(r['data'][2:4], 'big'), r['data'][4]) for r in reqs)
    assert {r['data'][4] for r in reqs} == {32, 16, 5, 7, 24}


def test_the_resync_transcript_shows_a_stray_and_a_late_answer():
    labels = [e['label'] for e in DOCS['ftx1_read_resync']['events'] if e['dir'] == 'r2h']
    assert 'stray' in labels and 'EX answer (late)' in labels and 'error ?;' in labels
    out = DOCS['ftx1_read_resync']['outcome']['details']['ex']
    assert out['01-02-03'] is None and out['01-01-01'] is not None and out['04-02-05'] is not None


def test_the_restart_transcript_has_a_stray_question_mark_after_ps9():
    evs = DOCS['ftx1_write_ok']['events']
    i = next(i for i, e in enumerate(evs) if e['label'] == 'PS9')
    assert [e['label'] for e in evs[i + 1:i + 4]] == ['restart probe VE0', 'stray ?;', 'VE answer']


# ---------------------------------------------------------------- replay
def run_replay(name):
    doc = DOCS[name]
    trace, outcome, radio, expected = pf.replay(doc)
    assert pf.canonical(trace) == pf.canonical(expected), name
    assert (outcome.status, outcome.reason) == EXPECTED[name]
    want = doc['outcome']
    assert (pf.sha256(outcome.image) if outcome.image is not None else None) == want['image_sha256']
    assert pf._plain(outcome.details) == want['details']
    assert pf.digests(trace) == doc['frames_sha256']
    return radio


SMALL = sorted(n for n in EXPECTED if len(DOCS[n]['events']) <= 60)


@pytest.mark.parametrize('name', SMALL)
def test_small_transcripts_replay_byte_for_byte(name):
    run_replay(name)


@pytest.mark.integration
@pytest.mark.parametrize('name', sorted(EXPECTED))
def test_every_transcript_replays_byte_for_byte_through_the_reference_host(name):
    radio = run_replay(name)
    assert radio.i == len(radio.events) or radio.events[radio.i]['dir'] == 'r2h'      # every host event was sent


@pytest.mark.integration
@pytest.mark.parametrize('name', sorted(EXPECTED))
def test_every_transcript_is_reproduced_by_the_fake_radio(name):
    sc = next(s for s in pf.all_scenarios() if s['scenario'] == name)
    pool = pf.ftx1_images(__import__('make_fixtures').Dictionary()) if sc['radio'] == 'ftx1' else pf.ft3185_images()
    assert json.loads(pf.dump_transcript(pf.build_transcript(sc, pool))) == DOCS[name]


def test_a_host_that_deviates_from_the_transcript_is_caught():
    doc = copy.deepcopy(DOCS['ft3185_read_ok'])
    doc['events'][1] = dict(doc['events'][1], hex='06 01 08')           # the transcript expects another acknowledgement
    with pytest.raises(pf.ReplayMismatch):
        pf.replay(doc)
    doc = copy.deepcopy(DOCS['ftx1_read_wrong_radio'])
    doc['events'][1]['hex'] = doc['events'][1]['hex'].replace('30 38 34 30', '30 38 34 31')   # a different radio id: still aborts
    trace, outcome, _r, _e = pf.replay(doc)
    assert outcome.reason == 'wrong_radio'
    doc = copy.deepcopy(DOCS['ftx1_read_wrong_radio'])
    doc['events'] = doc['events'][:1]                                    # the host sends a frame the transcript does not expect
    with pytest.raises(pf.ReplayMismatch):
        pf.replay(doc)


# ---------------------------------------------------------------- frame fixtures
FACT_EXAMPLES = {      # the byte-exact examples of the protocol facts (key 0x30)
    'a0r_request@0': '41 30 52 30 30 30 30 34 30 e7 3b',
    'a0r_request@70d6': '41 30 52 30 30 a0 06 34 30 2d 3b',
    'a0w_answer': '41 30 57 30 36 2e 3b',
    'a1_request': '41 31 72 3b', 'a2_request': '41 32 73 3b',
    'start': '53 03 00 56', 'end': '45 01 46', 'ack': '06 01 07',
    'data': '54 08 00 30 00 01 02 03 04 96', 'request': '52 04 00 30 20 a6', 'host_data': '52 08 00 30 00 01 02 03 04 94',
}


def fixture_frames():
    return json.loads((PDIR / 'frames.json').read_text(encoding='utf-8'))['frames']


def test_frame_fixtures_contain_the_documented_examples():
    have = {}
    for f in fixture_frames():
        k = f['kind']
        if k == 'a0r_request':
            k += '@%x' % f['fields']['address']
        if f['valid']:
            have.setdefault(k, f['hex'])
    for k, hexed in FACT_EXAMPLES.items():
        assert have[k] == hexed, k


def test_frame_fixtures_validate_and_agree_with_the_gate_and_the_checksum_rule():
    schema = json.loads((REAL / 'spec' / 'schema' / 'protocol_frames.schema.json').read_text(encoding='utf-8'))
    doc = {'frames': fixture_frames()}
    assert [e.message for e in Draft202012Validator(schema).iter_errors(doc)] == []
    for f in fixture_frames():
        raw = bytes.fromhex(f['hex'])
        if f['radio'] == 'ftx1':
            gates = {p: pg.Gate.load('ftx1', p) for p in ('read', 'write')}
        else:
            target = bytearray(FT.image_size)
            if f['kind'] == 'host_data':
                target[f['fields']['address']:f['fields']['address'] + f['fields']['length']] = raw[4:-1]
            gates = {p: pg.Gate.load('ft3185', p, target=bytes(target) if p == 'write' else None) for p in ('read', 'write')}
        for path, g in gates.items():
            want = f['gate'][path]
            try:
                got = g.check(raw)
            except pg.Refused:
                got = None
            assert got == want, (f['radio'], f['kind'], path)
        if f['radio'] == 'ftx1' and f['kind'].startswith(('a0', 'a1', 'a2')):
            assert f['valid'] == (raw[-1] == 0x3B and raw[-2] == sum(raw[:-2]) & 255)
        if f['radio'] == 'ft3185' and f['kind'] in ('data', 'request', 'host_data'):
            assert f['valid'] == (raw[-1] == sum(raw[:-1]) & 255)


def test_frame_fixtures_are_what_the_builders_make():
    assert SP.a0r_request(0, 1024, 0x30).hex(' ') == FACT_EXAMPLES['a0r_request@0']
    assert SP.a0r_request(0x70D6, 1024, 0x30).hex(' ') == FACT_EXAMPLES['a0r_request@70d6']
    assert SP.a0w_ack(0x30).hex(' ') == FACT_EXAMPLES['a0w_answer']
    assert FT.data_frame(0x30, bytes(range(5))).hex(' ') == FACT_EXAMPLES['data']
    assert FT.request(0x30, 0x20).hex(' ') == FACT_EXAMPLES['request']
    assert FT.host_data(0x30, bytes(range(5))).hex(' ') == FACT_EXAMPLES['host_data']


# ---------------------------------------------------------------- spec_check wiring
def copy_tree(tmp_path, with_files=False):
    shutil.copytree(REAL / 'spec', tmp_path / 'spec')
    shutil.copytree(PDIR, tmp_path / 'conformance' / 'protocol')
    if with_files:
        shutil.copytree(REAL / 'conformance' / 'files', tmp_path / 'conformance' / 'files',
                        ignore=shutil.ignore_patterns('synthetic_ftx1_*', '*.json'))
    return tmp_path


def errors_of(root):
    rep = spec_check.check(root, quiet=True, compile=False)
    return [str(e) for e in rep.errors]


def test_spec_check_accepts_the_corpus_and_flags_tampering(tmp_path):
    root = copy_tree(tmp_path, with_files=True)
    assert errors_of(root) == []
    pdir = root / 'conformance' / 'protocol'
    p = pdir / 'ftx1_read_ok.transcript.json'
    p.write_text(p.read_text(encoding='utf-8').replace('"entry": "R3"', '"entry": "W9"', 1), encoding='utf-8')
    p = pdir / 'ftx1_read_cat_settings.transcript.json'
    doc = json.loads(p.read_text(encoding='utf-8'))
    doc['opt_ins'] = ['nonsense']
    p.write_text(json.dumps(doc), encoding='utf-8')
    (pdir / 'ftx1_base.bin').write_bytes(b'x' * SP.usage)                         # digest of the base image no longer agrees
    (pdir / 'ftx1_target.bin').unlink()
    msgs = errors_of(root)
    assert any('W9' in e and 'gate entry' in e for e in msgs)
    assert any('opt_ins' in e for e in msgs)
    assert any('digest' in e for e in msgs) and any('does not exist' in e for e in msgs)


def test_spec_check_reads_the_frame_fixtures_with_the_generated_parsers(tmp_path):
    if not spec_check.compiler():
        pytest.skip('kaitai-struct-compiler not on PATH')
    pytest.importorskip('kaitaistruct')
    root = tmp_path
    shutil.copytree(REAL / 'spec', root / 'spec')
    (root / 'conformance' / 'protocol').mkdir(parents=True)
    shutil.copy(PDIR / 'frames.json', root / 'conformance' / 'protocol' / 'frames.json')
    rep = spec_check.Report(quiet=True)
    spec_check.kaitai_decode(root, rep)
    assert rep.errors == []
    path = root / 'conformance' / 'protocol' / 'frames.json'
    doc = json.loads(path.read_text(encoding='utf-8'))
    n = len(doc['frames'])
    doc['frames'][0]['fields']['address'] += 1                              # a0r request
    next(f for f in doc['frames'] if f['kind'] == 'request')['fields']['count'] = 99
    next(f for f in doc['frames'] if f['kind'] == 'a1_answer')['fields']['usage'] += 1
    next(f for f in doc['frames'] if f['kind'] == 'data' and f['valid'])['valid'] = False
    path.write_text(json.dumps(doc), encoding='utf-8')
    rep = spec_check.Report(quiet=True)
    spec_check.kaitai_decode(root, rep)
    msgs = ' | '.join(str(e) for e in rep.errors)
    assert len(rep.errors) == 4 and n > 4, msgs
