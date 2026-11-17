// TEST-ONLY seam (ADR 0017): a write-capable host for the web tool's write flow, so tests can reach the write states without a
// real port. Only test files import this module. Nothing under src/, no package entry, no Vite entry and no build config
// imports it (a build-output check proves the web bundle does not contain WRITE_HARNESS_SEAM).
//
// What it composes: a WebSerial mock port (the port the user "chooses" in the dialog, through the production `createWebRadio`),
// the Ftx1Write / Ft3185Write machines of the `jayt` package, and the replay of a synthetic conformance transcript as the
// simulated radio. It builds no frames and holds no spec table: every frame comes from a Write machine, every radio answer
// from the transcript. It opens no port: the mock port is only chosen, and tests assert it saw no open and no byte.
import { createBrowserPlatform } from '../../../../packages/ui/src/browserPlatform.ts';
import { sha256 } from '../../../../packages/jayt-js/tests/support/conformance.ts';
import { images, readTranscript, replay, writeMachineFor } from '../../../../packages/jayt-js/tests/support/replay.ts';
import type { Replayed, Transcript } from '../../../../packages/jayt-js/tests/support/replay.ts';
import type { Platform, ProgressAction, RadioPlatform, WritePlan, WriteResult } from '@jayt/ui';
import { chooseBackupFolder, downloadBackupFile, flowPlan, planImageWrite, progressView, writeFlowTransition, writeToRadio } from '@jayt/ui/logic';
import type { WriteFlowEvent, WriteFlowState } from '@jayt/ui/logic';
import { createWebRadio, radioUsbFilters } from '../../src/webRadio.ts';
import { MockSerial, MockSerialPort } from './mockSerial.ts';

/** Marker text of this seam; the web bundle check looks for it. */
export const WRITE_HARNESS_SEAM = "jayt-test-only-write-seam";

export type HarnessRadio = 'ftx1' | 'ft3185';
/** How the simulated write ends: read back and verified, the radio stops answering, or the read-back differs. */
export type HarnessEnding = 'verified' | 'failure' | 'mismatch';

export interface HarnessOptions {
  radio: HarnessRadio;
  ending?: HarnessEnding;
  /** The user cancels the backup download. */
  cancelBackup?: boolean;
  /** The backup download throws this message. */
  backupError?: string;
}

/** The synthetic transcripts of `conformance/protocol/` each ending replays. */
const SCENARIOS: Record<HarnessRadio, Record<HarnessEnding, string>> = {
  ftx1: { verified: 'ftx1_write_ok', failure: 'ftx1_write_no_ack', mismatch: 'ftx1_write_readback_differs' },
  // the FT-3185 clone has no read-back inside the machine: the harness compares what the simulated radio holds afterwards
  ft3185: { verified: 'ft3185_write_ok', failure: 'ft3185_write_disconnect', mismatch: 'ft3185_write_ok' },
};

const MODEL: Record<HarnessRadio, string> = { ftx1: 'FTX-1', ft3185: 'FT-3185' };

export interface WriteHarness {
  platform: Platform;
  /** The mock port the dialog hands out: a test asserts it was never opened and nothing was written to it. */
  port: MockSerialPort;
  /** Host calls in the order they happened: `plan`, `backup:start`, `backup:done`, `write:start`, `progress`, `write:end`. */
  log: string[];
  /** The files the backup step offered the user. */
  downloads: { name: string; bytes: Uint8Array }[];
  /** The `{ planId, confirmation }` of every write that reached the host. */
  written: { planId: string; confirmation: string }[];
  /** What the machine did in the last write: frames sent and the actions it produced. */
  lastRun: Replayed | null;
  /** The user picks the port in the (mock) dialog; returns the name the host gave it. */
  choosePort(): Promise<string>;
}

interface PlanRecord {
  transcript: Transcript;
  plan: WritePlan;
  backupDone: boolean;
  used: boolean;
}

/** The ending of a run, as far as the harness reads it. */
interface EndView {
  type: string;
  status: string;
  reason?: string | null;
  details?: Record<string, unknown>;
}
const endOf = (run: Replayed): EndView => run.end as unknown as EndView;

const free = (machine: unknown): void => (machine as { free?: () => void }).free?.();

const differing = (a: Uint8Array, b: Uint8Array): number => {
  let n = Math.abs(a.length - b.length);
  for (let i = 0; i < Math.min(a.length, b.length); i++) if (a[i] !== b[i]) n++;
  return n;
};

export function createWriteHarness(options: HarnessOptions): WriteHarness {
  const ending = options.ending ?? 'verified';
  const file = `${SCENARIOS[options.radio][ending]}.transcript.json`;
  const filters = radioUsbFilters();
  const ids = filters[options.radio === 'ftx1' ? 0 : 1];
  if (!ids) throw new Error('the protocol dictionaries name no USB ids');
  const port = new MockSerialPort(ids);
  const serial = new MockSerial([port]);
  const web = createWebRadio(() => ({ navigator: { serial } }));
  const log: string[] = [];
  const downloads: { name: string; bytes: Uint8Array }[] = [];
  const written: { planId: string; confirmation: string }[] = [];
  const plans = new Map<string, PlanRecord>();
  const harness: WriteHarness = {
    platform: undefined as unknown as Platform,
    port,
    log,
    downloads,
    written,
    lastRun: null,
    async choosePort(): Promise<string> {
      const chosen = await web.choosePort?.();
      if (!chosen) throw new Error('the mock dialog handed out no port');
      return chosen.name;
    },
  };

  const radio: RadioPlatform = {
    ...web,

    async planWrite(request) {
      const known = await web.listPorts();
      if (!known.some((p) => p.name === request.port)) throw new Error(`no port ${request.port}: choose the port first`);
      const transcript = readTranscript(file);
      const target = images(transcript).get('target');
      if (!target) throw new Error('the transcript has no target image');
      // the dry run of the machine: it plans, runs the gate and sends nothing
      const dry: Transcript = { ...transcript, events: [], host: { ...transcript.host, args: { ...transcript.host.args, live: false } } };
      const machine = writeMachineFor(dry);
      let run: Replayed;
      try {
        run = replay(machine, dry);
      } finally {
        free(machine);
      }
      if (run.sent !== 0) throw new Error('a dry run sent a frame');
      const dryEnd = endOf(run);
      const writable = dryEnd.status === 'dry_run';
      const planId = writable ? `harness-plan-${plans.size + 1}` : null;
      const plan: WritePlan = {
        status: writable ? 'dry_run' : 'refused',
        reason: writable ? null : (dryEnd.reason ?? null),
        details: dryEnd.details ?? {},
        radio: options.radio,
        model: MODEL[options.radio],
        port: request.port,
        fileName: `synthetic-${options.radio}-target.bin`,
        targetFormat: `${options.radio}_image`,
        targetBytes: target.length,
        targetSha256: sha256(target),
        ranges: [],
        allBlocks: request.allBlocks ?? false,
        optIns: request.optIns ?? [],
        frames: run.sent,
        steps: ['back up the radio', 'write the planned blocks', 'read back and compare'],
        planId,
        validSeconds: 600,
        confirmation: MODEL[options.radio],
        liveWritesEnabled: true,
        note: 'simulated by the test harness',
      };
      if (planId !== null) plans.set(planId, { transcript, plan, backupDone: false, used: false });
      log.push('plan');
      return plan;
    },

    async downloadBackup(request) {
      const record = plans.get(request.planId);
      if (!record) throw new Error('unknown plan');
      log.push('backup:start');
      if (options.backupError) throw new Error(options.backupError);
      if (options.cancelBackup) return null;
      const bytes = images(record.transcript).get('base');
      if (!bytes) throw new Error('the transcript has no base image');
      const name = `synthetic-${options.radio}-backup.bin`;
      downloads.push({ name, bytes: Uint8Array.from(bytes) });
      record.backupDone = true;
      log.push('backup:done');
      return name;
    },

    async write(request, onProgress) {
      const record = plans.get(request.planId);
      if (!record) throw new Error('unknown plan');
      if (record.used) throw new Error('a plan is single use: plan again');
      if (request.confirmation !== record.plan.confirmation) throw new Error('the confirmation does not match: nothing was sent');
      if (!record.backupDone) throw new Error('the backup comes first: nothing was sent');
      record.used = true;
      written.push({ ...request });
      log.push('write:start');
      const machine = writeMachineFor(record.transcript);
      let run: Replayed;
      try {
        run = replay(machine, record.transcript);
      } finally {
        free(machine);
      }
      harness.lastRun = run;
      let reports = run.actions.filter((a) => a.type === 'progress') as unknown as ProgressAction[];
      if (reports.length === 0 && run.sent > 0) {
        // a machine that reports no progress of its own: report how far through its frames the write is
        const total = run.sent;
        reports = [1, 2, 3, 4].map((k) => ({ type: 'progress', phase: 'write', unit: 'frames', done: Math.floor((total * k) / 4), total }) as ProgressAction);
      }
      for (const report of reports) {
        log.push('progress');
        onProgress(report);
      }
      const end = endOf(run);
      let status = end.status;
      let details = end.details ?? {};
      if (options.radio === 'ft3185' && end.type === 'done' && end.status === 'completed') {
        // the read-back of the clone: what the simulated radio holds against the image written
        const held = images(record.transcript).get(ending === 'mismatch' ? 'base' : 'target');
        const target = images(record.transcript).get('target');
        if (!held || !target) throw new Error('the transcript lacks its images');
        const differences = differing(held, target);
        if (differences > 0) {
          status = 'written_different';
          details = { ...details, readback_differences: differences };
        }
      }
      log.push('write:end');
      return {
        status,
        reason: end.type === 'failed' ? (end.reason ?? null) : null,
        details,
        frames: run.sent,
        backupPath: downloads.at(-1)?.name ?? null,
        message: null,
      } satisfies WriteResult;
    },
  };
  harness.platform = { ...createBrowserPlatform(), radio };
  return harness;
}

export interface Drive {
  /** Every state the flow passed through, in order. */
  kinds: string[];
  final: WriteFlowState | null;
  /** The progress seen while writing: `[text, percent]`. */
  progress: [string, number | null][];
}

/** What the Radio tab does with the host's answers, in order; every state it passes through is recorded. */
export async function driveWriteFlow(platform: Platform, port: string, typed: string, backupFirst = true): Promise<Drive> {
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

  const planned = await planImageWrite(platform, port);
  if (!planned.ok || !planned.value) throw new Error('the harness planned nothing');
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
  return { kinds, final: box.flow, progress };
}
