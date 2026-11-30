"""Unit tier for tools/check_deny_list.py (data-free)."""
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import check_deny_list  # noqa: E402

DIFF = """diff --git a/x.md b/x.md
--- a/x.md
+++ b/x.md
@@ -1 +1 @@
-old line with SECRETWORD
+new line without it
"""


def test_removed_lines_are_not_scanned():
    assert 'SECRETWORD' not in check_deny_list.added_lines(DIFF)


def test_added_lines_are_scanned():
    assert check_deny_list.added_lines(DIFF.replace('+new line without it', '+now SECRETWORD again')).endswith('SECRETWORD again')


def test_file_header_is_not_content():
    assert '+++' not in check_deny_list.added_lines(DIFF) and 'b/x.md' not in check_deny_list.added_lines(DIFF)


def _staged(monkeypatch, diff):
    """Run main() in --diff mode against a fixed staged diff instead of git."""
    class Done:
        stdout = diff.encode()
    monkeypatch.setattr(check_deny_list.subprocess, 'run', lambda *a, **k: Done())
    monkeypatch.setattr(sys, 'argv', ['check_deny_list.py', '--diff'])


def test_empty_list_fails(monkeypatch):
    monkeypatch.delenv('JAYT_DENY_LIST', raising=False)
    monkeypatch.delenv('RCF_DIFF_FILTERED', raising=False)
    _staged(monkeypatch, DIFF)
    assert check_deny_list.main() == 2


def test_empty_list_fails_unless_the_flag_is_exactly_1(monkeypatch):
    monkeypatch.delenv('JAYT_DENY_LIST', raising=False)
    monkeypatch.setenv('RCF_DIFF_FILTERED', 'yes')
    _staged(monkeypatch, DIFF)
    assert check_deny_list.main() == 2


def test_empty_list_passes_in_a_factory_gate(monkeypatch):
    monkeypatch.delenv('JAYT_DENY_LIST', raising=False)
    monkeypatch.setenv('RCF_DIFF_FILTERED', '1')
    _staged(monkeypatch, DIFF)
    assert check_deny_list.main() == 0


def test_a_set_list_is_checked_in_a_factory_gate(monkeypatch):
    monkeypatch.setenv('JAYT_DENY_LIST', 'SECRETWORD')
    monkeypatch.setenv('RCF_DIFF_FILTERED', '1')
    _staged(monkeypatch, DIFF.replace('+new line without it', '+now SECRETWORD again'))
    assert check_deny_list.main() == 1
