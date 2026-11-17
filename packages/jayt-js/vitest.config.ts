import { defineConfig } from 'vitest/config';

// Two tiers (SPEC R22): `unit` is data-free and fast (`pnpm test`); `integration` replays the shared conformance corpus
// (`pnpm test:integration`). Both run against the built WebAssembly module (`pnpm build` first).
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
    ],
  },
});
