// Unit tier: what the Radio tab shows and keeps, as logic: the progress bar's numbers, the radio named by a port, the operator
// hints from the spec, and the last read surviving the switch to another tab. A fake platform; nothing talks to a radio.
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import type { ClassifiedPort } from 'jayt';
import { describe, expect, it } from 'vitest';
import type { Platform, ProgressAction, ReadCapture, ReadRequest, WriteResult } from '../../src/platform.js';
import {
  WRITE_UNAVAILABLE_TEXT,
  describeWriteResult,
  flowBackup,
  flowPlan,
  flowReadiness,
  flowTyped,
  isLegalWriteFlowEvent,
  operatorHints,
  planOperatorHints,
  planRefusalText,
  progressText,
  progressView,
  radioOfPort,
  readIntoSession,
  saveLastImage,
  saveLastRecording,
  writeFlowTransition,
  writeResultState,
  writeUnavailableState,
} from '../../src/radio.js';
import type { WriteFlowEvent, WriteFlowState } from '../../src/radio.js';
import { createSession } from '../../src/session.js';
import type { LastRead } from '../../src/session.js';
import { fakePlatform, ftx1Image } from '../support/samples.js';
import { createWriteHost, simulatedPlan } from '../support/writeHost.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const protocol3185 = JSON.parse(readFileSync(path.join(here, '../../../../spec/dictionary/protocol_ft3185.json'), 'utf-8')) as {
  operator_hints: { key: string; text: string }[];
  sequences: { key: string; operator_hints?: string[] }[];
};

const progress = (done: number, total: number): ProgressAction => ({ type: 'progress', phase: 'read', done, total, unit: 'blocks' }) as ProgressAction;

const port = (name: string, radio: string | null): ClassifiedPort => ({ name, radio, radio_name: radio === 'ft3185' ? 'FT-3185' : radio === 'ftx1' ? 'FTX-1' : null }) as ClassifiedPort;

describe('the progress bar', () => {
  it('has the phase and counts as its label and the position as numbers', () => {
    expect(progressView(progress(32, 128))).toEqual({ label: 'read: 32 of 128 blocks', percent: 25, value: 32, max: 128 });
    expect(progressView(progress(128, 128)).percent).toBe(100);
  });
  it('is indeterminate while the total is unknown and never leaves its range', () => {
    expect(progressView(progress(3, 0))).toMatchObject({ percent: null, max: 1 });
    expect(progressView(progress(300, 128))).toMatchObject({ value: 128, percent: 100 });
  });
});

describe('the radio a port names', () => {
  it('is the radio of the classification, with its name; the user chooses only when the port does not say', () => {
    const ports = [port('A', 'ft3185'), port('B', 'ftx1'), port('C', null)];
    expect(radioOfPort(ports, 'A')).toEqual({ radio: 'ft3185', name: 'FT-3185' });
    expect(radioOfPort(ports, 'B')).toEqual({ radio: 'ftx1', name: 'FTX-1' });
    expect(radioOfPort(ports, 'C')).toBeNull();
    expect(radioOfPort(ports, 'unknown')).toBeNull();
    expect(radioOfPort([], '')).toBeNull();
  });
});

describe('the operator hints', () => {
  it('are the texts the FT-3185 read and write sequences name in the protocol dictionary', () => {
    const text = (key: string) => protocol3185.operator_hints.find((h) => h.key === key)!.text;
    for (const [direction, seq] of [['read', 'jayt_read'], ['write', 'jayt_write']] as const) {
      const want = protocol3185.sequences.find((s) => s.key === seq)!.operator_hints!.map(text);
      expect(want.length).toBeGreaterThan(0);
      expect(operatorHints('ft3185', direction)).toEqual(want);
    }
    expect(operatorHints('ft3185', 'read')[0]).toContain('push the knob');
  });
  it('are none for the FTX-1, and the write hints follow the model of the plan', () => {
    expect(operatorHints('ftx1', 'read')).toEqual([]);
    expect(planOperatorHints(null)).toEqual([]);
    expect(planOperatorHints({ model: 'FT-3185' } as never)).toEqual(operatorHints('ft3185', 'write'));
    expect(planOperatorHints({ model: 'FTX-1' } as never)).toEqual([]);
  });
});

function readerPlatform(capture?: ReadCapture): Platform {
  return {
    ...fakePlatform(),
    radio: {
      async listPorts() {
        return [];
      },
      async identify() {
        return {};
      },
      async read(request, onProgress, onCapture) {
        onProgress(progress(1, 2));
        if (request.capture && capture) onCapture?.(capture);
        return { image: ftx1Image(), details: {} };
      },
    },
  };
}

const plan = simulatedPlan();
const refusedPlan = simulatedPlan({ status: 'refused', reason: 'simulated', planId: null });
const done = (status: string): WriteResult => ({ status, reason: null, details: {}, frames: 1, backupPath: null, message: null });

// one state of each kind, built through the transition function itself
const planShown: WriteFlowState = { kind: 'plan-shown', plan, backup: null };
const typedWrong: WriteFlowState = { kind: 'typed-confirmation', plan, backup: 'b', typed: 'ftx-1' };
const typedRight: WriteFlowState = { kind: 'typed-confirmation', plan, backup: 'b', typed: 'FTX-1' };
const downloading: WriteFlowState = { kind: 'backup-download', plan, backup: null, typed: '' };
const writing: WriteFlowState = { kind: 'writing', plan, text: '', progress: null };
const verified: WriteFlowState = { kind: 'verified', result: done('completed'), message: 'm' };
const failed: WriteFlowState = { kind: 'failed', result: null, message: 'm' };
const refused: WriteFlowState = { kind: 'refused', message: 'm', plan: null };

const events: Record<string, WriteFlowEvent> = {
  planned: { type: 'planned', plan },
  type: { type: 'type', text: 'x' },
  'backup-start': { type: 'backup-start' },
  'backup-done': { type: 'backup-done', backup: 'b' },
  'backup-failed': { type: 'backup-failed' },
  start: { type: 'start' },
  progress: { type: 'progress', text: 't', progress: 5 },
  result: { type: 'result', result: done('completed') },
  rejected: { type: 'rejected', message: 'no' },
};

describe('the write flow state model: the seven states', () => {
  it('reaches every state through the transition function', () => {
    let s = writeFlowTransition(null, { type: 'planned', plan });
    expect(s?.kind).toBe('plan-shown');
    s = writeFlowTransition(s, { type: 'type', text: 'FTX-1' });
    expect(s?.kind).toBe('typed-confirmation');
    s = writeFlowTransition(s, { type: 'backup-start' });
    expect(s?.kind).toBe('backup-download');
    s = writeFlowTransition(s, { type: 'backup-done', backup: 'b.bin' });
    expect(s).toEqual({ kind: 'typed-confirmation', plan, backup: 'b.bin', typed: 'FTX-1' });
    s = writeFlowTransition(s, { type: 'start' });
    expect(s?.kind).toBe('writing');
    expect(writeFlowTransition(s, { type: 'result', result: done('completed') })?.kind).toBe('verified');
    expect(writeFlowTransition(s, { type: 'result', result: done('aborted') })?.kind).toBe('failed');
    expect(writeFlowTransition(s, { type: 'result', result: done('refused') })?.kind).toBe('refused');
    expect(writeFlowTransition(null, { type: 'planned', plan: refusedPlan })?.kind).toBe('refused');
  });

  it('reads plan, typed text and backup off the state', () => {
    expect(flowPlan(typedRight)).toBe(plan);
    expect([flowPlan(null), flowPlan(verified), flowPlan(failed)]).toEqual([null, null, null]);
    expect([flowTyped(typedRight), flowTyped(downloading), flowTyped(planShown), flowTyped(null)]).toEqual(['FTX-1', '', '', '']);
    expect([flowBackup(typedRight), flowBackup(planShown), flowBackup(writing)]).toEqual(['b', null, null]);
  });
});

describe('the write flow state model: transitions', () => {
  const legal: [string, WriteFlowState | null, string][] = [
    ['planned', null, 'plan-shown'],
    ['planned', planShown, 'plan-shown'],
    ['planned', typedRight, 'plan-shown'],
    ['planned', downloading, 'plan-shown'],
    ['planned', verified, 'plan-shown'],
    ['planned', failed, 'plan-shown'],
    ['planned', refused, 'plan-shown'],
    ['type', planShown, 'typed-confirmation'],
    ['type', typedWrong, 'typed-confirmation'],
    ['type', downloading, 'backup-download'],
    ['backup-start', planShown, 'backup-download'],
    ['backup-start', typedRight, 'backup-download'],
    ['backup-done', planShown, 'plan-shown'],
    ['backup-done', typedWrong, 'typed-confirmation'],
    ['backup-done', downloading, 'plan-shown'],
    ['backup-failed', downloading, 'plan-shown'],
    ['start', typedRight, 'writing'],
    ['progress', writing, 'writing'],
    ['result', writing, 'verified'],
    ['rejected', writing, 'failed'],
  ];
  it.each(legal)('%s is legal in %#: ends in the expected state', (name, from, to) => {
    const e = events[name]!;
    expect(isLegalWriteFlowEvent(from, e)).toBe(true);
    expect(writeFlowTransition(from, e)?.kind).toBe(to);
  });

  const states: [string, WriteFlowState | null][] = [
    ['none', null], ['plan-shown', planShown], ['typed-confirmation', typedRight], ['backup-download', downloading],
    ['writing', writing], ['verified', verified], ['failed', failed], ['refused', refused],
  ];
  it('every other pair is illegal and changes nothing (the same state object comes back)', () => {
    let illegal = 0;
    for (const [name, e] of Object.entries(events)) {
      for (const [, from] of states) {
        if (legal.some(([n, f]) => n === name && f?.kind === from?.kind)) continue;
        illegal++;
        expect(isLegalWriteFlowEvent(from, e), `${name} in ${from?.kind ?? 'none'}`).toBe(false);
        expect(writeFlowTransition(from, e)).toBe(from);
      }
    }
    expect(illegal).toBeGreaterThan(30);
  });

  it('refuses to plan again while a write runs, and a write outside an open state', () => {
    expect(writeFlowTransition(writing, events['planned']!)).toBe(writing);
    for (const s of [downloading, verified, failed, refused, null]) expect(isLegalWriteFlowEvent(s, events['start']!)).toBe(false);
  });

  it('keeps Write disabled until the backup step is done and the typed text is exactly the confirmation', () => {
    expect(isLegalWriteFlowEvent(planShown, events['start']!)).toBe(false); // nothing typed, no backup
    expect(isLegalWriteFlowEvent({ ...typedRight, backup: null } as WriteFlowState, events['start']!)).toBe(false); // no backup
    expect(isLegalWriteFlowEvent(typedWrong, events['start']!)).toBe(false); // wrong case
    for (const t of ['ftx-1', ' FTX-1', 'FTX-1 ', 'FTX-1\n', 'FTX1']) {
      expect(isLegalWriteFlowEvent({ kind: 'typed-confirmation', plan, backup: 'b', typed: t }, events['start']!), JSON.stringify(t)).toBe(false);
    }
    expect(isLegalWriteFlowEvent(typedRight, events['start']!)).toBe(true);
    expect(flowReadiness(typedRight, false)).toEqual({ ready: true, missing: '' });
    expect(flowReadiness(typedWrong, false).missing).toBe('type FTX-1 to confirm');
    expect(flowReadiness({ ...typedRight, backup: null } as WriteFlowState, false).missing).toBe('choose the folder for the backup');
    expect(flowReadiness(typedRight, true).ready).toBe(false);
    expect(flowReadiness(downloading, false).ready).toBe(false);
    expect(flowReadiness(writing, false).ready).toBe(false);
    expect(flowReadiness(null, false).ready).toBe(false);
  });

  it('going back to an empty text returns to plan-shown, and a download keeps the typed text', () => {
    expect(writeFlowTransition(typedWrong, { type: 'type', text: '' })).toEqual({ kind: 'plan-shown', plan, backup: 'b' });
    expect(writeFlowTransition({ ...downloading, typed: 'FT' }, { type: 'backup-failed' })).toMatchObject({ kind: 'typed-confirmation', typed: 'FT' });
  });
});

describe('the write flow state model: progress and results', () => {
  it('carries the progress text and the percentage of the last report', () => {
    const view = progressView({ type: 'progress', phase: 'write', unit: 'blocks', done: 1, total: 4 } as ProgressAction);
    const s = writeFlowTransition(writing, { type: 'progress', text: progressText({ type: 'progress', phase: 'write', unit: 'blocks', done: 1, total: 4 } as ProgressAction), progress: view.percent });
    expect(s).toMatchObject({ kind: 'writing', text: 'write: 1 of 4 blocks 25 %', progress: 25 });
    expect(writeFlowTransition(s, { type: 'progress', text: 'x', progress: null })).toMatchObject({ progress: null });
  });

  it('maps WriteResult.status: completed verified; written_different, aborted and others failed; refused refused', () => {
    expect(writeResultState(done('completed'))).toMatchObject({ kind: 'verified', message: describeWriteResult(done('completed')) });
    for (const status of ['written_different', 'aborted', 'odd']) {
      expect(writeResultState(done(status))).toMatchObject({ kind: 'failed', message: describeWriteResult(done(status)) });
    }
    expect(writeResultState(done('refused'))).toMatchObject({ kind: 'refused', message: describeWriteResult(done('refused')) });
  });

  it('maps a rejected call to failed with its message', () => {
    expect(writeFlowTransition(writing, { type: 'rejected', message: 'boom' })).toEqual({ kind: 'failed', result: null, message: 'boom' });
  });

  it('shows a plan the machine refused as refused, with the planning wording and the plan', () => {
    expect(writeFlowTransition(null, { type: 'planned', plan: refusedPlan })).toEqual({ kind: 'refused', message: planRefusalText(refusedPlan), plan: refusedPlan });
  });
});

describe('a radio host without the write flow', () => {
  it('is a refused state with the web message; no radio, or a host with the flow, has none', () => {
    const readOnly: Platform = { ...fakePlatform(), radio: { listPorts: async () => [], identify: async () => ({}), read: async () => ({ image: null, details: {} }) } };
    const s = writeUnavailableState(readOnly);
    expect(s).toEqual({ kind: 'refused', message: WRITE_UNAVAILABLE_TEXT, plan: null });
    expect(WRITE_UNAVAILABLE_TEXT).toMatch(/not available in the web tool/);
    expect(WRITE_UNAVAILABLE_TEXT).toMatch(/Nothing was opened or sent/);
    expect(writeUnavailableState(fakePlatform())).toBeNull();
    expect(writeUnavailableState(createWriteHost().platform)).toBeNull();
    expect(writeUnavailableState(createWriteHost({ backup: 'download' }).platform)).toBeNull();
  });
});

describe('the last read', () => {
  it('survives a switch of tab: a new Radio panel finds the image and saves it', async () => {
    const session = createSession();
    const platform = readerPlatform();
    const shown: string[] = [];
    const r = await readIntoSession(platform, session, 'P', 'ftx1', (text, action) => shown.push(`${text}|${action.done}`));
    expect(r.ok && r.value.opened).toBe(true);
    expect(shown).toEqual(['read: 1 of 2 blocks 50 %|1']);
    // the app now shows the Overview, and the Radio panel is gone; the session still holds the read
    expect(session.state.source?.name).toBe('ftx1-read.bin');
    // the panel mounted again subscribes and sees the image, as the button "Save image" needs
    let seen: LastRead | null = null;
    const stop = session.lastRead.subscribe((v) => (seen = v));
    expect(seen).not.toBeNull();
    expect(seen!.image?.name).toBe('ftx1-read.bin');
    stop();
    expect(await saveLastImage(platform, session)).toBe(true);
    const saved = (platform as ReturnType<typeof fakePlatform>).saved;
    expect(saved).toHaveLength(1);
    expect(saved[0]!.name).toBe('ftx1-read.bin');
    expect((saved[0]!.data as Uint8Array).length).toBe(129011);
  });

  it('keeps the recording and its note, and clears all of it when the next read starts', async () => {
    const session = createSession();
    const platform = readerPlatform({ kind: 'document', name: 'x.json', text: '{}' });
    await readIntoSession(platform, session, 'P', 'ftx1', undefined, { capture: true });
    expect(session.lastRead.get()?.capture).toEqual({ kind: 'document', name: 'x.json', text: '{}' });
    await saveLastRecording(platform, session);
    expect(session.lastRead.get()?.captureNote).toBe('The recording was saved.');
    await readIntoSession(platform, session, 'P', 'ftx1');
    expect(session.lastRead.get()?.capture).toBeNull();
    expect(session.lastRead.get()?.captureNote).toBe('');
  });

  it('is empty after a read that failed, and there is nothing to save', async () => {
    const session = createSession();
    const platform = readerPlatform();
    platform.radio!.read = async () => {
      throw new Error('the radio did not answer');
    };
    const r = await readIntoSession(platform, session, 'P', 'ftx1');
    expect(r.ok).toBe(false);
    expect(session.lastRead.get()?.image).toBeNull();
    expect(await saveLastImage(platform, session)).toBe(false);
  });
});

describe('the read plan and the EX keys in the request of a read into the session', () => {
  /** The requests the host received for reads started with `options`. */
  async function requestsFor(...optionSets: Parameters<typeof readIntoSession>[5][]): Promise<ReadRequest[]> {
    const requests: ReadRequest[] = [];
    const platform: Platform = {
      ...fakePlatform(),
      radio: {
        async listPorts() {
          return [];
        },
        async identify() {
          return {};
        },
        async read(request) {
          requests.push(request);
          return { image: ftx1Image(), details: {} };
        },
      },
    };
    for (const options of optionSets) await readIntoSession(platform, createSession(), 'P', 'ftx1', undefined, options);
    return requests;
  }

  it('leaves the default request as it was: no plan, no EX keys', async () => {
    const requests = await requestsFor(undefined, {}, { plan: 'rt' }, { exKeys: [] }, { plan: 'rt', exKeys: [] });
    expect(requests).toHaveLength(5);
    for (const r of requests) expect(r).toEqual({ port: 'P', radio: 'ftx1' });
  });

  it('sends the plan adms or none', async () => {
    expect(await requestsFor({ plan: 'adms' }, { plan: 'none' })).toEqual([
      { port: 'P', radio: 'ftx1', plan: 'adms' },
      { port: 'P', radio: 'ftx1', plan: 'none' },
    ]);
  });

  it('sends the chosen EX keys as a copy of the list', async () => {
    const keys = ['01-01-01', '01-02-03'];
    const [request] = await requestsFor({ exKeys: keys });
    expect(request).toEqual({ port: 'P', radio: 'ftx1', exKeys: ['01-01-01', '01-02-03'] });
    expect(request?.exKeys).not.toBe(keys);
  });

  it('sends plan, EX keys and opt-ins together, and nothing else', async () => {
    const [request] = await requestsFor({ plan: 'none', exKeys: ['01-01-01'], optIns: ['p105'], baud: 'auto' });
    expect(request).toEqual({ port: 'P', radio: 'ftx1', baud: 'auto', plan: 'none', exKeys: ['01-01-01'], optIns: ['p105'] });
  });
});
