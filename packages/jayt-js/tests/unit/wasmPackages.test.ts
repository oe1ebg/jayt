// The two wasm packages of the build (scripts/build-wasm.mjs): `wasm-pkg/` has the write machines, `wasm-pkg-web/` (built
// with --no-default-features, what the production web page uses; ADR 0017) has none. Data-free: it reads the generated glue.
// tools/ci.sh builds both before the tests; the test skips (and says so) only when a package has not been built.
import { existsSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const files = ['jayt_wasm.js', 'jayt_wasm.d.ts'];
const names = ['Ftx1Write', 'Ft3185Write'];

function present(dir: string): boolean {
  const ok = files.every((f) => existsSync(path.join(root, dir, f)));
  if (!ok) console.warn(`${dir}/ is not built (pnpm -F jayt build): skipping its check`);
  return ok;
}

describe('write machines in the wasm packages', () => {
  it.skipIf(!present('wasm-pkg'))('the full package (wasm-pkg/) exports Ftx1Write and Ft3185Write', () => {
    for (const f of files) {
      const text = readFileSync(path.join(root, 'wasm-pkg', f), 'utf-8');
      for (const n of names) expect(text.includes(n), `wasm-pkg/${f} ${n}`).toBe(true);
    }
  });

  it.skipIf(!present('wasm-pkg-web'))('the no-write package (wasm-pkg-web/) has neither', () => {
    for (const f of files) {
      const text = readFileSync(path.join(root, 'wasm-pkg-web', f), 'utf-8');
      for (const n of names) expect(text.includes(n), `wasm-pkg-web/${f} ${n}`).toBe(false);
    }
  });
});
