// Integration tier: the write flow driven through the injected fake host (tests/support/writeHost.ts, a test-only seam) in the
// order the Radio tab does it: plan shown, typed confirmation, backup (folder or download), writing with progress, and the
// endings verified, failed and refused. The Radio tab feeds the host's answers into the state model exactly like `drive` below
// (there is no DOM library in this package, see tests/e2e/README.md). The host is simulated; no radio, no port.
import { describe, expect, it } from 'vitest';
import { chooseBackupFolder, downloadBackupFile, flowPlan, flowReadiness, hasWriteFlow, planImageWrite, progressView, writeFlowTransition, writeToRadio } from '../../src/radio.js';
import type { WriteFlowEvent, WriteFlowState } from '../../src/radio.js';
import { createWriteHost, simulatedPlan } from '../support/writeHost.js';
import type { WriteHostOptions } from '../support/writeHost.js';

interface Drive {
  kinds: string[];
  final: WriteFlowState | null;
  /** The progress seen while writing: `[text, percent]`. */
  progress: [string, number | null][];
  host: ReturnType<typeof createWriteHost>;
}

/** What RadioPanel does, in order; every state it passes through is recorded. */
async function drive(options: WriteHostOptions, typed = 'FTX-1', backupFirst = true): Promise<Drive> {
  const host = createWriteHost(options);
  const { platform } = host;
  expect(hasWriteFlow(platform)).toBe(true);
  // in a box: the steps below assign it from callbacks
  const box: { flow: WriteFlowState | null } = { flow: null };
  const kinds: string[] = [];
  const progress: [string, number | null][] = [];
  const step = (e: WriteFlowEvent): void => {
    box.flow = writeFlowTransition(box.flow, e);
    kinds.push(box.flow?.kind ?? 'none');
  };
  const backup = async (): Promise<void> => {
    if (platform.radio?.chooseBackupDir) {
      const r = await chooseBackupFolder(platform);
      if (r.ok && r.value) step({ type: 'backup-done', backup: r.value });
      return;
    }
    const p = flowPlan(box.flow);
    if (!p) return;
    step({ type: 'backup-start' });
    const r = await downloadBackupFile(platform, p);
    if (r.ok && r.value) step({ type: 'backup-done', backup: r.value });
    else step({ type: 'backup-failed' });
  };

  const planned = await planImageWrite(platform, 'simulated-port');
  if (!planned.ok || !planned.value) throw new Error('the simulated host planned nothing');
  step({ type: 'planned', plan: planned.value });
  if (backupFirst) await backup();
  step({ type: 'type', text: typed });
  if (!backupFirst) await backup();
  const current = flowPlan(box.flow);
  const before = box.flow;
  step({ type: 'start' });
  if (box.flow !== before && current) {
    const r = await writeToRadio(platform, current, typed, (text, action) => {
      progress.push([text, progressView(action).percent]);
      step({ type: 'progress', text, progress: progressView(action).percent });
    });
    step(r.ok ? { type: 'result', result: r.value } : { type: 'rejected', message: r.error });
  }
  return { kinds, final: box.flow, progress, host };
}

const blocks: [number, number][] = [[1, 4], [3, 4], [4, 4]];

describe('the write flow through the injected fake host', () => {
  it.each(['folder', 'download'] as const)('reaches verified with progress (%s backup)', async (backup) => {
    const d = await drive({ backup, progress: blocks });
    expect(d.kinds).toEqual(
      backup === 'folder'
        ? ['plan-shown', 'plan-shown', 'typed-confirmation', 'writing', 'writing', 'writing', 'writing', 'verified']
        : ['plan-shown', 'backup-download', 'plan-shown', 'typed-confirmation', 'writing', 'writing', 'writing', 'writing', 'verified'],
    );
    expect(d.progress).toEqual([
      ['write: 1 of 4 blocks 25 %', 25],
      ['write: 3 of 4 blocks 75 %', 75],
      ['write: 4 of 4 blocks 100 %', 100],
    ]);
    expect(d.final).toMatchObject({ kind: 'verified', message: expect.stringContaining('read-back matches') });
    expect(d.host.calls.written).toEqual([{ planId: 'simulated-plan-1', confirmation: 'FTX-1' }]);
    expect(d.host.calls.backups).toBe(1);
  });

  it('shows the backup download state on the way and keeps the typed text across it', async () => {
    const d = await drive({ backup: 'download' }, 'FTX-1', false);
    expect(d.kinds).toContain('backup-download');
    expect(d.final?.kind).toBe('verified');
  });

  it.each([
    ['written_different', 'read-back differs'],
    ['aborted', 'half written'],
  ] as const)('ends %s as failed with the existing wording', async (outcome, text) => {
    const d = await drive({ outcome });
    expect(d.final).toMatchObject({ kind: 'failed', message: expect.stringContaining(text) });
  });

  it('ends a rejected call as failed with its message', async () => {
    const d = await drive({ outcome: 'rejection' });
    expect(d.final).toEqual({ kind: 'failed', result: null, message: expect.stringContaining('simulated rejection') });
  });

  it('ends a refusal of the host as refused, nothing written', async () => {
    const d = await drive({ outcome: 'refused' });
    expect(d.final).toMatchObject({ kind: 'refused', message: expect.stringContaining('nothing was written') });
  });

  it('shows a plan the machine refused as refused, and sends nothing', async () => {
    const d = await drive({ plan: null });
    expect(d.final).toMatchObject({ kind: 'refused', message: expect.stringContaining('The plan was refused') });
    expect(d.host.calls.written).toEqual([]);
  });

  it('never reaches the host with the wrong text or without the backup', async () => {
    for (const typed of ['ftx-1', 'FTX-1 ', ' FTX-1', '']) {
      const d = await drive({}, typed);
      expect(d.final?.kind, JSON.stringify(typed)).not.toBe('writing');
      expect(d.host.calls.written).toEqual([]);
    }
    const noBackup = await drive({ cancelBackup: true });
    expect(noBackup.final).toMatchObject({ kind: 'typed-confirmation', backup: null });
    expect(noBackup.host.calls.written).toEqual([]);
    expect(flowReadiness(noBackup.final, false).missing).toBe('choose the folder for the backup');
    const noDownload = await drive({ backup: 'download', backupError: 'simulated download failure' });
    expect(noDownload.final?.kind).toBe('typed-confirmation');
    expect(noDownload.host.calls.written).toEqual([]);
  });

  it('plans again after an ending (a plan is single use)', async () => {
    const d = await drive({});
    expect(d.final?.kind).toBe('verified');
    expect(writeFlowTransition(d.final, { type: 'planned', plan: simulatedPlan() })?.kind).toBe('plan-shown');
  });
});
