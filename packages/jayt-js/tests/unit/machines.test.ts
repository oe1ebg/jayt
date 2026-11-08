import { describe, expect, it } from 'vitest';
import { Ft3185Read, Ftx1Identify, Ftx1Read, JaytError } from '../../src/index.js';
import type { Action } from '../../src/index.js';

function thrown(f: () => unknown): JaytError {
  try {
    f();
  } catch (e) {
    expect(e).toBeInstanceOf(JaytError);
    return e as JaytError;
  }
  throw new Error('did not throw');
}

describe('constructors load a read-path gate from the spec', () => {
  it('Ftx1Identify', () => {
    const m = new Ftx1Identify();
    expect([m.radio, m.path, m.openBaud]).toEqual(['ftx1', 'read', 38400]);
    expect(new Ftx1Identify({ baud: 9600 }).openBaud).toBe(9600);
    expect(new Ftx1Identify({ baud: 'auto' }).openBaud).toBe(38400);
    expect(new Ftx1Identify({ baud: 'default' }).openBaud).toBe(38400);
    expect(thrown(() => new Ftx1Identify({ baud: 1234 })).kind).toBe('request');
    expect(thrown(() => new Ftx1Identify({ baud: 'fast' as 'auto' })).kind).toBe('request');
    expect(thrown(() => new Ftx1Identify({ baud: -1 })).kind).toBe('request');
    expect(thrown(() => new Ftx1Identify({ baudrate: 9600 } as never)).kind).toBe('request');
  });

  it('Ftx1Read validates its options before a machine exists', () => {
    expect(new Ftx1Read().path).toBe('read');
    expect(new Ftx1Read({ plan: 'adms', exKeys: ['01-01-01'], optIns: ['cat_settings', 'p105'] }).radio).toBe('ftx1');
    expect(new Ftx1Read({ plan: 'none' }).path).toBe('read');
    expect(thrown(() => new Ftx1Read({ plan: 'bogus' as 'rt' })).kind).toBe('request');
    expect(thrown(() => new Ftx1Read({ exKeys: ['nonsense'] })).kind).toBe('request');
    // an opt-in of the write path cannot be opened here, and an undeclared one is refused
    expect(thrown(() => new Ftx1Read({ optIns: ['pmg'] })).message).toMatch(/read path/);
    expect(thrown(() => new Ftx1Read({ optIns: ['no_such_opt_in'] })).kind).toBe('request');
    expect(thrown(() => new Ftx1Read({ extra: 1 } as never)).kind).toBe('request');
  });

  it('Ft3185Read', () => {
    const m = new Ft3185Read();
    expect([m.radio, m.path, m.openBaud]).toEqual(['ft3185', 'read', 115200]);
  });
});

describe('actions are plain records', () => {
  it('start sets the rate and waits; the first frame follows the wait, with its admitting entry', () => {
    const m = new Ftx1Identify();
    expect(m.start()).toEqual([
      { type: 'set_baud', baud: 38400 },
      { type: 'wait', seconds: expect.any(Number) },
    ]);
    const next = m.tick(60);
    const send = next.find((a): a is Extract<Action, { type: 'send' }> => a.type === 'send');
    expect(send?.frame).toBeInstanceOf(Uint8Array);
    expect(Array.from(send?.frame ?? [])).toEqual([0x49, 0x44, 0x3b]);
    expect(send?.entry).toBe('R1');
    // started once
    expect(new Ftx1Identify().start().length).toBe(2);
    expect(m.start()).toEqual([]);
  });

  it('disconnected ends the sequence with a failed record', () => {
    const m = new Ftx1Identify();
    m.start();
    const end = m.disconnected();
    expect(end.at(-1)).toMatchObject({
      type: 'failed',
      status: 'aborted',
      reason: 'disconnect',
      gate: null,
    });
    expect(m.disconnected()).toEqual([]);
    expect(m.backupSaved()).toEqual([]);
    expect(m.feed(Uint8Array.of(1))).toEqual([]);
  });

  it('the clone receive waits for the radio', () => {
    const m = new Ft3185Read();
    expect(m.start().some((a) => a.type === 'wait')).toBe(true);
  });

  it('tick wants seconds >= 0 and feed wants bytes', () => {
    const m = new Ftx1Identify();
    m.start();
    expect(thrown(() => m.tick(-1)).kind).toBe('request');
    expect(thrown(() => m.tick(Number.NaN)).kind).toBe('request');
    expect(thrown(() => m.feed('x' as unknown as Uint8Array)).kind).toBe('request');
    expect(Array.isArray(m.tick(0.5))).toBe(true);
  });

  it('a freed machine refuses further calls', () => {
    const m = new Ftx1Identify();
    m.free();
    m.free();
    expect(thrown(() => m.start()).kind).toBe('request');
    expect(thrown(() => m.radio).kind).toBe('request');
  });
});
