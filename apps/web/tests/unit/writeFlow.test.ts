// Unit tier: the write flow of the web tool's UI, in the order the Radio tab does it, against the test-only fake host
// (packages/ui/tests/support/writeHost.ts, ADR 0017) with a download backup like the web tool would offer. No file, no port,
// no frame: the host is simulated. Checked: the states (plan shown, typed confirmation, backup download, writing with progress,
// verified, failed) and the ORDER: nothing is written before the backup step has finished and the exact confirmation is typed.
// A read-back mismatch ends failed, never verified.
import { describe, expect, it } from 'vitest';
import {
  confirmationMatches,
  describePlan,
  downloadBackupFile,
  flowPlan,
  flowReadiness,
  hasWriteFlow,
  isLegalWriteFlowEvent,
  planImageWrite,
  progressView,
  writeFlowTransition,
  writeToRadio,
} from '@jayt/ui/logic';
import type { WriteFlowEvent, WriteFlowState } from '@jayt/ui/logic';
import { createWriteHost } from '../../../../packages/ui/tests/support/writeHost.ts';
import type { WriteHostOptions } from '../../../../packages/ui/tests/support/writeHost.ts';

interface Run {
  kinds: string[];
  final: WriteFlowState | null;
  progress: [string, number | null][];
  /** Host calls in order. */
  order: string[];
  host: ReturnType<typeof createWriteHost>;
}

/** What the Radio tab does with a download-backup host; the host's calls are logged in `order`. */
async function drive(options: WriteHostOptions, typed = 'FTX-1', backupFirst = true): Promise<Run> {
  const host = createWriteHost({ backup: 'download', ...options });
  const { platform } = host;
  const radio = platform.radio;
  if (!radio?.planWrite || !radio.downloadBackup || !radio.write) throw new Error('the fake host has no write flow');
  const { planWrite, downloadBackup, write } = radio;
  const order: string[] = [];
  radio.planWrite = async (q) => {
    order.push('plan');
    return planWrite.call(radio, q);
  };
  radio.downloadBackup = async (q) => {
    order.push('backup');
    return downloadBackup.call(radio, q);
  };
  radio.write = async (q, p) => {
    order.push('write');
    return write.call(radio, q, p);
  };
  expect(hasWriteFlow(platform)).toBe(true);

  const box: { flow: WriteFlowState | null } = { flow: null };
  const kinds: string[] = [];
  const progress: [string, number | null][] = [];
  const step = (e: WriteFlowEvent): void => {
    box.flow = writeFlowTransition(box.flow, e);
    kinds.push(box.flow?.kind ?? 'none');
  };
  const backup = async (): Promise<void> => {
    const p = flowPlan(box.flow);
    if (!p) return;
    step({ type: 'backup-start' });
    const r = await downloadBackupFile(platform, p);
    if (r.ok && r.value) step({ type: 'backup-done', backup: r.value });
    else step({ type: 'backup-failed' });
  };

  const planned = await planImageWrite(platform, 'simulated-port');
  if (!planned.ok || !planned.value) throw new Error('the fake host planned nothing');
  step({ type: 'planned', plan: planned.value });
  if (backupFirst) await backup();
  step({ type: 'type', text: typed });
  if (!backupFirst) await backup();
  const current = flowPlan(box.flow);
  const before = box.flow;
  step({ type: 'start' });
  if (box.flow !== before && current) {
    const r = await writeToRadio(platform, current, typed, (text, action) => {
      const view = progressView(action);
      progress.push([text, view.percent]);
      step({ type: 'progress', text, progress: view.percent });
    });
    step(r.ok ? { type: 'result', result: r.value } : { type: 'rejected', message: r.error });
  }
  return { kinds, final: box.flow, progress, order, host };
}

const blocks: [number, number][] = [
  [1, 4],
  [3, 4],
  [4, 4],
];

describe('the write flow of the web tool through the fake host', () => {
  it('shows the plan first, with what the user must read before anything is sent', async () => {
    const host = createWriteHost({ backup: 'download' });
    const planned = await planImageWrite(host.platform, 'simulated-port');
    if (!planned.ok || !planned.value) throw new Error('no plan');
    expect(planned.value.status).toBe('dry_run');
    const first = writeFlowTransition(null, { type: 'planned', plan: planned.value });
    expect(first).toMatchObject({ kind: 'plan-shown', backup: null });
    const rows = describePlan((first as Extract<WriteFlowState, { kind: 'plan-shown' }>).plan);
    expect(rows.map(([label]) => label)).toEqual(expect.arrayContaining(['Image', 'SHA-256', 'Radio']));
    expect(host.calls.written).toEqual([]);
  });

  it('refuses the wrong confirmation text and sends nothing', async () => {
    for (const typed of ['ftx-1', 'FTX-1 ', ' FTX-1', 'FTX1', '']) {
      const run = await drive({}, typed);
      expect(run.final?.kind, JSON.stringify(typed)).not.toBe('writing');
      expect(run.final?.kind, JSON.stringify(typed)).not.toBe('verified');
      expect(run.order, JSON.stringify(typed)).not.toContain('write');
      expect(run.host.calls.written).toEqual([]);
    }
    // writeToRadio itself checks the text before the host sees it
    const host = createWriteHost({ backup: 'download' });
    const planned = await planImageWrite(host.platform, 'simulated-port');
    if (!planned.ok || !planned.value) throw new Error('no plan');
    expect(confirmationMatches(planned.value, 'ftx-1')).toBe(false);
    const refused = await writeToRadio(host.platform, planned.value, 'ftx-1');
    expect(refused).toMatchObject({ ok: false, error: expect.stringContaining('does not match') });
    expect(host.calls.written).toEqual([]);
  });

  it('accepts the exact confirmation text', async () => {
    const run = await drive({ progress: blocks });
    expect(run.host.calls.written).toEqual([{ planId: 'simulated-plan-1', confirmation: 'FTX-1' }]);
    expect(run.kinds).toContain('typed-confirmation');
    expect(run.kinds).toContain('writing');
  });

  it('offers the backup as a download, and the flow goes through backup-download before the write', async () => {
    const run = await drive({ progress: blocks });
    expect(run.kinds.slice(0, 4)).toEqual(['plan-shown', 'backup-download', 'plan-shown', 'typed-confirmation']);
    expect(run.host.calls.backups).toBe(1);
  });

  it('never sends the write before the backup step has finished and the right text is typed', async () => {
    const run = await drive({ progress: blocks });
    expect(run.order).toEqual(['plan', 'backup', 'write']);
    expect(run.order.indexOf('backup')).toBeLessThan(run.order.indexOf('write'));

    // the text typed first and the backup afterwards: the write still comes last
    const late = await drive({ progress: blocks }, 'FTX-1', false);
    expect(late.order).toEqual(['plan', 'backup', 'write']);

    // a cancelled or failed backup: no write
    for (const options of [{ cancelBackup: true }, { backupError: 'simulated download failure' }]) {
      const run2 = await drive(options);
      expect(run2.order).toEqual(['plan', 'backup']);
      expect(run2.final).toMatchObject({ kind: 'typed-confirmation', backup: null });
      expect(run2.host.calls.written).toEqual([]);
      expect(flowReadiness(run2.final, false).ready).toBe(false);
    }
  });

  it('keeps the Write button off, and the start event illegal, until both the backup and the exact text are there', async () => {
    const host = createWriteHost({ backup: 'download' });
    const planned = await planImageWrite(host.platform, 'simulated-port');
    if (!planned.ok || !planned.value) throw new Error('no plan');
    let flow = writeFlowTransition(null, { type: 'planned', plan: planned.value });
    expect(isLegalWriteFlowEvent(flow, { type: 'start' })).toBe(false);
    flow = writeFlowTransition(flow, { type: 'type', text: 'FTX-1' });
    // the right text but no backup
    expect(flowReadiness(flow, false)).toMatchObject({ ready: false });
    expect(isLegalWriteFlowEvent(flow, { type: 'start' })).toBe(false);
    expect(writeFlowTransition(flow, { type: 'start' })).toBe(flow);
    // the backup but the wrong text
    let other = writeFlowTransition(writeFlowTransition(null, { type: 'planned', plan: planned.value }), { type: 'backup-done', backup: 'b.bin' });
    other = writeFlowTransition(other, { type: 'type', text: 'ftx-1' });
    expect(flowReadiness(other, false).ready).toBe(false);
    expect(isLegalWriteFlowEvent(other, { type: 'start' })).toBe(false);
    // both
    const both = writeFlowTransition(other, { type: 'type', text: 'FTX-1' });
    expect(flowReadiness(both, false)).toEqual({ ready: true, missing: '' });
    expect(isLegalWriteFlowEvent(both, { type: 'start' })).toBe(true);
  });

  it('writes with progress and ends verified when the read-back matches', async () => {
    const run = await drive({ progress: blocks });
    expect(run.progress).toEqual([
      ['write: 1 of 4 blocks 25 %', 25],
      ['write: 3 of 4 blocks 75 %', 75],
      ['write: 4 of 4 blocks 100 %', 100],
    ]);
    expect(run.kinds.filter((k) => k === 'writing')).toHaveLength(4);
    expect(run.final).toMatchObject({ kind: 'verified', message: expect.stringContaining('read-back matches') });
  });

  it('ends a write failure as failed, never verified', async () => {
    for (const outcome of ['aborted', 'rejection'] as const) {
      const run = await drive({ outcome, progress: blocks });
      expect(run.final?.kind, outcome).toBe('failed');
      expect(run.kinds, outcome).not.toContain('verified');
    }
    const rejected = await drive({ outcome: 'rejection' });
    expect(rejected.final).toEqual({ kind: 'failed', result: null, message: expect.stringContaining('simulated rejection') });
    const aborted = await drive({ outcome: 'aborted' });
    expect(aborted.final).toMatchObject({ kind: 'failed', message: expect.stringContaining('half written') });
  });

  it('ends a read-back mismatch as failed with the read-back wording, never verified', async () => {
    const run = await drive({ outcome: 'written_different', progress: blocks });
    expect(run.final).toMatchObject({ kind: 'failed', message: expect.stringContaining('read-back differs') });
    expect(run.kinds).not.toContain('verified');
    expect(run.final?.kind).not.toBe('verified');
  });
});
