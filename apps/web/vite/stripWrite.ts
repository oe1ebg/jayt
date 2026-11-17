// Keeps the write machines out of the production web page (ADR 0017, option A: the web tool reads, it does not write).
//
// Why a plugin: the wasm-bindgen glue of the `jayt` package declares `Ftx1Write` and `Ft3185Write` next to the read machines, and
// the lines `if (Symbol.dispose) Ftx1Write.prototype[...] = ...` and `const Ftx1WriteFinalization = new FinalizationRegistry(...)`
// are statements with effects, so the bundler keeps the classes (and their names) although no web source imports them. This
// plugin removes the two write classes, their dispose lines and their finalization registries from the glue at build time.
// Nothing in `jayt-js` or `jayt-wasm` changes; the glue on disk stays as generated.
import type { Plugin } from 'vite';

const WRITE_CLASSES = ['Ftx1Write', 'Ft3185Write'] as const;

/** `code` without the write classes of the wasm glue. Throws when a part is not where the generator puts it. */
export function stripWriteMachines(code: string): string {
  let out = code;
  for (const name of WRITE_CLASSES) {
    const parts: [string, RegExp][] = [
      ['class', new RegExp(`^(?:/\\*\\*(?:(?!\\*/)[\\s\\S])*\\*/\\n)?export class ${name} \\{[\\s\\S]*?^\\}\\n`, 'm')],
      ['dispose line', new RegExp(`^if \\(Symbol\\.dispose\\) ${name}\\.prototype\\[Symbol\\.dispose\\] = [^\\n]*\\n`, 'm')],
      ['finalization registry', new RegExp(`^const ${name}Finalization = [\\s\\S]*?;\\n`, 'm')],
    ];
    for (const [what, pattern] of parts) {
      if (!pattern.test(out)) throw new Error(`stripWrite: the ${what} of ${name} is not in the wasm glue; the glue format changed`);
      out = out.replace(pattern, '');
    }
  }
  return out;
}

export function stripWriteFromGlue(): Plugin {
  return {
    name: 'jayt-strip-write-machines',
    enforce: 'pre',
    transform(code, id) {
      if (!/[\\/]jayt_wasm\.js(\?.*)?$/.test(id)) return null;
      return { code: stripWriteMachines(code), map: null };
    },
  };
}
