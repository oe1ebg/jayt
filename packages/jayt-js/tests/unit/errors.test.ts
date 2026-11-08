import { describe, expect, it } from 'vitest';
import { JaytError } from '../../src/index.js';
import { guard, toJaytError } from '../../src/errors.js';

describe('toJaytError', () => {
  it('keeps a JaytError', () => {
    const e = new JaytError('parse', 'x', { offset: 4, region: 'r' });
    expect(toJaytError(e)).toBe(e);
    expect(e).toMatchObject({ name: 'JaytError', kind: 'parse', offset: 4, region: 'r' });
    expect(e).toBeInstanceOf(Error);
  });

  it('turns the plain object of the module into a JaytError', () => {
    const e = toJaytError({ kind: 'parse', message: 'bad', offset: 93, region: 'ft3185_rt.header' });
    expect(e).toMatchObject({ kind: 'parse', message: 'bad', offset: 93, region: 'ft3185_rt.header' });
    const plain = toJaytError({ kind: 'request', message: 'm' });
    expect([plain.offset, plain.region]).toEqual([undefined, undefined]);
    expect(toJaytError({ kind: 'request', message: 'm', offset: 'x', region: 4 }).offset).toBeUndefined();
  });

  it('anything else is an internal error, with the message of the cause', () => {
    expect(toJaytError(new RangeError('boom'))).toMatchObject({ kind: 'internal', message: 'boom' });
    expect(toJaytError('text')).toMatchObject({ kind: 'internal', message: 'text' });
    expect(toJaytError({ kind: 'not-a-kind', message: 'm' }).kind).toBe('internal');
    expect(toJaytError(null).kind).toBe('internal');
  });

  it('guard maps what the call throws and returns what it returns', () => {
    expect(guard(() => 5)).toBe(5);
    expect(() =>
      guard(() => {
        throw { kind: 'document', message: 'd' };
      }),
    ).toThrow(JaytError);
  });
});
