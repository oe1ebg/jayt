// Unit tier: the logic behind the write section of the Radio tab (plan an image, choose the backup folder, type the radio's
// name, write) as the component shows it: the states the Write button goes through, the typed confirmation, what is
// refused before the host is asked, and how an ending is worded. A fake platform; nothing here talks to a radio.
import { describe, expect, it } from 'vitest';
import type { Platform, ProgressAction, WritePlan, WriteResult } from '../../src/platform.js';
import {
  chooseBackupFolder,
  confirmationMatches,
  describePlan,
  describeWriteResult,
  downloadBackupFile,
  hasWriteFlow,
  isWritablePlan,
  planImageWrite,
  planRefusalText,
  writeReadiness,
  writeToRadio,
} from '../../src/radio.js';
import { fakePlatform } from '../support/samples.js';

const plan = (extra: Partial<WritePlan> = {}): WritePlan => ({
  status: 'dry_run',
  reason: null,
  details: { planned_blocks: 12 },
  radio: 'ftx1',
  model: 'FTX-1',
  port: '/dev/cu.fake',
  fileName: 'image.bin',
  targetFormat: 'ftx1_image',
  targetBytes: 1000,
  targetSha256: 'ab'.repeat(32),
  ranges: ['0x1000-0x1fff'],
  allBlocks: false,
  optIns: [],
  frames: 0,
  steps: ['read the radio', 'write'],
  planId: 'jayt-plan-1',
  validSeconds: 600,
  confirmation: 'FTX-1',
  liveWritesEnabled: false,
  note: '',
  ...extra,
});

const result = (extra: Partial<WriteResult> = {}): WriteResult => ({
  status: 'completed',
  reason: null,
  details: {},
  frames: 5,
  backupPath: null,
  message: null,
  ...extra,
});

interface Calls {
  planned: string[];
  chose: number;
  written: { planId: string; confirmation: string }[];
}

function platformWith(parts: {
  plan?: () => Promise<WritePlan | null>;
  dir?: () => Promise<string | null>;
  write?: (r: { planId: string; confirmation: string }, on: (p: ProgressAction) => void) => Promise<WriteResult>;
}): { platform: Platform; calls: Calls } {
  const calls: Calls = { planned: [], chose: 0, written: [] };
  const platform: Platform = {
    ...fakePlatform(),
    radio: {
      async listPorts() {
        return [];
      },
      async identify() {
        return {};
      },
      async read() {
        throw new Error('no read');
      },
      planWrite: async (r) => {
        calls.planned.push(r.port);
        return (parts.plan ?? (async () => plan()))();
      },
      chooseBackupDir: async () => {
        calls.chose++;
        return (parts.dir ?? (async () => '/backups'))();
      },
      write: async (r, on) => {
        calls.written.push(r);
        return (parts.write ?? (async () => result()))(r, on);
      },
    },
  };
  return { platform, calls };
}

describe('the write flow is offered only by a host that has all three steps', () => {
  it('is there for a host with plan, folder and write; not for the viewer, a read-only radio or a half set', () => {
    expect(hasWriteFlow(platformWith({}).platform)).toBe(true);
    expect(hasWriteFlow(fakePlatform())).toBe(false);
    const full = platformWith({}).platform;
    const readOnly: Platform = { ...full, radio: { listPorts: async () => [], identify: async () => ({}), read: async () => ({ image: null, details: {} }) } };
    expect(hasWriteFlow(readOnly)).toBe(false);
    const noWrite = { ...full.radio!, write: undefined } as unknown as NonNullable<Platform['radio']>;
    expect(hasWriteFlow({ ...full, radio: noWrite })).toBe(false);
    const noDir = { ...full.radio!, chooseBackupDir: undefined } as unknown as NonNullable<Platform['radio']>;
    expect(hasWriteFlow({ ...full, radio: noDir })).toBe(false);
  });

  it('answers every step with an error on a host without it, and asks nothing', async () => {
    const p = fakePlatform();
    expect(await planImageWrite(p, 'x')).toEqual({ ok: false, error: 'this host cannot write to a radio' });
    expect(await chooseBackupFolder(p)).toEqual({ ok: false, error: 'this host cannot write to a radio' });
    expect((await writeToRadio(p, plan(), 'FTX-1')).ok).toBe(false);
  });
});

describe('planning', () => {
  it('asks the host with the port only (the host asks the user for the image) and returns the plan', async () => {
    const { platform, calls } = platformWith({});
    const r = await planImageWrite(platform, '/dev/cu.fake');
    expect(r).toEqual({ ok: true, value: plan() });
    expect(calls.planned).toEqual(['/dev/cu.fake']);
  });

  it('does not ask without a port, passes a cancel on as null and a refusal of the host as an error', async () => {
    const a = platformWith({});
    expect((await planImageWrite(a.platform, '')).ok).toBe(false);
    expect(a.calls.planned).toEqual([]);
    expect(await planImageWrite(platformWith({ plan: async () => null }).platform, 'p')).toEqual({ ok: true, value: null });
    const bad = await planImageWrite(
      platformWith({
        plan: async () => {
          throw new Error('the file fails the check with 1 error(s); nothing was opened or sent');
        },
      }).platform,
      'p',
    );
    expect(bad).toEqual({ ok: false, error: expect.stringContaining('fails the check') });
  });

  it('knows a plan the machine refused: no id, nothing to write', () => {
    const refused = plan({ status: 'refused', reason: 'link_change', planId: null });
    expect(isWritablePlan(refused)).toBe(false);
    expect(isWritablePlan(plan())).toBe(true);
    expect(isWritablePlan(null)).toBe(false);
    expect(isWritablePlan(plan({ planId: null }))).toBe(false);
    expect(planRefusalText(refused)).toContain('link_change');
    expect(planRefusalText(refused)).toContain('nothing was opened or sent');
  });

  it('shows the plan: image, digest, radio, blocks, ranges, what is written, and that no frame was sent', () => {
    const rows = new Map(describePlan(plan()));
    expect(rows.get('Image')).toBe('image.bin (ftx1_image, 1000 bytes)');
    expect(rows.get('SHA-256')).toBe('ab'.repeat(32));
    expect(rows.get('Radio')).toBe('FTX-1 on /dev/cu.fake');
    expect(rows.get('Planned blocks')).toBe('12');
    expect(rows.get('Address ranges')).toBe('0x1000-0x1fff');
    expect(rows.get('Write')).toBe('only the planned blocks that differ from the backup');
    expect(rows.get('Frames sent so far')).toBe('0');
    expect(rows.has('Opt-ins')).toBe(false);
    const more = new Map(describePlan(plan({ allBlocks: true, optIns: ['rt_extra'], ranges: Array.from({ length: 20 }, (_, i) => `r${i}`) })));
    expect(more.get('Write')).toBe('every planned block');
    expect(more.get('Opt-ins')).toBe('rt_extra');
    expect(more.get('Address ranges')).toContain('(20 in all)');
  });
});

describe('the confirmation', () => {
  it('is the radio model of the plan, exactly: no other case, no blanks, not the other radio', () => {
    expect(confirmationMatches(plan(), 'FTX-1')).toBe(true);
    for (const typed of ['', 'ftx1', 'FTX-1 ', ' FTX-1', 'FT-3185', 'ftx-1', 'FTX1']) expect(confirmationMatches(plan(), typed)).toBe(false);
    expect(confirmationMatches(plan({ confirmation: 'FT-3185' }), 'FT-3185')).toBe(true);
    expect(confirmationMatches(plan({ confirmation: '' }), '')).toBe(false);
    expect(confirmationMatches(null, 'FTX-1')).toBe(false);
  });
});

describe('the states of the Write button, in the order the user works', () => {
  it('needs a plan, then a folder, then the typed name, and never while an operation runs', () => {
    expect(writeReadiness(null, null, '', false)).toEqual({ ready: false, missing: 'choose the image to write and look at the plan' });
    expect(writeReadiness(plan(), null, '', false).missing).toBe('choose the folder for the backup');
    expect(writeReadiness(plan(), '', 'FTX-1', false).missing).toBe('choose the folder for the backup');
    expect(writeReadiness(plan(), '/b', '', false).missing).toBe('type FTX-1 to confirm');
    expect(writeReadiness(plan(), '/b', 'ftx1', false).ready).toBe(false);
    expect(writeReadiness(plan(), '/b', 'FTX-1', false)).toEqual({ ready: true, missing: '' });
    expect(writeReadiness(plan(), '/b', 'FTX-1', true)).toEqual({ ready: false, missing: 'a radio operation is running' });
  });

  it('is never ready for a refused plan, whatever else is given', () => {
    const refused = plan({ status: 'refused', reason: 'link_change', planId: null });
    expect(writeReadiness(refused, '/b', 'FTX-1', false)).toEqual({ ready: false, missing: 'the plan was refused; there is nothing to write' });
  });

  it('chooses the backup folder through the host; a cancel is null', async () => {
    const a = platformWith({});
    expect(await chooseBackupFolder(a.platform)).toEqual({ ok: true, value: '/backups' });
    expect(a.calls.chose).toBe(1);
    expect(await chooseBackupFolder(platformWith({ dir: async () => null }).platform)).toEqual({ ok: true, value: null });
    const bad = await chooseBackupFolder(
      platformWith({
        dir: async () => {
          throw new Error('/x is not writable');
        },
      }).platform,
    );
    expect(bad).toEqual({ ok: false, error: expect.stringContaining('not writable') });
  });
});

describe('writing', () => {
  it('sends the plan id and the typed text to the host, nothing else, and passes progress on as text', async () => {
    const { platform, calls } = platformWith({
      write: async (_r, on) => {
        on({ type: 'progress', phase: 'write', unit: 'blocks', done: 3, total: 4 });
        return result({ backupPath: '/backups/b.bin' });
      },
    });
    const lines: string[] = [];
    const r = await writeToRadio(platform, plan(), 'FTX-1', (t) => lines.push(t));
    expect(r).toEqual({ ok: true, value: result({ backupPath: '/backups/b.bin' }) });
    expect(calls.written).toEqual([{ planId: 'jayt-plan-1', confirmation: 'FTX-1' }]);
    expect(lines).toEqual(['write: 3 of 4 blocks 75 %']);
  });

  it('does not reach the host with a wrong text or a refused plan', async () => {
    const { platform, calls } = platformWith({});
    for (const typed of ['', 'ftx1', 'FT-3185']) {
      const r = await writeToRadio(platform, plan(), typed);
      expect(r).toEqual({ ok: false, error: 'the confirmation does not match FTX-1: nothing was sent' });
    }
    const refused = await writeToRadio(platform, plan({ status: 'refused', planId: null }), 'FTX-1');
    expect(refused.ok).toBe(false);
    expect(calls.written).toEqual([]);
  });

  it('shows the host refusal (live writes are not enabled in this build) as the error', async () => {
    const { platform } = platformWith({
      write: async () => {
        throw new Error('live writes are not enabled in this build: ... Nothing was opened or sent');
      },
    });
    const r = await writeToRadio(platform, plan(), 'FTX-1');
    expect(r).toEqual({ ok: false, error: expect.stringContaining('live writes are not enabled in this build') });
  });
});

describe('the backup as a download (hosts without a folder dialog)', () => {
  const withDownload = (download: NonNullable<NonNullable<Platform['radio']>['downloadBackup']>): Platform => {
    const full = platformWith({}).platform;
    const radio = { ...full.radio!, downloadBackup: download };
    delete radio.chooseBackupDir;
    return { ...full, radio };
  };

  it('counts as the backup step of the write flow, in place of the folder', () => {
    expect(hasWriteFlow(withDownload(async () => 'b.bin'))).toBe(true);
  });

  it('asks the host with the plan id only and passes the offered name, a cancel and a failure on', async () => {
    const asked: string[] = [];
    const p = withDownload(async (r) => {
      asked.push(r.planId);
      return 'backup.bin';
    });
    expect(await downloadBackupFile(p, plan())).toEqual({ ok: true, value: 'backup.bin' });
    expect(asked).toEqual(['jayt-plan-1']);
    expect(await downloadBackupFile(withDownload(async () => null), plan())).toEqual({ ok: true, value: null });
    const bad = await downloadBackupFile(
      withDownload(async () => {
        throw new Error('the backup read failed');
      }),
      plan(),
    );
    expect(bad).toEqual({ ok: false, error: expect.stringContaining('backup read failed') });
  });

  it('does not ask for a refused plan or on a host without the download', async () => {
    const asked: string[] = [];
    const p = withDownload(async (r) => {
      asked.push(r.planId);
      return 'x';
    });
    expect((await downloadBackupFile(p, plan({ status: 'refused', planId: null }))).ok).toBe(false);
    expect(asked).toEqual([]);
    expect(await downloadBackupFile(platformWith({}).platform, plan())).toEqual({ ok: false, error: 'this host cannot provide a backup download' });
  });
});

describe('how an ending is worded', () => {
  it('says what happened and where the backup is', () => {
    expect(describeWriteResult(result({ backupPath: '/b/x.bin' }))).toBe('The radio was written and the read-back matches the image. Backup: /b/x.bin.');
    expect(describeWriteResult(result({ status: 'written_different', message: 'the read-back differs. Backup: /b' }))).toBe('the read-back differs. Backup: /b');
    expect(describeWriteResult(result({ status: 'written_different' }))).toContain('read-back differs');
    expect(describeWriteResult(result({ status: 'aborted', reason: 'disconnect' }))).toContain('half written');
    expect(describeWriteResult(result({ status: 'refused', reason: 'model_mismatch' }))).toBe('The write was refused (model_mismatch); nothing was written.');
    expect(describeWriteResult(result({ status: 'odd' }))).toBe('The write ended as odd.');
  });
});
