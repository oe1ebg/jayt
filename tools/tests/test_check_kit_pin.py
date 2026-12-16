import importlib.util
import json
import pathlib

SPEC = importlib.util.spec_from_file_location(
    'check_kit_pin', pathlib.Path(__file__).resolve().parents[1] / 'check_kit_pin.py')
kp = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(kp)

REPO = 'https://github.com/example-org/kit.git'
REV = 'a' * 40
OTHER = 'b' * 40


def dep(rev=REV, extra=''):
    return 'kit-a = { git = "%s", rev = "%s", version = "0.1.0"%s }\n' % (REPO, rev, extra)


def tree(tmp_path, cargo=None, lock=None, pin=None, files=None):
    (tmp_path / 'tools').mkdir(exist_ok=True)
    pin = {'repository': REPO, 'rev': REV, 'tag': 'v0.1.0'} if pin is None else pin
    (tmp_path / 'tools' / 'kit_pin.json').write_text(json.dumps(pin), encoding='utf-8')
    if cargo is not None:
        (tmp_path / 'Cargo.toml').write_text('[workspace.dependencies]\n' + cargo, encoding='utf-8')
    if lock is not None:
        (tmp_path / 'Cargo.lock').write_text(lock, encoding='utf-8')
    for name, text in (files or {}).items():
        p = tmp_path / name
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(text, encoding='utf-8')
    return tmp_path


def lock_for(rev):
    return '[[package]]\nname = "kit-a"\nversion = "0.1.0"\nsource = "git+%s?rev=%s#%s"\n' % (REPO, REV, rev)


def test_the_repository_as_delivered_passes():
    assert kp.check(kp.ROOT) == []
    assert kp.main(['--root', str(kp.ROOT)]) == 0


def test_a_matching_tree_passes(tmp_path):
    tree(tmp_path, dep() + dep().replace('kit-a', 'kit-b'), lock_for(REV))
    assert kp.check(tmp_path) == []
    assert kp.main(['--root', str(tmp_path)]) == 0


def test_two_references_with_different_commits_fail(tmp_path, capsys):
    tree(tmp_path, dep() + dep(OTHER).replace('kit-a', 'kit-b'))
    problems = kp.check(tmp_path)
    assert len(problems) == 1 and 'Cargo.toml' in problems[0] and OTHER in problems[0]
    assert kp.main(['--root', str(tmp_path)]) == 1
    assert 'Cargo.toml' in capsys.readouterr().out


def test_branch_tag_only_and_short_rev_fail(tmp_path):
    branch = 'kit-a = { git = "%s", branch = "main", version = "0.1.0" }\n' % REPO
    tag = 'kit-a = { git = "%s", tag = "v0.1.0", version = "0.1.0" }\n' % REPO
    short = dep('abc123')
    for text in (branch, tag, short):
        assert kp.check(tree(tmp_path, text)), text
    assert kp.check(tree(tmp_path, dep(extra=', branch = "main"')))


def test_a_section_style_dependency_is_checked(tmp_path):
    text = '[dependencies.kit-a]\ngit = "%s"\nrev = "%s"\n' % (REPO, OTHER)
    assert len(kp.check(tree(tmp_path, text.replace('[dependencies.kit-a]', 'x = 1\n[dependencies.kit-a]')))) == 1
    ok = '[dependencies.kit-a]\ngit = "%s"\nrev = "%s"\n' % (REPO, REV)
    (tmp_path / 'Cargo.toml').write_text(ok, encoding='utf-8')
    assert kp.check(tmp_path) == []


def test_a_cargo_lock_with_another_commit_fails(tmp_path):
    problems = kp.check(tree(tmp_path, dep(), lock_for(OTHER)))
    assert problems and 'Cargo.lock' in problems[0]


def test_a_cargo_lock_with_a_branch_source_fails(tmp_path):
    lock = '[[package]]\nname = "kit-a"\nsource = "git+%s?branch=main#%s"\n' % (REPO, REV)
    assert any('Cargo.lock' in p for p in kp.check(tree(tmp_path, dep(), lock)))


def test_other_git_sources_in_the_lock_are_ignored(tmp_path):
    lock = lock_for(REV) + '[[package]]\nname = "x"\nsource = "git+https://example.org/o/x.git?rev=%s#%s"\n' % (OTHER, OTHER)
    assert kp.check(tree(tmp_path, dep(), lock)) == []


def test_a_bad_pin_record_fails(tmp_path):
    assert any('40-hex' in p for p in kp.check(tree(tmp_path, dep(), pin={'repository': REPO, 'rev': 'abc', 'tag': 't'})))
    assert any('keys' in p for p in kp.check(tree(tmp_path, dep(), pin={'repository': REPO, 'rev': REV})))
    bad_repo = {'repository': 'nonsense', 'rev': REV, 'tag': 't'}
    assert any('repository' in p for p in kp.check(tree(tmp_path, dep(), pin=bad_repo)))
    assert any('tag' in p for p in kp.check(tree(tmp_path, dep(), pin={'repository': REPO, 'rev': REV, 'tag': ''})))


def test_a_pin_record_that_is_missing_or_not_json_fails(tmp_path):
    assert any('kit_pin.json' in p for p in kp.check(tmp_path))
    (tmp_path / 'tools').mkdir()
    (tmp_path / 'tools' / 'kit_pin.json').write_text('{', encoding='utf-8')
    assert any('kit_pin.json' in p for p in kp.check(tmp_path))


def test_a_different_repository_url_fails(tmp_path):
    text = 'kit-a = { git = "https://github.com/example-org/kit", rev = "%s", version = "0.1.0" }\n' % REV
    assert any('pinned repository URL' in p for p in kp.check(tree(tmp_path, text)))


def test_a_path_dependency_outside_the_repository_fails(tmp_path):
    root = tmp_path / 'repo'
    root.mkdir()
    (tmp_path / 'sibling').mkdir()
    tree(root, 'kit-a = { path = "../sibling" }\n')
    problems = kp.check(root)
    assert any('outside the repository' in p for p in problems)


def test_a_path_dependency_inside_the_repository_passes(tmp_path):
    (tmp_path / 'crates' / 'x').mkdir(parents=True)
    tree(tmp_path, 'x = { path = "crates/x" }\n', files={'crates/x/Cargo.toml': 'y = { path = "../.." }\n'})
    assert kp.check(tmp_path) == []


def test_package_json_references(tmp_path):
    bad = {'dependencies': {'kit': 'github:example-org/kit#' + OTHER, 'left-pad': '1.0.0'}}
    ok = {'dependencies': {'kit': 'git+https://github.com/example-org/kit.git#' + REV}}
    problems = kp.check(tree(tmp_path, files={'packages/a/package.json': json.dumps(bad)}))
    assert len(problems) == 1 and 'package.json' in problems[0]
    (tmp_path / 'packages' / 'a' / 'package.json').write_text(json.dumps(ok), encoding='utf-8')
    assert kp.check(tmp_path) == []
    (tmp_path / 'packages' / 'a' / 'package.json').write_text(
        json.dumps({'dependencies': {'kit': 'github:example-org/kit'}}), encoding='utf-8')
    assert kp.check(tmp_path)
    (tmp_path / 'packages' / 'a' / 'package.json').write_text('{', encoding='utf-8')
    assert any('not JSON' in p for p in kp.check(tmp_path))


def test_pnpm_lock_references(tmp_path):
    ok = "packages:\n  kit@https://codeload.github.com/example-org/kit/tar.gz/%s:\n    resolution: {tarball: x}\n" % REV
    bad = ok.replace(REV, OTHER)
    assert kp.check(tree(tmp_path, files={'pnpm-lock.yaml': ok})) == []
    problems = kp.check(tree(tmp_path, files={'pnpm-lock.yaml': bad}))
    assert len(problems) == 1 and 'pnpm-lock.yaml:2' in problems[0]
    assert kp.check(tree(tmp_path, files={'pnpm-lock.yaml': 'lockfileVersion: 9\n'})) == []


def test_skipped_directories_are_not_scanned(tmp_path):
    tree(tmp_path, files={'node_modules/x/package.json': json.dumps({'k': 'github:example-org/kit#' + OTHER})})
    assert kp.check(tmp_path) == []


def test_slug_forms():
    assert kp.slug('https://github.com/O/R.git') == 'o/r'
    assert kp.slug('git+https://github.com/o/r.git#abc') == 'o/r'
    assert kp.slug('github:o/r#abc') == 'o/r'
    assert kp.slug('git' + '@' + 'github.com:o/r.git') == 'o/r'
    assert kp.slug('left-pad') is None


def test_ci_runs_the_check():
    ci = (pathlib.Path(kp.ROOT) / 'tools' / 'ci.sh').read_text(encoding='utf-8')
    assert 'tools/check_kit_pin.py' in ci


def test_a_null_tag_is_accepted(tmp_path):
    pin = {'repository': REPO, 'rev': REV, 'tag': None}
    assert kp.check(tree(tmp_path, dep(), lock_for(REV), pin=pin)) == []


def test_a_kit_crate_by_path_fails_even_inside_the_repository(tmp_path):
    inside = 'kit-a = { path = "vendor/kit-a" }\n'
    beside = 'kit-b = { git = "%s", rev = "%s", path = "vendor/b" }\n' % (REPO, REV)
    for cargo in (inside, beside, 'other = { path = "vendor/kit" }\n'):
        tree(tmp_path, cargo)
        assert kp.check(tmp_path), cargo


def test_a_kit_path_in_package_json_fails(tmp_path):
    for v in ('link:../kit/packages/x', 'file:../kit', 'portal:../kit'):
        files = {'package.json': json.dumps({'dependencies': {'x': v}})}
        tree(tmp_path, files=files)
        assert any('package.json' in p for p in kp.check(tmp_path)), v


def test_a_bare_kit_path_in_package_json_fails(tmp_path):
    absolute = str(tmp_path / 'kit' / 'packages' / 'x')
    windows = 'C:' + chr(92) + 'src' + chr(92) + 'kit' + chr(92) + 'x'
    for v in ('../kit/packages/x', './vendor/kit', absolute, windows):
        tree(tmp_path, files={'package.json': json.dumps({'dependencies': {'x': v}})})
        assert any('package.json' in p for p in kp.check(tmp_path)), v
    other = {'dependencies': {'x': './vendor/other'}, 'main': './dist/kit.js'}
    tree(tmp_path, files={'package.json': json.dumps(other)})
    assert kp.check(tmp_path) == []


def test_a_renamed_kit_crate_with_a_path_fails(tmp_path):
    inline = 'foo = { package = "kit-a", path = "vendor/foo" }\n'
    section = '[dependencies.foo]\npackage = "kit-a"\npath = "vendor/foo"\n'
    for cargo in (inline, section):
        assert kp.check(tree(tmp_path, cargo)), cargo
    assert kp.check(tree(tmp_path, inline.replace('kit-a', 'bar'))) == []
