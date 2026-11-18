// Browser tier: the browser project loads the web build of the module (`wasm-pkg-web/`, built without the `write` feature
// of jayt-wasm, ADR 0017), not the Node build. The glue bindings that `src/wasm.ts` loaded have no write machine; the
// read machines are there.
import { describe, expect, it } from 'vitest';
import { wasm } from '../../src/wasm.js';

describe('the web build', () => {
  it('has no export whose name matches /write/i (no Ftx1Write, no Ft3185Write)', () => {
    const names = Object.keys(wasm);
    expect(names.filter((k) => /write/i.test(k))).toEqual([]);
    // the module is the real one: the read machines and the file functions are there
    expect(names).toEqual(expect.arrayContaining(['Ftx1Read', 'Ft3185Read', 'detect']));
  });
});
