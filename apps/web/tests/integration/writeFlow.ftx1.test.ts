// Integration tier: the FTX-1 write flow end to end through the test-only harness (tests/support/writeHarness.ts, ADR 0017):
// the harness plans with the dry run of `Ftx1Write`, offers the backup as a download, and writes by replaying the synthetic
// conformance transcript of the radio through the machine (every host frame is compared with the recorded one, so a frame
// that differs fails the run). The mock WebSerial port is chosen in the (mock) dialog and must stay untouched.
import { describe, expect, it } from 'vitest';
import { createWriteHarness, driveWriteFlow } from '../support/writeHarness.ts';
import type { HarnessOptions } from '../support/writeHarness.ts';

async function run(options: Omit<HarnessOptions, 'radio'>, typed = 'FTX-1') {
  const harness = createWriteHarness({ radio: 'ftx1', ...options });
  const port = await harness.choosePort();
  const drive = await driveWriteFlow(harness.platform, port, typed);
  return { harness, drive };
}

describe('FTX-1 write flow through the harness', () => {
  it('plan, confirmation, backup download, write with progress, verified read-back', async () => {
    const { harness, drive } = await run({});
    expect(drive.kinds.slice(0, 4)).toEqual(['plan-shown', 'backup-download', 'plan-shown', 'typed-confirmation']);
    expect(drive.kinds[4]).toBe('writing');
    expect(drive.final).toMatchObject({ kind: 'verified', message: expect.stringContaining('read-back matches') });
    expect(drive.kinds).not.toContain('failed');

    // order of the host calls: plan, the whole backup step, then the write; progress only inside the write
    const { log } = harness;
    expect(log[0]).toBe('plan');
    expect(log.indexOf('backup:done')).toBeLessThan(log.indexOf('write:start'));
    expect(log.at(-1)).toBe('write:end');
    expect(log.indexOf('progress')).toBeGreaterThan(log.indexOf('write:start'));

    expect(drive.progress.length).toBeGreaterThan(0);
    const percents = drive.progress.map(([, p]) => p ?? 0);
    // the machine reports several phases (backup, write, read-back), each from 0 to 100: a value only goes down when a phase starts
    for (const p of percents) expect(p).toBeGreaterThanOrEqual(0);
    for (const p of percents) expect(p).toBeLessThanOrEqual(100);
    expect(percents.at(-1)).toBe(100);

    expect(harness.downloads).toHaveLength(1);
    expect(harness.downloads[0]?.bytes.length).toBeGreaterThan(0);
    expect(harness.written).toEqual([{ planId: 'harness-plan-1', confirmation: 'FTX-1' }]);
    // the machine sent its frames to the simulated radio; the mock port saw nothing
    expect(harness.lastRun?.sent).toBeGreaterThan(0);
    expect(harness.port.opens).toEqual([]);
    expect(harness.port.written).toEqual([]);
  });

  it('refuses the wrong confirmation text: no write reaches the host', async () => {
    const { harness, drive } = await run({}, 'ftx-1');
    expect(drive.final?.kind).toBe('typed-confirmation');
    expect(harness.written).toEqual([]);
    expect(harness.log).not.toContain('write:start');
    expect(harness.port.opens).toEqual([]);
  });

  it('ends as failed when the radio stops acknowledging (write failure)', async () => {
    const { harness, drive } = await run({ ending: 'failure' });
    expect(drive.final).toMatchObject({ kind: 'failed', result: { status: 'aborted', reason: 'no_ack' } });
    expect(drive.kinds).not.toContain('verified');
    expect(harness.log.at(-1)).toBe('write:end');
    expect(harness.port.opens).toEqual([]);
    expect(harness.port.written).toEqual([]);
  });

  it('ends as failed, never verified, when the read-back differs', async () => {
    const { harness, drive } = await run({ ending: 'mismatch' });
    expect(drive.final).toMatchObject({ kind: 'failed', result: { status: 'written_different' } });
    expect(drive.kinds).not.toContain('verified');
    expect(harness.lastRun?.end).toMatchObject({ status: 'written_different' });
    expect(harness.port.opens).toEqual([]);
    expect(harness.port.written).toEqual([]);
  });

  it('does not write when the backup download is cancelled', async () => {
    const { harness, drive } = await run({ cancelBackup: true });
    expect(drive.final).toMatchObject({ kind: 'typed-confirmation', backup: null });
    expect(harness.written).toEqual([]);
    expect(harness.log).toEqual(['plan', 'backup:start']);
  });

  it('refuses a plan for a port the user did not choose', async () => {
    const harness = createWriteHarness({ radio: 'ftx1' });
    await expect(harness.platform.radio?.planWrite?.({ port: 'web-serial-9' })).rejects.toThrow(/choose the port first/);
    expect(harness.log).toEqual([]);
  });
});
