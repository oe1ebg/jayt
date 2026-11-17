import { describe, expect, it } from 'vitest';
import { stripWriteMachines } from '../../vite/stripWrite.ts';

const glue = (names: string[]): string =>
  [
    'export class Ftx1Read {\n    start() {}\n}\nif (Symbol.dispose) Ftx1Read.prototype[Symbol.dispose] = Ftx1Read.prototype.free;\n',
    ...names.map(
      (n) =>
        `/**\n * ${n}\n */\nexport class ${n} {\n    start() {\n        return 1;\n    }\n}\nif (Symbol.dispose) ${n}.prototype[Symbol.dispose] = ${n}.prototype.free;\n`,
    ),
    'const Ftx1ReadFinalization = (typeof FinalizationRegistry === \'undefined\')\n    ? { register: () => {} }\n    : new FinalizationRegistry(ptr => 1);\n',
    ...names.map(
      (n) => `const ${n}Finalization = (typeof FinalizationRegistry === 'undefined')\n    ? { register: () => {} }\n    : new FinalizationRegistry(ptr => 2);\n`,
    ),
  ].join('\n');

describe('stripWriteMachines', () => {
  it('removes both write classes, their dispose lines and registries, and keeps the read machine', () => {
    const out = stripWriteMachines(glue(['Ftx1Write', 'Ft3185Write']));
    expect(out).not.toContain('Ftx1Write');
    expect(out).not.toContain('Ft3185Write');
    expect(out).toContain('export class Ftx1Read');
    expect(out).toContain('Ftx1ReadFinalization');
  });

  it('throws when the glue lacks a part, rather than shipping a write machine silently', () => {
    expect(() => stripWriteMachines(glue(['Ftx1Write']))).toThrow(/Ft3185Write.*glue format changed/);
  });
});
