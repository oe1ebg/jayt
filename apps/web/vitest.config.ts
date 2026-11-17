import { defineConfig } from 'vitest/config';

// Two tiers (SPEC R22): `unit` tests the app's own modules; `integration` builds the site (twice, to prove it
// is reproducible) and checks the files. The browser end-to-end run of the built site is separate: Playwright, `tools/ci.sh --e2e`
// (packages/ui/tests/e2e/README.md).
// Coverage (v8, lcov of src/**/*.{ts,js} only; v8 cannot remap .svelte files) is measured only with `--coverage`
// (tools/ci.sh --coverage).
export default defineConfig({
  test: {
    coverage: { provider: 'v8', include: ['src/**/*.{ts,js}'], reporter: ['lcov'] },
    projects: [
      { test: { name: 'unit', include: ['tests/unit/**/*.test.ts'], environment: 'node' } },
      {
        test: {
          name: 'integration',
          include: ['tests/integration/**/*.test.ts'],
          environment: 'node',
          testTimeout: 300_000,
          hookTimeout: 300_000,
        },
      },
    ],
  },
});
