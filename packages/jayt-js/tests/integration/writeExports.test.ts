// Integration tier: the full package (wasm-pkg/, the one vitest resolves) exposes the write machines at run time, and a
// write machine can be constructed (a dry run: it sends nothing, and no port is involved).
import { describe, expect, it } from 'vitest';
import { Ft3185Write, Ftx1Write } from '../../src/index.js';
import { wasm } from '../../src/wasm.js';

describe('the full wasm package', () => {
  it('exposes Ftx1Write and Ft3185Write', () => {
    const b = wasm as unknown as Record<string, unknown>;
    expect(typeof b['Ftx1Write']).toBe('function');
    expect(typeof b['Ft3185Write']).toBe('function');
  });

  it('constructs a write machine on the write path', () => {
    expect(new Ftx1Write({ target: new Uint8Array(0) }).path).toBe('write');
    expect(new Ft3185Write({ target: new Uint8Array(0) }).path).toBe('write');
  });
});
