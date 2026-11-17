import { defineConfig } from 'vitest/config';

// Two tiers (SPEC R22), like every package: `unit` is data-free and fast (`pnpm test`); `integration` drives the R15 flow
// through the logic layer over every fixture of conformance/files (`pnpm test:integration`). No DOM library: the logic
// modules are plain TypeScript; component tests and a browser end-to-end run are open points (tests/e2e/README.md).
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
          testTimeout: 120_000,
        },
      },
    ],
  },
});
