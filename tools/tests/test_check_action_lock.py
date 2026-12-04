import hashlib
import importlib.util
import io
import json
import os
import pathlib
import subprocess

import pytest

TOOLS = pathlib.Path(__file__).resolve().parents[1]


def load(name):
    spec = importlib.util.spec_from_file_location(name, TOOLS / (name + '.py'))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


cal = load('check_action_lock')
fbd = load('fetch_build_deps')

WARN = {'workflow': '.github/workflows/ci.yml', 'category': 'sha-as-ref', 'severity': 'warning',
        'dependency': 'actions/checkout@' + 'a' * 40, 'detail': 'bare SHA'}
ERR = {'workflow': '.github/workflows/ci.yml', 'category': 'not-pinned', 'severity': 'error',
       'dependency': 'actions/cache@' + 'b' * 40, 'detail': 'not in the lock', 'remediation': 'pin with `gh actions-lock`'}


def report(*findings, valid=True):
    return json.dumps({'valid': valid, 'findings': list(findings)})


def fake_run(rc, out, err='', calls=None):
    def run(cmd, **kw):
        if calls is not None:
            calls.append((cmd, kw))
        return subprocess.CompletedProcess(cmd, rc, out, err)
    return run


def test_sha_as_ref_is_the_only_finding_that_is_ignored():
    assert cal.judge(0, report(WARN, WARN)) == ([], 2)
    problems, ignored = cal.judge(0, report(WARN, ERR))
    assert ignored == 1 and len(problems) == 1 and 'not-pinned' in problems[0] and 'actions/cache@' in problems[0]
    # a warning of another category fails as well
    other = dict(WARN, category='unpinned-transitive')
    assert len(cal.judge(0, report(other))[0]) == 1


def test_tool_failures_and_invalid_reports_fail():
    assert 'no JSON report' in cal.judge(2, '', 'boom')[0][0]
    assert 'no JSON report' in cal.judge(0, 'not json')[0][0]
    assert 'not valid' in cal.judge(0, report(WARN, valid=False))[0][0]
    assert 'exit 1' in cal.judge(1, report(WARN))[0][0]
    assert cal.judge(0, report()) == ([], 0)


def test_command_is_offline_by_default_and_never_narrows():
    assert cal.command('x', False) == ['x', '--no-narrow', '--no-interactive', '--verify-local', '--json']
    assert cal.command('x', True) == ['x', '--no-narrow', '--no-interactive', '--verify', '--json']


def test_main_offline_online_and_failure(capsys):
    calls = []
    assert cal.main([], binary_=lambda: 'bin', run_=fake_run(0, report(WARN), calls=calls)) == 0
    assert '--verify-local' in calls[0][0] and calls[0][1]['env']['GH_ACTIONS_LOCK_REPO_ROOT'] == str(cal.ROOT)
    assert '0 problem(s); 1 sha-as-ref' in capsys.readouterr().out
    calls.clear()
    assert cal.main(['--online'], binary_=lambda: 'bin', run_=fake_run(0, report(), calls=calls)) == 0
    assert '--verify' in calls[0][0] and '--verify-local' not in calls[0][0]
    assert cal.main([], binary_=lambda: 'bin', run_=fake_run(1, report(ERR))) == 1
    out = capsys.readouterr().out
    assert 'not-pinned' in out and 'just lock-actions' in out


def test_missing_lock_file_fails(tmp_path, monkeypatch, capsys):
    monkeypatch.setattr(cal, 'LOCK', tmp_path / 'actions.lock')
    monkeypatch.setattr(cal, 'ROOT', tmp_path)
    assert cal.main([], binary_=lambda: 'bin', run_=fake_run(0, report())) == 1
    assert 'is missing' in capsys.readouterr().out


def test_write_refuses_and_undoes_a_rewrite_of_a_workflow(tmp_path):
    wf = tmp_path / '.github' / 'workflows'
    wf.mkdir(parents=True)
    ci = wf / 'ci.yml'
    pinned = 'uses: a/b@%s # v1\n' % ('c' * 40)
    ci.write_text(pinned, encoding='utf-8')

    def rewriting_run(cmd, **kw):
        assert '--no-narrow' in cmd and '--verify' not in cmd
        ci.write_text('uses: a/b@v1\n', encoding='utf-8')
        return subprocess.CompletedProcess(cmd, 0)

    assert cal.write('bin', root=tmp_path, run_=rewriting_run) == 1
    assert ci.read_text(encoding='utf-8') == pinned

    def good_run(cmd, **kw):
        (wf / 'actions.lock').write_text('x', encoding='utf-8')
        return subprocess.CompletedProcess(cmd, 0)

    assert cal.write('bin', root=tmp_path, run_=good_run) == 0
    assert ci.read_text(encoding='utf-8') == pinned


def test_the_repository_lock_covers_every_workflow():
    lock = (cal.ROOT / '.github' / 'workflows' / 'actions.lock').read_text(encoding='utf-8')
    for p in sorted((cal.ROOT / '.github' / 'workflows').glob('*.yml')):
        assert '.github/workflows/%s' % p.name in lock, p.name


# --- fetch_build_deps: per-platform entries ---

DEPS = {'tool': {'version': '1', 'platforms': {
    'linux-amd64': {'file': 't-linux', 'url': 'u1', 'sha256': 'x'},
    'darwin-arm64': {'file': 't-mac', 'url': 'u2', 'sha256': 'y'}}},
    'plain': {'version': '1', 'file': 'p', 'url': 'u', 'sha256': 'z'}}


def test_platform_key_normalises_os_and_cpu():
    assert fbd.platform_key('Darwin', 'arm64') == 'darwin-arm64'
    assert fbd.platform_key('Linux', 'x86_64') == 'linux-amd64'
    assert fbd.platform_key('Linux', 'aarch64') == 'linux-arm64'
    assert fbd.platform_key('Windows', 'AMD64') == 'windows-amd64'


def test_entry_picks_the_platform_or_names_what_is_pinned():
    assert fbd.entry('tool', 'darwin-arm64', DEPS)['file'] == 't-mac'
    assert fbd.entry('plain', 'darwin-arm64', DEPS)['file'] == 'p'
    with pytest.raises(SystemExit, match='darwin-arm64, linux-amd64'):
        fbd.entry('tool', 'freebsd-amd64', DEPS)


def test_fetch_verifies_sha256_and_marks_a_platform_binary_executable(tmp_path, monkeypatch):
    data = b'#!/bin/sh\n'
    deps = {'tool': {'version': '1', 'platforms': {'linux-amd64': {
        'file': 't-linux', 'url': 'u', 'sha256': hashlib.sha256(data).hexdigest()}}}}
    monkeypatch.setattr(fbd, 'CACHE', tmp_path)
    monkeypatch.setattr(fbd.urllib.request, 'urlopen', lambda url, timeout: io.BytesIO(data))
    p = fbd.fetch('tool', 'linux-amd64', deps)
    assert p.read_bytes() == data
    if os.name != 'nt':  # Windows has no executable bit
        assert p.stat().st_mode & 0o100
    assert fbd.fetch('tool', 'linux-amd64', deps) == p  # cached
    bad = {'tool': {'version': '1', 'platforms': {'linux-amd64': {'file': 't2', 'url': 'u', 'sha256': '0' * 64}}}}
    with pytest.raises(SystemExit, match='does not match the pin'):
        fbd.fetch('tool', 'linux-amd64', bad)
    assert not (tmp_path / 't2').exists() and not (tmp_path / 't2.part').exists()


def test_the_pinned_lock_tool_has_a_sha256_for_every_platform():
    d = fbd.DEPS['gh_actions_lock']
    assert d['version'] == '0.4.1'
    for key in ('darwin-arm64', 'darwin-amd64', 'linux-amd64', 'windows-amd64'):
        e = d['platforms'][key]
        assert len(e['sha256']) == 64 and '/v0.4.1/' in e['url']


@pytest.mark.integration
def test_the_pinned_binary_accepts_the_repository_lock_offline(capsys):
    assert cal.main([]) == 0
    assert '0 problem(s)' in capsys.readouterr().out


@pytest.mark.integration
def test_the_pinned_binary_refuses_an_incomplete_lock(tmp_path):
    wf = tmp_path / '.github' / 'workflows'
    wf.mkdir(parents=True)
    (wf / 'ci.yml').write_text(
        'on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@%s # v4.4.0\n' % ('1' * 40),
        encoding='utf-8')
    (wf / 'actions.lock').write_text('version: v0.0.3\nworkflows: {}\ndependencies: {}\n', encoding='utf-8')
    r = cal.run(cal.binary(), False, root=tmp_path)
    problems, _ = cal.judge(r.returncode, r.stdout, r.stderr)
    assert problems
