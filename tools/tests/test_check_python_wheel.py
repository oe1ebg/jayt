import importlib.util
import pathlib

import pytest

SPEC = importlib.util.spec_from_file_location(
    'check_python_wheel', pathlib.Path(__file__).resolve().parents[1] / 'check_python_wheel.py')
cpw = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(cpw)


class Runner:
    """Records the commands and plays `maturin build` by writing a wheel file."""

    def __init__(self, wheel_name='jayt-0.1.0-cp39-abi3-linux_x86_64.whl', wheels=1):
        self.calls, self.wheel_name, self.wheels = [], wheel_name, wheels

    def __call__(self, cmd, **kw):
        self.calls.append((list(cmd), kw))
        if 'maturin' in cmd:
            out = pathlib.Path(cmd[cmd.index('--out') + 1])
            for i in range(self.wheels):
                (out / (self.wheel_name if i == 0 else 'jayt-0.1.0-cp39-abi3-other.whl')).write_bytes(b'wheel')
        return None


def test_the_wheel_is_built_once_and_imported_in_a_fresh_venv_per_python():
    run = Runner()
    assert cpw.main(['--python', '3.9', '--python', '3.12'], run=run) == 0
    commands = [c for c, _ in run.calls]
    assert sum('maturin' in c for c in commands) == 1
    venvs = [c for c in commands if c[:2] == ['uv', 'venv']]
    assert [c[-1] for c in venvs] == ['3.9', '3.12']
    installs = [c for c in commands if c[:3] == ['uv', 'pip', 'install']]
    assert len(installs) == 2 and all(c[-1].endswith('.whl') for c in installs)
    smokes = [(c, kw) for c, kw in run.calls if '-I' in c]
    assert len(smokes) == 2
    # isolated, and not from the repository
    assert all(kw['cwd'] != cpw.ROOT for _, kw in smokes)
    assert all(c[-1] == cpw.SMOKE for c, _ in smokes)


def test_default_pythons_start_with_the_oldest_supported():
    run = Runner()
    assert cpw.main([], run=run) == 0
    assert [c[-1] for c, _ in run.calls if c[:2] == ['uv', 'venv']] == cpw.DEFAULT_PYTHONS
    assert cpw.DEFAULT_PYTHONS[0] == '3.9'


def test_a_wheel_that_is_not_abi3_is_refused():
    with pytest.raises(SystemExit) as e:
        cpw.main(['--python', '3.12'], run=Runner(wheel_name='jayt-0.1.0-cp312-cp312-linux.whl'))
    assert 'abi3' in str(e.value)


def test_exactly_one_wheel_is_expected():
    with pytest.raises(SystemExit) as e:
        cpw.main(['--python', '3.12'], run=Runner(wheels=2))
    assert 'expected one wheel' in str(e.value)


def test_out_keeps_the_wheel(tmp_path):
    out = tmp_path / 'wheels'
    assert cpw.main(['--python', '3.12', '--out', str(out)], run=Runner()) == 0
    assert len(list(out.glob('*.whl'))) == 1


def test_the_interpreter_path_follows_the_platform(monkeypatch, tmp_path):
    monkeypatch.setattr(cpw.os, 'name', 'nt')
    assert cpw.venv_python(tmp_path).parts[-2:] == ('Scripts', 'python.exe')
    monkeypatch.setattr(cpw.os, 'name', 'posix')
    assert cpw.venv_python(tmp_path).parts[-2:] == ('bin', 'python')


def test_tests_flag_runs_the_suite_against_the_installed_wheel():
    run = Runner()
    assert cpw.main(['--python', '3.12', '--tests'], run=run) == 0
    commands = [c for c, _ in run.calls]
    assert any(c[:3] == ['uv', 'pip', 'install'] and 'pytest' in c for c in commands)
    suite = [(c, kw) for c, kw in run.calls if 'pytest' in c and c[1:3] == ['-m', 'pytest']]
    assert len(suite) == 1 and suite[0][0][3] == 'crates/jayt-py/tests' and suite[0][1]['cwd'] == cpw.ROOT
    # without the flag nothing but the import runs
    plain = Runner()
    cpw.main(['--python', '3.12'], run=plain)
    assert not any('pytest' in c for c, _ in plain.calls)
