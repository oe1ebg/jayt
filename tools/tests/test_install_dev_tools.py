import importlib.util
import pathlib
import subprocess

SPEC = importlib.util.spec_from_file_location(
    'install_dev_tools', pathlib.Path(__file__).resolve().parents[1] / 'install_dev_tools.py')
idt = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(idt)


class Runner:
    """Records commands; `cargo llvm-cov --version` answers with `version` (None: not installed)."""

    def __init__(self, version):
        self.version = version
        self.calls = []

    def __call__(self, cmd, **kw):
        self.calls.append(cmd)
        if cmd[2:] == ['--version'] and cmd[0] == 'cargo':
            if self.version is None:
                return subprocess.CompletedProcess(cmd, 101, '', 'no such command')
            crate = 'cargo-' + cmd[1]
            version = self.version if crate == 'cargo-llvm-cov' else idt.tools()['cargo_deny']['version']
            return subprocess.CompletedProcess(cmd, 0, '%s %s\n' % (crate, version), '')
        return subprocess.CompletedProcess(cmd, 0, '', '')


def pinned():
    return idt.tools()['cargo_llvm_cov']['version']


def test_the_coverage_tool_is_pinned_as_a_cargo_install_entry():
    t = idt.tools()
    assert list(t) == ['cargo_deny', 'cargo_llvm_cov']
    assert t['cargo_deny']['crate'] == 'cargo-deny'
    assert t['cargo_llvm_cov']['crate'] == 'cargo-llvm-cov'
    assert t['cargo_llvm_cov']['rustup_components'] == ['llvm-tools-preview']


def test_installs_component_and_pinned_version_when_missing(monkeypatch):
    monkeypatch.setattr(idt.shutil, 'which', lambda name: '/x/rustup')
    r = Runner(None)
    assert idt.main([], run=r) == 0
    assert ['rustup', 'component', 'add', 'llvm-tools-preview'] in r.calls
    assert ['cargo', 'install', '--locked', 'cargo-llvm-cov', '--version', pinned()] in r.calls


def test_reinstalls_another_version_and_leaves_the_pinned_one_alone():
    r = Runner('0.0.1')
    assert idt.main([], run=r) == 0
    assert any(c[:2] == ['cargo', 'install'] for c in r.calls)
    r = Runner(pinned())
    assert idt.main([], run=r) == 0
    assert not any(c[:2] == ['cargo', 'install'] or c[0] == 'rustup' for c in r.calls)


def test_check_mode_installs_nothing_and_fails_on_a_difference():
    r = Runner(None)
    assert idt.main(['--check'], run=r) == 1
    assert r.calls == [['cargo', 'deny', '--version'], ['cargo', 'llvm-cov', '--version']]
    assert idt.main(['--check'], run=Runner(pinned())) == 0


def test_a_missing_cargo_counts_as_not_installed():
    def no_cargo(cmd, **kw):
        raise OSError('cargo not found')
    assert idt.installed_version('cargo-llvm-cov', no_cargo) is None


def test_without_rustup_the_component_is_skipped(monkeypatch):
    monkeypatch.setattr(idt.shutil, 'which', lambda name: None)
    r = Runner(None)
    assert idt.main([], run=r) == 0
    assert not any(c[0] == 'rustup' for c in r.calls)
    assert any(c[:2] == ['cargo', 'install'] for c in r.calls)


def test_llvm_env_finds_an_llvm_of_rustcs_major_version(tmp_path, monkeypatch):
    monkeypatch.delenv('LLVM_COV', raising=False)
    good, other = tmp_path / 'good', tmp_path / 'other'
    for d in (good, other):
        d.mkdir()
        for n in ('llvm-cov', 'llvm-profdata'):
            (d / n).write_text('', encoding='utf-8')

    def run(cmd, **kw):
        if cmd[0] == 'rustc':
            return subprocess.CompletedProcess(cmd, 0, 'rustc 1.99.1\nLLVM version: 23.1.3\n', '')
        major = '23' if str(good) in cmd[0] else '22'
        return subprocess.CompletedProcess(cmd, 0, 'Homebrew LLVM version %s.1.5\n' % major, '')

    env = idt.llvm_env(run, which=lambda n: None, candidates=[str(other), str(good)])
    assert env == {'LLVM_COV': str(good / 'llvm-cov'), 'LLVM_PROFDATA': str(good / 'llvm-profdata')}
    assert idt.llvm_env(run, which=lambda n: '/x/rustup', candidates=[str(good)]) == {}
    assert idt.llvm_env(run, which=lambda n: None, candidates=[str(other)]) == {}
