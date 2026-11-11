import { describe, expect, it } from 'vitest';
import { Ft3185Write, Ftx1Write, JaytError, runMachine } from '../../src/index.js';
import type { Action, MachineLike, Transport } from '../../src/index.js';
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

describe('write machines and the driver', () => {
  /** A transport that reaches a "radio" and fails the test on any use but `close`. */
  class TrapTransport implements Transport {
    reachesRadio = true;
    closed = 0;
    #trap(what: string): never {
      throw new Error(`a write-path machine reached the transport: ${what}`);
    }
    write(): Promise<void> {
      return this.#trap('write');
    }
    read(): Promise<Uint8Array> {
      return this.#trap('read');
    }
    setBaud(): Promise<void> {
      return this.#trap('setBaud');
    }
    now(): number {
      return this.#trap('now');
    }
    async close(): Promise<void> {
      this.closed += 1;
    }
  }

  const writeMachines = (): MachineLike[] => [
    new Ftx1Write({ target: new Uint8Array(129011), live: true, backupDirGiven: true }),
    new Ftx1Write({ target: new Uint8Array(129011) }),
    new Ft3185Write({ target: new Uint8Array(6356), live: true, backup: new Uint8Array(6356) }),
  ];

  it.each([0, 1, 2])('refuses the real write machine %i on a transport that reaches a radio, touching nothing', async (i) => {
    const m = writeMachines()[i] as MachineLike;
    const t = new TrapTransport();
    const refusal = runMachine(m, t);
    await expect(refusal).rejects.toBeInstanceOf(JaytError);
    await expect(refusal).rejects.toMatchObject({ kind: 'refused' });
    expect(t.closed).toBe(1);
    // the machine was not started: its first start() still returns the opening actions
    expect(m.start().length).toBeGreaterThan(0);
  });

  it('a transport that does not say it reaches a radio can still refuse a write machine by its own check', async () => {
    const m = writeMachines()[0] as MachineLike;
    const t = new FakeTransport([], false);
    let asked = 0;
    t.checkMachine = (machine) => {
      asked += 1;
      if (machine.path !== 'read') throw new JaytError('refused', 'live writes are not enabled');
    };
    await expect(runMachine(m, t)).rejects.toMatchObject({ kind: 'refused' });
    expect(asked).toBe(1);
    expect(t.written).toEqual([]);
    expect(t.closed).toBe(1);
    // a read machine passes the same check
    const ok = await runMachine(new ScriptedMachine([[done()]]), t);
    expect(ok.type).toBe('done');
    expect(asked).toBe(2);
  });

  it('a simulated transport runs a dry run of a write machine and nothing reaches it', async () => {
    const t = new FakeTransport([], false);
    const end = await runMachine(writeMachines()[1] as MachineLike, t);
    expect(end).toMatchObject({ type: 'done', status: 'dry_run' });
    expect(t.written).toEqual([]);
  });

  it('a simulated transport does not store a backup: a write machine that asks for one ends the run as a driver error', async () => {
    const m = new ScriptedMachine([[{ type: 'save_backup', image: new Uint8Array(1), ex: {}, cat: {}, identity: {} }]], 'write');
    const t = new FakeTransport([], false);
    await expect(runMachine(m, t)).rejects.toMatchObject({ kind: 'driver' });
    expect(t.written).toEqual([]);
    expect(m.calls).toEqual(['start']);
  });
});
