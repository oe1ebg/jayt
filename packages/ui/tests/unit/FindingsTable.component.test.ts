// @vitest-environment jsdom
// Unit tier: the findings table of a check, on made-up findings.
import { cleanup, render, screen, within } from '@testing-library/svelte';
import { afterEach, describe, expect, it } from 'vitest';
import FindingsTable from '../../src/components/FindingsTable.svelte';
import { summarize } from '../../src/findings.js';
import type { CheckReport } from 'jayt';

afterEach(cleanup);

const report = (findings: Array<Record<string, unknown>>): CheckReport => ({ ok: findings.length === 0, findings, notes: [] }) as unknown as CheckReport;

describe('FindingsTable', () => {
  it('shows nothing for a check without findings', () => {
    render(FindingsTable, { props: { summary: summarize(report([])) } });
    expect(screen.queryByRole('table')).toBeNull();
  });

  it('lists the findings with errors first, and where and why', () => {
    const summary = summarize(
      report([
        { severity: 'warning', code: 'W-MADE-UP', rule: 'r1', message: 'made-up warning text', path: 'settings.made_up', region: null, offset: null },
        { severity: 'error', code: 'E-MADE-UP', rule: 'r2', message: 'made-up error text', path: null, region: 'made_up_region', offset: 255 },
      ]),
    );
    render(FindingsTable, { props: { summary } });
    expect(screen.getByRole('table')).toBeTruthy();
    for (const h of ['Severity', 'Code', 'Where', 'Message']) expect(screen.getByRole('columnheader', { name: h })).toBeTruthy();
    const rows = screen.getAllByRole('row').slice(1);
    expect(rows).toHaveLength(2);
    expect(within(rows[0]!).getByText('E-MADE-UP')).toBeTruthy();
    expect(within(rows[0]!).getByText('made_up_region · offset 0xFF')).toBeTruthy();
    expect(within(rows[1]!).getByText('W-MADE-UP')).toBeTruthy();
    expect(within(rows[1]!).getByText('made-up warning text')).toBeTruthy();
  });
});
