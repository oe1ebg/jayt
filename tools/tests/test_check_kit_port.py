import importlib.util
import pathlib
import subprocess

SPEC = importlib.util.spec_from_file_location(
    'check_kit_port', pathlib.Path(__file__).resolve().parents[1] / 'check_kit_port.py')
kp = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(kp)

FROZEN = ['crates/core/src/walker.rs', 'spec/schema/*.schema.json']


def test_frozen_hits_match_exact_paths_and_globs():
    files = ['crates/core/src/walker.rs', 'spec/schema/fields.schema.json', 'spec/dictionary/fields.json', 'README.md']
    assert kp.frozen_hits(files, FROZEN) == ['crates/core/src/walker.rs', 'spec/schema/fields.schema.json']
    assert kp.frozen_hits(['crates/core/src/walker.rs.bak'], FROZEN) == []


def test_every_listed_path_exists():
    root = pathlib.Path(__file__).resolve().parents[2]
    missing = [p for p in kp.frozen_paths() if not list(root.glob(p))]
    assert missing == []


def test_trailer_values():
    body = 'fix(core): x\n\nWhy.\n\n%s\nCo-Authored-By: A <a@example.org>\n'
    for ok in ('rigpack@8909cc7', 'rigpack#4', 'pending', 'not-needed: radio dispatch only'):
        assert kp.trailer_problem(body % ('Kit-Port: ' + ok)) is None, ok
    assert kp.trailer_problem(body % 'Kit-Port: later') .startswith('Kit-Port:')
    assert kp.trailer_problem(body % 'Kit-Port: not-needed') .startswith('Kit-Port:')
    assert kp.trailer_problem('fix(core): x\n\nCo-Authored-By: A <a@example.org>\n') == 'no Kit-Port: trailer'


def test_a_trailer_in_the_subject_or_body_text_does_not_count():
    assert kp.trailer_problem('Kit-Port: pending') == 'no Kit-Port: trailer'
    assert kp.trailer_problem('fix: x\n\nKit-Port: pending is what I mean\n\nCo-Authored-By: A <a@x>') == \
        'no Kit-Port: trailer'


def _git(repo, *args):
    subprocess.run(['git', '-c', 'commit.gpgsign=false', '-c', 'user.name=t', '-c', 'user.email=t@example.org',
                    *args], cwd=repo, check=True, capture_output=True)


def test_range_check_over_real_commits(tmp_path, monkeypatch):
    repo = tmp_path / 'r'
    (repo / 'crates/core/src').mkdir(parents=True)
    _git(tmp_path, 'init', '-q', str(repo))
    (repo / 'README.md').write_text('a\n', encoding='utf-8')
    _git(repo, 'add', '.')
    _git(repo, 'commit', '-q', '-m', 'base')
    base = subprocess.run(['git', 'rev-parse', 'HEAD'], cwd=repo, capture_output=True, text=True,
                          encoding='utf-8').stdout.strip()
    (repo / 'README.md').write_text('b\n', encoding='utf-8')
    _git(repo, 'commit', '-q', '-am', 'docs: free path')
    (repo / 'crates/core/src/walker.rs').write_text('x\n', encoding='utf-8')
    _git(repo, 'add', '.')
    _git(repo, 'commit', '-q', '-m', 'fix: frozen', '-m', 'Kit-Port: pending')
    (repo / 'crates/core/src/walker.rs').write_text('y\n', encoding='utf-8')
    _git(repo, 'commit', '-q', '-am', 'fix: frozen, no trailer')
    monkeypatch.setattr(kp, 'ROOT', repo)
    problems = kp.check_range(base, FROZEN)
    assert len(problems) == 1 and 'no Kit-Port: trailer' in problems[0] and 'walker.rs' in problems[0]
    assert kp.check_range(None, FROZEN) is None  # no origin/main: skipped


def test_main_commit_msg_mode(tmp_path, monkeypatch, capsys):
    msg = tmp_path / 'MSG'
    staged = {'files': ''}

    class Done:
        def __init__(self, out):
            self.stdout, self.returncode = out, 0

    monkeypatch.setattr(kp, 'git', lambda *a: Done(staged['files']))
    monkeypatch.setattr(kp, 'frozen_paths', lambda: FROZEN)
    msg.write_text('fix: x\n', encoding='utf-8')
    assert kp.main(['--commit-msg', str(msg)]) == 0  # nothing frozen staged
    staged['files'] = 'crates/core/src/walker.rs\n'
    assert kp.main(['--commit-msg', str(msg)]) == 1
    assert 'walker.rs' in capsys.readouterr().out
    msg.write_text('fix: x\n\nKit-Port: not-needed: radio dispatch\n', encoding='utf-8')
    assert kp.main(['--commit-msg', str(msg)]) == 0


def test_main_range_mode_reports_and_skips(monkeypatch, capsys):
    monkeypatch.setattr(kp, 'check_range', lambda base, patterns: None)
    assert kp.main([]) == 0 and 'skipped' in capsys.readouterr().out
    monkeypatch.setattr(kp, 'check_range', lambda base, patterns: ['abc: no Kit-Port: trailer'])
    assert kp.main(['--base', 'x']) == 1 and '1 problem' in capsys.readouterr().out


def test_real_freeze_list_has_three_layers():
    import json
    root = pathlib.Path(__file__).resolve().parents[2]
    data = json.loads((root / 'tools' / 'kit_frozen_paths.json').read_text(encoding='utf-8'))
    assert [(x['layer'], len(x['paths'])) for x in data['layers']] == [('codec', 25), ('comms', 16), ('shell', 150)]
    every = [p for x in data['layers'] for p in x['paths']]
    assert len(every) == len(set(every))


def test_real_list_refuses_comms_and_shell_paths_without_trailer(tmp_path, capsys):
    transport = 'crates/jayt-serial/src/transport.rs'
    app = 'packages/ui/src/App.svelte'
    assert {transport, app} <= set(kp.frozen_paths())
    msg = tmp_path / 'MSG'

    class Done:
        stdout, returncode = transport + '\n' + app + '\n', 0

    original = kp.git
    kp.git = lambda *a: Done()
    try:
        msg.write_text('fix: x\n', encoding='utf-8')
        assert kp.main(['--commit-msg', str(msg)]) == 1
        out = capsys.readouterr().out
        assert transport in out and app in out
        msg.write_text('fix: x\n\nKit-Port: pending\n', encoding='utf-8')
        assert kp.main(['--commit-msg', str(msg)]) == 0
    finally:
        kp.git = original
