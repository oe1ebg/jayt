import { defineConfig } from 'vitest/config';

// Two tiers (SPEC R22): `unit` is data-free and fast (`pnpm test`); `integration` replays the shared conformance corpus
// (`pnpm test:integration`). Both run against the built WebAssembly module (`pnpm build` first).
export default defineConfig({
  test: {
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
    ],
  },
});
