// Unit tier: the recorder of the driver's hooks. Fake machine and transport; nothing here opens a port.
import { describe, expect, it } from 'vitest';
import { Recorder, runMachine, sha256Hex } from '../../src/index.js';
import { done, failed, FakeTransport, ScriptedMachine, send, wait } from '../support/fakes.js';

const meta = { radio: 'ftx1' as const, optIns: ['p105'], args: { plan: 'rt', cat: false, p105: true } };
const hexOf = (text: string): string =>
  Array.from(new TextEncoder().encode(text), (b) => b.toString(16).padStart(2, '0')).join('');

describe('Recorder', () => {
  it('records the frames both ways in order, with time stamps, and the digests of each direction', async () => {
    const t = new FakeTransport([{ radio: Uint8Array.of(9, 8) }]);
    const recorder = new Recorder(() => t.now());
    const m = new ScriptedMachine([
      [send(1, 2), wait(1)],
      [wait(1)],
      [{ type: 'done', status: 'completed', image: Uint8Array.of(7), details: { id: '0840' } }],
    ]);
    const end = await runMachine(m, t, { ...recorder.hooks });
    const doc = await recorder.document(meta, end);
    expect(doc.events).toEqual([
      { dir: 'h2r', label: 'R1', entry: 'R1', hex: '0102', t_ms: 0 },
      { dir: 'r2h', label: 'rx', hex: '0908', t_ms: 0 },
    ]);
    expect(doc).toMatchObject({
      scenario: 'capture',
      radio: 'ftx1',
      sequence: 'jayt_read',
      path: 'read',
      opt_ins: ['p105'],
      images: {},
      radio_config: {},
    });
    expect(doc.host).toEqual({ call: 'read', args: meta.args });
    expect(doc.frames_sha256).toEqual({
      h2r: await sha256Hex(Uint8Array.of(1, 2)),
      r2h: await sha256Hex(Uint8Array.of(9, 8)),
    });
    const image = await sha256Hex(Uint8Array.of(7));
    expect(doc.outcome).toEqual({
      status: 'completed',
      reason: null,
      image_sha256: image,
      radio_image_sha256: image,
      details: { id: '0840' },
    });
    expect(recorder.length).toBe(2);
  });

  it('stamps events on the transport clock, in milliseconds with three decimals', async () => {
    let clock = 0;
    const recorder = new Recorder(() => clock);
    clock = 0.0123456;
    recorder.hooks.onSent({ type: 'send', frame: Uint8Array.of(0x49, 0x44, 0x3b), entry: 'R1' });
    clock = 1.5;
    recorder.hooks.onReceived(new TextEncoder().encode('ID0840;'));
    const doc = await recorder.document(meta, { type: 'done', status: 'completed', image: null, details: {} });
    expect(doc.events.map((e) => e.t_ms)).toEqual([12.346, 1500]);
    expect(doc.events[0]).toMatchObject({ hex: '49443b' });
    expect(doc.events[1]).toMatchObject({ hex: hexOf('ID0840;') });
  });

  it('a failed sequence keeps its reason, the gate words and a disconnect event', async () => {
    const t = new FakeTransport();
    const recorder = new Recorder(() => t.now());
    const m = new ScriptedMachine([[send(1)], [failed('disconnect')]]);
    t.failWrites = true;
    const end = await runMachine(m, t, { ...recorder.hooks });
    const doc = await recorder.document(meta, end);
    // the write that failed reached no hook: the disconnect is what the document shows
    expect(doc.events.map((e) => e.label)).toEqual(['disconnect']);
    expect(doc.events[0]).toMatchObject({ dir: 'r2h', event: 'disconnect' });
    expect(doc.outcome).toMatchObject({ status: 'aborted', reason: 'disconnect', image_sha256: null });

    const refused = await new Recorder(() => 0).document(meta, {
      type: 'failed',
      status: 'refused',
      reason: 'not_admitted',
      gate: 'no entry admits P1 05',
      message: 'refused',
      details: { id: '0840' },
    });
    expect(refused.outcome).toMatchObject({
      status: 'refused',
      reason: 'not_admitted',
      details: { id: '0840', gate: 'no entry admits P1 05' },
    });
    expect(refused.events).toEqual([]);
  });

  it('a run that stopped with an error is an aborted, incomplete capture of what was heard', async () => {
    const recorder = new Recorder(() => 0);
    recorder.hooks.onReceived(Uint8Array.of(1));
    const doc = await recorder.document(meta, null, 'the machine stalled');
    expect(doc.outcome).toEqual({
      status: 'aborted',
      reason: 'incomplete',
      image_sha256: null,
      radio_image_sha256: null,
      details: { error: 'the machine stalled' },
    });
    expect(doc.events).toHaveLength(1);
  });

  it('a done machine without frames still yields a valid empty capture', async () => {
    const t = new FakeTransport();
    const recorder = new Recorder(() => t.now());
    const end = await runMachine(new ScriptedMachine([[done()]]), t, { ...recorder.hooks });
    const doc = await recorder.document({ ...meta, optIns: [] }, end);
    expect(doc.events).toEqual([]);
    expect(doc.frames_sha256.h2r).toBe(await sha256Hex(new Uint8Array(0)));
  });
});
