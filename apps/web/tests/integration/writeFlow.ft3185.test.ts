// Integration tier: the FT-3185 write flow end to end through the test-only harness (tests/support/writeHarness.ts, ADR 0017):
// plan from the dry run of `Ft3185Write`, backup download, confirmation, the clone write by replaying the synthetic conformance
// transcript through the machine (every host frame is compared with the recorded one), then the read-back: the harness compares
// what the simulated radio holds with the image written. The mock WebSerial port must stay untouched.
import { describe, expect, it } from 'vitest';
import { createWriteHarness, driveWriteFlow } from '../support/writeHarness.ts';
import type { HarnessOptions } from '../support/writeHarness.ts';

async function run(options: Omit<HarnessOptions, 'radio'>, typed = 'FT-3185') {
  const harness = createWriteHarness({ radio: 'ft3185', ...options });
  const port = await harness.choosePort();
  const drive = await driveWriteFlow(harness.platform, port, typed);
  return { harness, drive };
}

describe('FT-3185 write flow through the harness', () => {
  it('plan, confirmation, backup download, write with progress, verified read-back', async () => {
    const { harness, drive } = await run({});
    expect(drive.kinds.slice(0, 4)).toEqual(['plan-shown', 'backup-download', 'plan-shown', 'typed-confirmation']);
    expect(drive.kinds[4]).toBe('writing');
    expect(drive.final).toMatchObject({ kind: 'verified', message: expect.stringContaining('read-back matches') });
    expect(drive.kinds).not.toContain('failed');

    const { log } = harness;
    expect(log[0]).toBe('plan');
    expect(log.indexOf('backup:done')).toBeLessThan(log.indexOf('write:start'));
    expect(log.at(-1)).toBe('write:end');
    expect(log.indexOf('progress')).toBeGreaterThan(log.indexOf('write:start'));

    expect(drive.progress.length).toBeGreaterThan(0);
    const percents = drive.progress.map(([, p]) => p ?? 0);
    expect(percents).toEqual([...percents].sort((a, b) => a - b));

    expect(harness.downloads).toHaveLength(1);
    expect(harness.written).toEqual([{ planId: 'harness-plan-1', confirmation: 'FT-3185' }]);
    expect(harness.lastRun?.sent).toBeGreaterThan(0);
    expect(harness.port.opens).toEqual([]);
    expect(harness.port.written).toEqual([]);
  });

  it('refuses the wrong confirmation text: no write reaches the host', async () => {
    const { harness, drive } = await run({}, 'ft-3185');
    expect(drive.final?.kind).toBe('typed-confirmation');
    expect(harness.written).toEqual([]);
    expect(harness.log).not.toContain('write:start');
  });

  it('ends as failed when the radio disconnects during the write', async () => {
    const { harness, drive } = await run({ ending: 'failure' });
    expect(drive.final).toMatchObject({ kind: 'failed', result: { status: 'aborted', reason: 'disconnect' } });
    expect(drive.kinds).not.toContain('verified');
    expect(harness.port.opens).toEqual([]);
    expect(harness.port.written).toEqual([]);
  });

  it('ends as failed, never verified, when the radio does not hold the image written', async () => {
    const { harness, drive } = await run({ ending: 'mismatch' });
    expect(drive.final).toMatchObject({ kind: 'failed', result: { status: 'written_different' } });
    expect(drive.final?.kind === 'failed' && drive.final.result?.details['readback_differences']).toBeGreaterThan(0);
    expect(drive.kinds).not.toContain('verified');
    expect(harness.port.opens).toEqual([]);
    expect(harness.port.written).toEqual([]);
  });

  it('does not write when the backup download fails', async () => {
    const { harness, drive } = await run({ backupError: 'simulated download failure' });
    expect(drive.final).toMatchObject({ kind: 'typed-confirmation', backup: null });
    expect(harness.written).toEqual([]);
    expect(harness.log).toEqual(['plan', 'backup:start']);
  });
});
