import { svelte } from '@sveltejs/vite-plugin-svelte';
import { svelteTesting } from '@testing-library/svelte/vite';
import { defineConfig } from 'vitest/config';

// Two tiers (SPEC R22), like every package: `unit` is data-free and fast (`pnpm test`); `integration` drives the R15 flow
// through the logic layer over every fixture of conformance/files (`pnpm test:integration`).
// Component tests: both projects compile `.svelte` files (the Svelte plugin) and resolve the `browser` condition, so that
// Svelte 5 mounts components instead of resolving its server build. Every test file runs in node, except the files named
// `*.component.test.ts`, which declare `// @vitest-environment jsdom` in their first line (@testing-library/svelte needs a DOM).
// Vitest 4 and later have no `environmentMatchGlobs`, and the project names `unit` and `integration` are fixed by the scripts, so
// a per-file docblock is the one selection that works for both tiers without a third project.
// Coverage (v8, lcov of src/**/*.{ts,js} only; v8 cannot remap .svelte files) is measured only with `--coverage`
// (tools/ci.sh --coverage). The browser end-to-end run is separate (Playwright, tests/e2e/README.md).
export default defineConfig({
  // svelteTesting adds the `browser` condition and keeps svelte inlined for vite; the cleanup is called by the tests (node tests share it)
  plugins: [svelte(), svelteTesting({ autoCleanup: false })],
  resolve: { conditions: ['browser'] },
  test: {
    coverage: { provider: 'v8', include: ['src/**/*.{ts,js}'], reporter: ['lcov'] },
    projects: [
      { extends: true, test: { name: 'unit', include: ['tests/unit/**/*.test.ts'], environment: 'node' } },
      {
        extends: true,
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
