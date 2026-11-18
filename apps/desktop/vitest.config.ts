import { defineConfig } from 'vitest/config';

// Three tiers (SPEC R22): `unit` tests the desktop Platform against a fake of the Tauri bridge (data-free, fast);
// `integration` builds the front end and checks the files the window will serve, and drives the shared UI logic over the
// desktop Platform with the recorded outcome of a read. `e2e` drives the real window of the e2e build (`cargo build -p
// jayt-desktop --features e2e,integration`, scripted radio, embedded WebDriver server) with webdriverio; it runs only through
// `pnpm -F desktop test:e2e` and `tools/ci.sh --e2e` (README.md, "End-to-end tests"). It is not in `test`, `test:integration`
// or any coverage run.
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
      {
        test: {
          name: 'e2e',
          include: ['tests/e2e/**/*.test.ts'],
          environment: 'node',
          testTimeout: 120_000,
          hookTimeout: 120_000,
          maxWorkers: 1,
          fileParallelism: false,
        },
      },
    ],
  },
});
