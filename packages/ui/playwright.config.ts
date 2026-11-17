import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineConfig, devices } from '@playwright/test';

// Browser end-to-end tier: drives the production build of apps/web in Chromium and Firefox (headless).
// globalSetup rebuilds apps/web (`pnpm -F web build`) before every run; there is no web server and no old dist is reused.
// Everything is resolved relative to this file, so the run is the same on every machine and OS.
const here = dirname(fileURLToPath(import.meta.url));

export default defineConfig({
  testDir: resolve(here, 'tests/e2e'),
  testMatch: '**/*.spec.ts',
  globalSetup: resolve(here, 'tests/e2e/global-setup.ts'),
  outputDir: resolve(here, 'test-results'),
  reporter: [['list'], ['html', { open: 'never', outputFolder: resolve(here, 'playwright-report') }]],
  projects: [
    { name: 'chromium', use: { ...devices['Desktop Chrome'], headless: true } },
    { name: 'firefox', use: { ...devices['Desktop Firefox'], headless: true } },
  ],
});
