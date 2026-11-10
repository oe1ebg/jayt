#!/usr/bin/env python3
"""Decide which operating systems the integration workflow runs on (SPEC R19; CI minutes while private).

Prints `os=<JSON list>` for $GITHUB_OUTPUT. An empty list skips the matrix.

- pull_request (labelled `full-ci`) and workflow_dispatch: all three OSes, always.
- schedule: Ubuntu and Windows every night, macOS only on the weekly cron (macOS bills 10x). An OS is left out
  when a scheduled or manual integration run already ran its job to the end (success or failure) on the same
  commit: an unchanged `main` is not built again night after night. Jobs GitHub never started (spending limit,
  cancelled) do not count, so they run the next night. A manual run (workflow_dispatch) always forces a full run.

Usage: uv run tools/ci_plan.py --event schedule --schedule "17 3 * * 0" --sha <sha> --repo owner/name
"""
import argparse
import json
import subprocess
import sys

ALL = ['ubuntu-latest', 'windows-latest', 'macos-latest']
NIGHTLY = ['ubuntu-latest', 'windows-latest']
WEEKLY_CRON = '17 3 * * 0'  # must match the weekly entry of .github/workflows/integration.yml
WORKFLOW = 'integration.yml'


def wanted(event, schedule):
    if event != 'schedule':
        return list(ALL)
    return list(ALL) if schedule == WEEKLY_CRON else list(NIGHTLY)


def job_os(name):
    """'integration (macos-latest)' -> 'macos-latest'; None for any other job (the plan job itself)."""
    if '(' in name and name.endswith(')'):
        os_name = name[name.rindex('(') + 1:-1]
        if os_name in ALL:
            return os_name
    return None


def finished_os(jobs):
    """OSes whose integration job ran to the end: success or failure, with at least one step started."""
    done = set()
    for job in jobs:
        os_name = job_os(job.get('name', ''))
        if os_name is None or job.get('conclusion') not in ('success', 'failure'):
            continue
        if any(step.get('started_at') for step in job.get('steps') or []):
            done.add(os_name)
    return done


def plan(event, schedule, done):
    return [os_name for os_name in wanted(event, schedule) if event != 'schedule' or os_name not in done]


def gh_json(path):
    out = subprocess.run(['gh', 'api', path], check=True, capture_output=True, text=True, encoding='utf-8')
    return json.loads(out.stdout)


def fetch_done(repo, sha, current_run_id, api=gh_json):
    """OSes already run to the end on `sha` by earlier scheduled or manual runs of the integration workflow."""
    runs = api('repos/%s/actions/workflows/%s/runs?head_sha=%s&per_page=50' % (repo, WORKFLOW, sha))
    done = set()
    for run in runs.get('workflow_runs', []):
        if str(run.get('id')) == str(current_run_id) or run.get('event') not in ('schedule', 'workflow_dispatch'):
            continue
        done |= finished_os(api('repos/%s/actions/runs/%s/jobs?per_page=100' % (repo, run['id'])).get('jobs', []))
    return done


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    p.add_argument('--event', required=True)
    p.add_argument('--schedule', default='')
    p.add_argument('--sha', default='')
    p.add_argument('--repo', default='')
    p.add_argument('--run-id', default='')
    a = p.parse_args(argv)
    done = set()
    if a.event == 'schedule':
        if not (a.sha and a.repo):
            p.error('--sha and --repo are required for a scheduled run')
        done = fetch_done(a.repo, a.sha, a.run_id)
    result = plan(a.event, a.schedule, done)
    for os_name in wanted(a.event, a.schedule):
        if os_name not in result:
            print('%s: already ran on %s, skipped' % (os_name, a.sha[:12]), file=sys.stderr)
    print('os=%s' % json.dumps(result))
    return 0


if __name__ == '__main__':
    sys.exit(main())
