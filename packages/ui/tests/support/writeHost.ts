// TEST-ONLY seam: a fake host that has the write flow, so tests can reach the write states without a real port. It lives under
// tests/support on purpose: no src/ index, package entry point or Vite entry exports it, and a build-output check
// (apps/web/tests/integration/site.test.ts) proves the web bundle does not contain it. All data is simulated: made-up plan,
// no frame, no spec table. Nothing here opens a port.
import type { Platform, ProgressAction, WritePlan, WriteResult } from '../../src/platform.js';
import { fakePlatform } from './samples.js';
import type { FakePlatform } from './samples.js';

/** Marker text of this seam; the web bundle check looks for it. */
export const WRITE_HOST_SEAM_MARKER = 'jayt-test-only-write-host-seam';

/** How the scripted write ends: the four endings of a write, a rejected call, or a refusal. */
export type ScriptedOutcome = 'verified' | 'written_different' | 'aborted' | 'rejection' | 'refused';

export interface WriteHostOptions {
  outcome?: ScriptedOutcome;
  /** The backup step the host offers: a folder (the desktop) or a download (the web tool). */
  backup?: 'folder' | 'download';
  /** `null`: the plan the machine refused (no id). */
  plan?: Partial<WritePlan> | null;
  /** Progress reports `[done, total]` the write sends before it ends. */
  progress?: [number, number][];
  /** The user cancels the backup step. */
  cancelBackup?: boolean;
  /** The backup step throws this message. */
  backupError?: string;
}

export interface WriteHostCalls {
  planned: string[];
  backups: number;
  written: { planId: string; confirmation: string }[];
}

export interface WriteHost {
  platform: FakePlatform & Platform;
  calls: WriteHostCalls;
}

export const simulatedPlan = (extra: Partial<WritePlan> = {}): WritePlan => ({
  status: 'dry_run',
  reason: null,
  details: { planned_blocks: 4 },
  radio: 'ftx1',
  model: 'FTX-1',
  port: 'simulated-port',
  fileName: 'simulated.bin',
  targetFormat: 'ftx1_image',
  targetBytes: 64,
  targetSha256: '00'.repeat(32),
  ranges: ['0x0000-0x003f'],
  allBlocks: false,
  optIns: [],
  frames: 0,
  steps: ['read the radio (backup)', 'write the planned blocks', 'read back and compare'],
  planId: 'simulated-plan-1',
  validSeconds: 600,
  confirmation: 'FTX-1',
  liveWritesEnabled: true,
  note: '',
  ...extra,
});

const resultFor = (status: string, extra: Partial<WriteResult> = {}): WriteResult => ({
  status,
  reason: null,
  details: {},
  frames: 4,
  backupPath: null,
  message: null,
  ...extra,
});

export function createWriteHost(options: WriteHostOptions = {}): WriteHost {
  const outcome = options.outcome ?? 'verified';
  const calls: WriteHostCalls = { planned: [], backups: 0, written: [] };
  const base = fakePlatform();
  const radio: NonNullable<Platform['radio']> = {
    async listPorts() {
      return [];
    },
    async identify() {
      return {};
    },
    async read() {
      throw new Error(`${WRITE_HOST_SEAM_MARKER}: no read`);
    },
    async planWrite(request) {
      calls.planned.push(request.port);
      return options.plan === null ? simulatedPlan({ status: 'refused', reason: 'simulated', planId: null }) : simulatedPlan(options.plan);
    },
    async write(request, onProgress) {
      calls.written.push(request);
      for (const [done, total] of options.progress ?? []) {
        onProgress({ type: 'progress', phase: 'write', unit: 'blocks', done, total } as ProgressAction);
      }
      switch (outcome) {
        case 'verified':
          return resultFor('completed');
        case 'written_different':
          return resultFor('written_different');
        case 'aborted':
          return resultFor('aborted', { reason: 'simulated' });
        case 'refused':
          return resultFor('refused', { reason: 'simulated' });
        case 'rejection':
          throw new Error('simulated rejection: nothing was opened or sent');
      }
    },
  };
  if ((options.backup ?? 'folder') === 'folder') {
    radio.chooseBackupDir = async () => {
      calls.backups++;
      return options.cancelBackup ? null : 'simulated-backup-folder';
    };
  } else {
    radio.downloadBackup = async () => {
      calls.backups++;
      if (options.backupError) throw new Error(options.backupError);
      return options.cancelBackup ? null : 'simulated-backup.bin';
    };
  }
  const platform = Object.assign(base, { radio });
  return { platform, calls };
}
