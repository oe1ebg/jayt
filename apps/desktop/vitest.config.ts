import { defineConfig } from 'vitest/config';

// Two tiers (SPEC R22): `unit` tests the desktop Platform against a fake of the Tauri bridge (data-free, fast);
// `integration` builds the front end and checks the files the window will serve, and drives the shared UI logic over the
// desktop Platform with the recorded outcome of a read. The Tauri driver end-to-end run (WebDriver) is an open point
// (README.md, "Not yet").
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
