import importlib.util
import json
import pathlib
import re

ROOT = pathlib.Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location('ci_plan', ROOT / 'tools' / 'ci_plan.py')
cp = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(cp)

STEP = [{'name': 'Set up job', 'started_at': '2026-11-10T03:17:00Z'}]


def job(os_name, conclusion, steps=STEP):
    return {'name': 'integration (%s)' % os_name, 'conclusion': conclusion, 'steps': steps}


def test_pull_request_and_dispatch_run_everything_even_when_done():
    every = {'ubuntu-latest', 'windows-latest', 'macos-latest'}
    assert cp.plan('pull_request', '', every) == cp.ALL
    assert cp.plan('workflow_dispatch', '', every) == cp.ALL


def test_nightly_leaves_macos_to_the_weekly_cron():
    assert cp.plan('schedule', '17 3 * * 1-6', set()) == ['ubuntu-latest', 'windows-latest']
    assert cp.plan('schedule', cp.WEEKLY_CRON, set()) == cp.ALL


def test_schedule_skips_oses_already_run_on_the_same_commit():
    assert cp.plan('schedule', '17 3 * * 1-6', {'ubuntu-latest', 'windows-latest'}) == []
    assert cp.plan('schedule', cp.WEEKLY_CRON, {'ubuntu-latest', 'windows-latest'}) == ['macos-latest']


def test_finished_counts_success_and_failure_but_not_jobs_never_started():
    jobs = [job('ubuntu-latest', 'success'), job('windows-latest', 'failure', steps=[]),
            job('macos-latest', 'cancelled'), {'name': 'plan', 'conclusion': 'success', 'steps': STEP}]
    assert cp.finished_os(jobs) == {'ubuntu-latest'}
    assert cp.finished_os([job('windows-latest', 'failure')]) == {'windows-latest'}


def test_job_os_ignores_other_jobs():
    assert cp.job_os('integration (macos-latest)') == 'macos-latest'
    assert cp.job_os('plan') is None
    assert cp.job_os('integration (solaris)') is None


def test_fetch_done_ignores_the_current_run_and_pull_request_runs():
    runs = {'workflow_runs': [{'id': 1, 'event': 'schedule'}, {'id': 2, 'event': 'pull_request'},
                              {'id': 3, 'event': 'workflow_dispatch'}, {'id': 9, 'event': 'schedule'}]}
    jobs = {1: [job('ubuntu-latest', 'success')], 2: [job('windows-latest', 'success')],
            3: [job('macos-latest', 'failure')], 9: [job('windows-latest', 'success')]}
    seen = []

    def api(path):
        seen.append(path)
        if '/workflows/' in path:
            assert 'head_sha=abc' in path
            return runs
        return {'jobs': jobs[int(re.search(r'/runs/(\d+)/jobs', path).group(1))]}

    assert cp.fetch_done('o/r', 'abc', '9', api=api) == {'ubuntu-latest', 'macos-latest'}
    assert not any('/runs/2/' in p or '/runs/9/' in p for p in seen)


def test_main_prints_the_github_output_line(capsys):
    assert cp.main(['--event', 'workflow_dispatch']) == 0
    out = capsys.readouterr().out.strip()
    assert out.startswith('os=') and json.loads(out[3:]) == cp.ALL


def test_weekly_cron_matches_the_workflow():
    wf = (ROOT / '.github' / 'workflows' / 'integration.yml').read_text(encoding='utf-8')
    assert '"%s"' % cp.WEEKLY_CRON in wf
