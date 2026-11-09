import { defineConfig } from 'vitest/config';

// Two tiers (SPEC R22): `unit` tests the build plugin as a pure function; `integration` builds the site (twice, to prove it
// is reproducible) and checks the files. A browser end-to-end run of the built site is an open point (tests/e2e/README.md of
// packages/ui).
export default defineConfig({
  test: {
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
