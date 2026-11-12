// Unit tier: what the Radio tab shows and keeps, as logic: the progress bar's numbers, the radio named by a port, the operator
// hints from the spec, and the last read surviving the switch to another tab. A fake platform; nothing talks to a radio.
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import type { ClassifiedPort } from 'jayt';
import { describe, expect, it } from 'vitest';
import type { Platform, ProgressAction, ReadCapture } from '../../src/platform.js';
import { operatorHints, planOperatorHints, progressView, radioOfPort, readIntoSession, saveLastImage, saveLastRecording } from '../../src/radio.js';
import { createSession } from '../../src/session.js';
import type { LastRead } from '../../src/session.js';
import { fakePlatform, ftx1Image } from '../support/samples.js';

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
