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
