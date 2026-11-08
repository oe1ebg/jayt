import { describe, expect, it } from 'vitest';
import { JaytError, runMachine } from '../../src/index.js';
import type { Action } from '../../src/index.js';
import { done, failed, FakeTransport, ScriptedMachine, send, wait } from '../support/fakes.js';

describe('runMachine', () => {
  it('a wait that runs out is a tick with the time waited', async () => {
    const m = new ScriptedMachine([[wait(0.25)], [done()]]);
    const t = new FakeTransport();
    const end = await runMachine(m, t);
    expect(end.type).toBe('done');
    expect(m.calls).toEqual(['start', 'tick 0.25']);
    expect(t.now()).toBe(0.25);
    expect(t.closed).toBe(1);
  });

  it('writes the frames of send actions and feeds what arrives', async () => {
    const m = new ScriptedMachine([[send(1, 2), wait(1)], [wait(1)], [done()]]);
    const t = new FakeTransport([{ radio: Uint8Array.of(9, 8) }]);
    const sent: string[] = [];
    const got: number[][] = [];
    const end = await runMachine(m, t, {
      onSent: (s) => sent.push(s.entry),
      onReceived: (b) => got.push(Array.from(b)),
    });
    expect(end.type).toBe('done');
    expect(t.written).toEqual([Uint8Array.of(1, 2)]);
    expect(sent).toEqual(['R1']);
    expect(got).toEqual([[9, 8]]);
    expect(m.calls).toEqual(['start', 'feed 9,8', 'tick 1']);
  });

  it('a read that times out keeps the same deadline', async () => {
    // wait 2 s; the transport lets 2 s pass in one empty read, so the tick follows with the whole wait
    const m = new ScriptedMachine([[wait(2)], [done()]]);
    const t = new FakeTransport();
    await runMachine(m, t);
    expect(m.calls).toEqual(['start', 'tick 2']);
  });

  it('sets the rate, reports progress and returns a failure as data', async () => {
    const progress: Action = { type: 'progress', phase: 'read', unit: 'blocks', done: 1, total: 2 };
    const m = new ScriptedMachine([[{ type: 'set_baud', baud: 9600 }, progress, failed('no_answer')]]);
    const t = new FakeTransport();
    const seen: number[] = [];
    const end = await runMachine(m, t, { onProgress: (p) => seen.push(p.done) });
    expect(end).toMatchObject({ type: 'failed', reason: 'no_answer' });
    expect(t.bauds).toEqual([9600]);
    expect(seen).toEqual([1]);
  });

  it('a failed write is a disconnect', async () => {
    const m = new ScriptedMachine([[send(1)], [failed('disconnect')]]);
    const t = new FakeTransport();
    t.failWrites = true;
    const end = await runMachine(m, t);
    expect(end).toMatchObject({ type: 'failed', reason: 'disconnect' });
    expect(m.calls).toEqual(['start', 'disconnected']);
  });

  it('a failed rate change and a failed read are disconnects', async () => {
    const m = new ScriptedMachine([[{ type: 'set_baud', baud: 1 }], [failed('disconnect')]]);
    const t = new FakeTransport();
    t.failBaud = true;
    await runMachine(m, t);
    expect(m.calls).toEqual(['start', 'disconnected']);

    const m2 = new ScriptedMachine([[wait(5)], [failed('disconnect')]]);
    const t2 = new FakeTransport([{ fail: 'unplugged' }]);
    await runMachine(m2, t2);
    expect(m2.calls).toEqual(['start', 'disconnected']);
  });

  it('refuses a backup on the read path', async () => {
    const save: Action = { type: 'save_backup', image: new Uint8Array(1), ex: {}, cat: {}, identity: {} };
    const t = new FakeTransport();
    await expect(runMachine(new ScriptedMachine([[save]]), t)).rejects.toMatchObject({ kind: 'driver' });
    expect(t.closed).toBe(1);
  });

  it('a machine with no action and no wait stalls; a runaway machine is stopped', async () => {
    await expect(runMachine(new ScriptedMachine([[]]), new FakeTransport())).rejects.toThrow(/stalled/);
    const endless = new ScriptedMachine(Array.from({ length: 10 }, () => [wait(1)]));
    await expect(runMachine(endless, new FakeTransport(), { maxSteps: 3 })).rejects.toThrow(/3 steps/);
  });

  it('refuses a write-path machine on a transport that reaches a radio, before anything is started', async () => {
    const m = new ScriptedMachine([[done()]], 'write');
    const real = new FakeTransport([], true);
    const refusal = runMachine(m, real);
    await expect(refusal).rejects.toBeInstanceOf(JaytError);
    await expect(refusal).rejects.toThrow(/live writes are not enabled/);
    expect(m.calls).toEqual([]);
    expect(real.closed).toBe(1);
    // a simulated transport may run it
    const sim = new FakeTransport([], false);
    expect((await runMachine(new ScriptedMachine([[done()]], 'write'), sim)).type).toBe('done');
  });
});
