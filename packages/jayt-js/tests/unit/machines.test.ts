import { describe, expect, it } from 'vitest';
import { Ft3185Read, Ft3185Write, Ftx1Identify, Ftx1Read, Ftx1Write, JaytError } from '../../src/index.js';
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

// ---- the write machines -------------------------------------------------------------------------------------------------

const FTX1_USAGE = 129011;
const FT3185_IMAGE = 6356;

/** Run a machine that has no radio: every wait runs out. Every action up to the end. */
function runDeaf(m: { start(): Action[]; tick(s: number): Action[] }): Action[] {
  let actions = m.start();
  for (let i = 0; i < 1000; i++) {
    const last = actions.at(-1);
    if (last && (last.type === 'done' || last.type === 'failed')) break;
    const waits = actions.filter((a): a is Extract<Action, { type: 'wait' }> => a.type === 'wait');
    actions = [...actions, ...m.tick(waits.at(-1)?.seconds ?? 1)];
  }
  return actions;
}

describe('the write machines load a write-path gate from the spec', () => {
  it('are on the write path, with the rate of the radio', () => {
    const a = new Ftx1Write({ target: new Uint8Array(FTX1_USAGE) });
    expect([a.radio, a.path, a.openBaud]).toEqual(['ftx1', 'write', 38400]);
    const b = new Ft3185Write({ target: new Uint8Array(FT3185_IMAGE) });
    expect([b.radio, b.path, b.openBaud]).toEqual(['ft3185', 'write', 115200]);
  });

  it('are a dry run unless live, and a dry run sends nothing', () => {
    const actions = runDeaf(new Ftx1Write({ target: new Uint8Array(FTX1_USAGE), exTarget: { '01-01-01': '+05' } }));
    expect(actions.filter((a) => a.type === 'send')).toEqual([]);
    expect(actions.at(-1)).toMatchObject({ type: 'done', status: 'dry_run' });
    // a zero image has no model code: the FT-3185 dry run is refused before a frame is planned
    const b = runDeaf(
      new Ft3185Write({ target: new Uint8Array(FT3185_IMAGE), backup: new Uint8Array(FT3185_IMAGE) }),
    );
    expect(b.filter((a) => a.type === 'send')).toEqual([]);
    expect(b.at(-1)).toMatchObject({ type: 'failed', reason: 'wrong_model' });
  });

  it('refuse a target of the wrong size without sending', () => {
    for (const m of [new Ftx1Write({ target: new Uint8Array(5) }), new Ft3185Write({ target: new Uint8Array(5) })]) {
      const actions = runDeaf(m);
      expect(actions.filter((a) => a.type === 'send')).toEqual([]);
      expect(actions.at(-1)).toMatchObject({ type: 'failed', status: 'refused', reason: 'target_size' });
    }
  });

  it('a live write without a backup directory never sends a write frame', () => {
    const actions = runDeaf(new Ftx1Write({ target: new Uint8Array(FTX1_USAGE), live: true }));
    for (const a of actions) {
      if (a.type !== 'send') continue;
      const head = new TextDecoder().decode(a.frame.subarray(0, 3));
      expect(['A0W', 'PS9'].includes(head)).toBe(false);
    }
    expect(actions.at(-1)?.type).toBe('failed');
  });

  it('a live write starts with the identity read, and nothing else before the backup', () => {
    const m = new Ftx1Write({ target: new Uint8Array(FTX1_USAGE), live: true, backupDirGiven: true });
    const first = [...m.start(), ...m.tick(60)];
    const sends = first.filter((a): a is Extract<Action, { type: 'send' }> => a.type === 'send');
    expect(sends.length).toBeGreaterThan(0);
    for (const s of sends) expect(Array.from(s.frame)).toEqual([0x49, 0x44, 0x3b]);
    expect(m.start()).toEqual([]);
  });

  it('check their options before a machine exists', () => {
    const target = new Uint8Array(FTX1_USAGE);
    const bad: Record<string, unknown>[] = [
      { optIns: ['p105'] },
      { optIns: ['no_such_opt_in'] },
      { exTarget: { nonsense: '1' } },
      { exTarget: { '01-01-01': 5 } },
      { keys: [0] },
      { keys: [256] },
      { keys: [-1] },
      { restartLimit: -1 },
      { restartWait: Number.NaN },
      { catTarget: ['KSé;'] },
      { live: 'yes' },
      { noSuchOption: 1 },
    ];
    for (const extra of bad) {
      expect(thrown(() => new Ftx1Write({ target, ...extra } as never)).kind, JSON.stringify(extra)).toBe('request');
    }
    expect(thrown(() => new Ftx1Write({ optIns: [] } as never)).kind).toBe('request');
    expect(thrown(() => new Ftx1Write({ target: [1, 2] } as never)).kind).toBe('request');
    expect(thrown(() => new Ft3185Write({ target: new Uint8Array(1), backup: 'x' } as never)).kind).toBe('request');
    expect(thrown(() => new Ft3185Write({ target: new Uint8Array(1), pmg: true } as never)).kind).toBe('request');
    expect(thrown(() => new Ftx1Write('x' as never)).kind).toBe('request');
  });

  it('take the opt-ins of the write set but not p105', () => {
    const target = new Uint8Array(FTX1_USAGE);
    for (const key of ['cat_settings', 'link_change', 'rt_extra']) {
      expect(new Ftx1Write({ target, optIns: [key] }).path).toBe('write');
    }
    expect(thrown(() => new Ftx1Write({ target, optIns: ['p105'] })).message).toMatch(
      /stays closed.*cat_settings, link_change, rt_extra/,
    );
    // the read machine still refuses the write-only keys
    expect(thrown(() => new Ftx1Read({ optIns: ['rt_extra'] })).kind).toBe('request');
    expect(
      new Ftx1Write({
        target,
        allBlocks: true,
        pmg: true,
        backupVe0: '0113',
        restartWait: 0.5,
        restartLimit: 6,
        keys: [1, 255],
        keySeed: 7,
        catTarget: ['KS030;'],
        optIns: ['cat_settings'],
      }).radio,
    ).toBe('ftx1');
  });

  it('can be freed', () => {
    const m = new Ftx1Write({ target: new Uint8Array(FTX1_USAGE) });
    m.free();
    expect(thrown(() => m.start()).kind).toBe('request');
  });
});
