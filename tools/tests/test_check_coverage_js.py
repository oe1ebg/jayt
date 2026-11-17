"""Unit tier for the JavaScript half of tools/check_coverage.py (--js): floor logic on synthetic lcov files."""
import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
import check_coverage as C  # noqa: E402


def record(path, hits):
    """One lcov record with one DA line per entry of hits."""
    das = "".join(f"DA:{i},{h}\n" for i, h in enumerate(hits, 1))
    return f"SF:{path}\n{das}end_of_record\n"


def group(minimum, lcov="coverage/js-pkg.lcov"):
    return {"name": "pkg", "lcov": lcov, "root": "packages/pkg", "include": ["packages/pkg/src/**"],
            "exclude": ["packages/pkg/src/skip.ts"], "min": minimum}


def setup(tmp_path, lcov_text, minimum):
    """Write the lcov file and a floors file with one js group; return the floors dict."""
    if lcov_text is not None:
        (tmp_path / "coverage").mkdir(exist_ok=True)
        (tmp_path / "coverage" / "js-pkg.lcov").write_text(lcov_text, encoding="utf-8")
    return {"js": {"floors": [group(minimum)]}}


def test_below_floor_fails(tmp_path, capsys):
    floors = setup(tmp_path, record("src/a.ts", [1, 1, 1, 0]), 80)  # 75 %
    assert C.run_js(floors, tmp_path) == 1
    captured = capsys.readouterr()
    assert "MISSED" in captured.out and "FAIL" in captured.err


def test_exactly_at_floor_passes(tmp_path, capsys):
    floors = setup(tmp_path, record("src/a.ts", [1, 1, 1, 0]), 75)
    assert C.run_js(floors, tmp_path) == 0
    assert "ok" in capsys.readouterr().out


def test_above_floor_passes(tmp_path):
    floors = setup(tmp_path, record("src/a.ts", [1, 1, 1, 1, 0]), 75)  # 80 %
    assert C.run_js(floors, tmp_path) == 0


def test_missing_lcov_fails(tmp_path, capsys):
    floors = setup(tmp_path, None, 10)
    assert C.run_js(floors, tmp_path) == 1
    assert "missing" in capsys.readouterr().err


def test_empty_lcov_fails(tmp_path, capsys):
    floors = setup(tmp_path, "", 10)
    assert C.run_js(floors, tmp_path) == 1
    assert "no records" in capsys.readouterr().err


def test_no_matching_file_fails(tmp_path, capsys):
    floors = setup(tmp_path, record("lib/other.ts", [1]), 10)
    assert C.run_js(floors, tmp_path) == 1
    assert "no measured file" in capsys.readouterr().err


def test_file_outside_src_is_not_counted(tmp_path):
    text = record("src/a.ts", [1, 1]) + record("tests/x.ts", [0, 0, 0, 0, 0, 0])
    floors = setup(tmp_path, text, 100)
    assert C.run_js(floors, tmp_path) == 0


def test_excluded_file_is_not_counted(tmp_path):
    text = record("src/a.ts", [1, 1]) + record("src/skip.ts", [0, 0, 0])
    assert C.run_js(setup(tmp_path, text, 100), tmp_path) == 0


def test_total_zero_is_100_percent(tmp_path, capsys):
    floors = setup(tmp_path, record("src/types.ts", []), 100)
    assert C.run_js(floors, tmp_path) == 0
    assert "100.00" in capsys.readouterr().out


def test_absolute_and_backslash_paths_match(tmp_path):
    root = tmp_path.as_posix()
    text = record(f"{root}/packages/pkg/src/a.ts", [1, 1]) + record("src\\sub\\b.ts", [1, 1])
    assert C.run_js(setup(tmp_path, text, 100), tmp_path) == 0
    assert C.evaluate_js({"src/sub/b.ts": (1, 1), "./src/c.ts": (0, 1)}, group(50), tmp_path)[0][1] == 2


def test_lines_are_summed_over_files(tmp_path, capsys):
    text = record("src/a.ts", [1, 1, 1, 1]) + record("src/b.ts", [0, 0, 0, 0])  # 4 of 8
    assert C.run_js(setup(tmp_path, text, 50), tmp_path) == 0
    assert "4/8" in capsys.readouterr().out


def test_js_combined_with_another_mode_returns_max(tmp_path, monkeypatch):
    monkeypatch.setattr(C, "ROOT", tmp_path)
    floors = setup(tmp_path, record("src/a.ts", [1, 1]), 50)
    floors["rust"] = {"floors": []}
    floors_file = tmp_path / "floors.json"
    floors_file.write_text(json.dumps(floors), encoding="utf-8")
    missing = tmp_path / "nope.lcov"
    ok_rust = tmp_path / "rust.lcov"
    ok_rust.write_text(record("crates/x.rs", [1]), encoding="utf-8")
    base = ["--floors", str(floors_file), "--js", "--rust"]
    assert C.main(base + ["--lcov", str(ok_rust)]) == 0  # js ok, rust ok (no groups)
    assert C.main(base + ["--lcov", str(missing)]) == 1  # js ok, rust missing
    floors["js"]["floors"][0]["min"] = 100
    (tmp_path / "coverage" / "js-pkg.lcov").write_text(record("src/a.ts", [1, 0]), encoding="utf-8")
    floors_file.write_text(json.dumps(floors), encoding="utf-8")
    assert C.main(base + ["--lcov", str(ok_rust)]) == 1  # js below floor, rust ok
