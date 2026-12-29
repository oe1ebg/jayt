import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { playwright } from '@vitest/browser-playwright';
import { defineConfig } from 'vitest/config';

const packageDir = path.dirname(fileURLToPath(import.meta.url));
const conformanceDir = path.resolve(packageDir, '../../conformance');
const protocolFtx1 = path.resolve(packageDir, '../../spec/dictionary/protocol_ftx1.json');
const webGlue = path.join(packageDir, 'wasm-pkg-web', 'jayt_wasm.js');

// The browser tier reads the shared corpus on the vitest server, read-only, and only below conformance/ (plus the one
// protocol dictionary the block rules come from). Nothing is copied into the package.
function inConformance(parts: string[]): string {
  const file = path.resolve(conformanceDir, ...parts);
  if (file !== conformanceDir && !file.startsWith(conformanceDir + path.sep)) throw new Error('outside conformance/');
  return file;
}

// The variables Playwright's own test runner reads; the vitest provider does not, so they are passed on here.
const wsEndpoint = process.env['PW_TEST_CONNECT_WS_ENDPOINT'];
const exposeNetwork = process.env['PW_TEST_CONNECT_EXPOSE_NETWORK'] ?? '<loopback>';

const corpusCommands = {
  conformanceList: (_ctx: unknown, dir: string) => readdirSync(inConformance([dir])).sort(),
  conformanceBase64: (_ctx: unknown, ...parts: string[]) => readFileSync(inConformance(parts)).toString('base64'),
  conformanceText: (_ctx: unknown, ...parts: string[]) => readFileSync(inConformance(parts), 'utf-8'),
  protocolFtx1Text: () => readFileSync(protocolFtx1, 'utf-8'),
};

// Three tiers (SPEC R22): `unit` is data-free and fast (`pnpm test`); `integration` replays the shared conformance corpus
// (`pnpm test:integration`). Both run against the built WebAssembly module (`pnpm build` first). `browser` runs the same
// harness in headless Chromium and Firefox against the web build `wasm-pkg-web/` (no write machines, ADR 0017); it needs
// the Playwright browsers and runs under `tools/ci.sh --e2e` (`pnpm test:browser`). `--project unit` and
// `--project integration` start no browser.
// Coverage (v8, lcov of src/**/*.{ts,js} only; v8 cannot remap .svelte files) is measured only with `--coverage`;
// tools/ci.sh --coverage does that and tools/check_coverage.py --js enforces the floors of tools/coverage_floors.json.
export default defineConfig({
  test: {
    coverage: { provider: 'v8', include: ['src/**/*.{ts,js}'], reporter: ['lcov'] },
    projects: [
      {
        test: {
          name: 'unit',
          include: ['tests/unit/**/*.test.ts'],
          environment: 'node',
        },
      },
      {
        test: {
          name: 'integration',
          include: ['tests/integration/**/*.test.ts'],
          environment: 'node',
          testTimeout: 60_000,
        },
      },
      {
        test: {
          name: 'browser',
          include: ['tests/browser/**/*.test.ts'],
          testTimeout: 60_000,
          browser: {
            enabled: true,
            headless: true,
            provider: playwright(wsEndpoint ? { connectOptions: { wsEndpoint, exposeNetwork } } : {}),
            instances: [{ browser: 'chromium' }, { browser: 'firefox' }],
            commands: corpusCommands,
          },
        },
        // the Node build is `../wasm-pkg/jayt_wasm.js` in src/wasm.ts; this project loads the web build instead
        resolve: { alias: [{ find: /^\.\.\/wasm-pkg\/jayt_wasm\.js$/, replacement: webGlue }] },
      },
    ],
  },
});
