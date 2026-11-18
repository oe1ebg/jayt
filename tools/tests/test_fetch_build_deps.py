import hashlib
import importlib.util
import io
import os
import pathlib
import tarfile

import pytest

SPEC = importlib.util.spec_from_file_location(
    'fetch_build_deps', pathlib.Path(__file__).resolve().parents[1] / 'fetch_build_deps.py')
fbd = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(fbd)

KEY = 'linux-amd64'
EXE = 'binaryen-version_133/bin/wasm-opt'


def make_archive(members):
    """tar.gz bytes from (name, kind, payload) tuples; kind is file, dir, symlink, hardlink or fifo."""
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode='w:gz') as tf:
        for name, kind, payload in members:
            ti = tarfile.TarInfo(name)
            if kind == 'file':
                ti.size = len(payload)
                ti.mode = 0o755 if name.endswith('wasm-opt') else 0o644
                tf.addfile(ti, io.BytesIO(payload))
            elif kind == 'dir':
                ti.type = tarfile.DIRTYPE
                ti.mode = 0o755
                tf.addfile(ti)
            elif kind == 'symlink':
                ti.type = tarfile.SYMTYPE
                ti.linkname = payload
                tf.addfile(ti)
            elif kind == 'hardlink':
                ti.type = tarfile.LNKTYPE
                ti.linkname = payload
                tf.addfile(ti)
            elif kind == 'fifo':
                ti.type = tarfile.FIFOTYPE
                tf.addfile(ti)
    return buf.getvalue()


GOOD = [('binaryen-version_133', 'dir', None), (EXE, 'file', b'#!/bin/sh\n')]


class Env:
    def __init__(self, tmp_path, monkeypatch, data):
        self.cache = tmp_path / 'cache'
        self.data = data
        self.downloads = []
        self.deps = {'binaryen': {
            'version': 'version_133', 'archive': 'tar.gz',
            'platforms': {KEY: {'file': 'b.tar.gz', 'url': 'https://example.invalid/b.tar.gz',
                                'sha256': hashlib.sha256(data).hexdigest(), 'executable': EXE}}}}
        monkeypatch.setattr(fbd, 'CACHE', self.cache)
        monkeypatch.setattr(fbd, 'download', self.download)

    def download(self, url, dest):
        self.downloads.append(url)
        dest.write_bytes(self.data)

    def fetch(self):
        return fbd.fetch('binaryen', KEY, self.deps)


@pytest.fixture
def make_env(tmp_path, monkeypatch):
    return lambda members: Env(tmp_path, monkeypatch, make_archive(members))


def test_unpacks_verified_archive(make_env):
    env = make_env(GOOD)
    exe = env.fetch()
    assert exe == env.cache / 'binaryen-version_133' / EXE
    assert exe.read_bytes() == b'#!/bin/sh\n'
    if os.name != 'nt':
        assert os.access(exe, os.X_OK)
    assert (env.cache / 'binaryen-version_133' / '.archive-sha256').read_text(encoding='utf-8').strip() == \
        env.deps['binaryen']['platforms'][KEY]['sha256']
    assert not (env.cache / '.binaryen-version_133.tmp').exists()


def test_sha256_mismatch_refused(make_env):
    env = make_env(GOOD)
    env.deps['binaryen']['platforms'][KEY]['sha256'] = '0' * 64
    with pytest.raises(SystemExit) as e:
        env.fetch()
    assert 'example.invalid' in str(e.value) and '0' * 64 in str(e.value)
    assert sorted(p.name for p in env.cache.iterdir()) == []


@pytest.mark.parametrize('member', [
    ('../evil', 'file', b'x'),
    ('a/../../evil', 'file', b'x'),
    ('/abs/evil', 'file', b'x'),
    ('C:evil', 'file', b'x'),
    ('a\\evil', 'file', b'x'),
    ('link', 'symlink', '/etc/passwd'),
    ('link', 'hardlink', EXE),
    ('pipe', 'fifo', None),
])
def test_bad_member_refused_nothing_unpacked(make_env, member):
    env = make_env(GOOD + [member])
    with pytest.raises(SystemExit) as e:
        env.fetch()
    assert 'nothing was unpacked' in str(e.value)
    assert not (env.cache / 'binaryen-version_133').exists()
    assert not (env.cache / '.binaryen-version_133.tmp').exists()


def test_member_resolving_outside_refused(make_env, monkeypatch):
    env = make_env(GOOD)
    real = pathlib.Path.resolve

    def fake(self, *a, **k):
        r = real(self, *a, **k)
        # <base>/binaryen-version_133/bin/wasm-opt: parents[2] is the target, parents[3] is outside it
        return r.parents[3] / 'outside' if self.name == 'wasm-opt' else r

    monkeypatch.setattr(pathlib.Path, 'resolve', fake)
    with pytest.raises(SystemExit) as e:
        env.fetch()
    assert 'outside the target' in str(e.value)
    assert not (env.cache / 'binaryen-version_133').exists()


def test_second_run_reuses_extraction(make_env):
    env = make_env(GOOD)
    first = env.fetch()
    mtime = first.stat().st_mtime_ns
    assert env.fetch() == first
    assert len(env.downloads) == 1
    assert first.stat().st_mtime_ns == mtime


def test_changed_pin_forces_fresh_extraction(make_env):
    env = make_env(GOOD)
    env.fetch()
    env.data = make_archive(GOOD[:1] + [(EXE, 'file', b'new')])
    env.deps['binaryen']['platforms'][KEY]['sha256'] = hashlib.sha256(env.data).hexdigest()
    assert env.fetch().read_bytes() == b'new'
    assert len(env.downloads) == 2


def test_missing_executable_is_error(make_env):
    env = make_env([('binaryen-version_133/README', 'file', b'x')])
    with pytest.raises(SystemExit) as e:
        env.fetch()
    assert 'missing from the archive' in str(e.value)
    assert not (env.cache / 'binaryen-version_133').exists()


def test_unpinned_platform_error(make_env):
    env = make_env(GOOD)
    with pytest.raises(SystemExit) as e:
        fbd.fetch('binaryen', 'plan9-mips', env.deps)
    assert 'has no pinned download for plan9-mips' in str(e.value)


def test_real_pin_covers_six_platforms():
    b = fbd.DEPS['binaryen']
    assert sorted(b['platforms']) == ['darwin-amd64', 'darwin-arm64', 'linux-amd64', 'linux-arm64',
                                      'windows-amd64', 'windows-arm64']
    for k, p in b['platforms'].items():
        assert p['executable'].endswith('wasm-opt.exe' if k.startswith('windows') else 'wasm-opt')
