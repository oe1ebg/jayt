// The one `test` and `expect` every e2e spec imports. The auto fixture installs the no-port serial mock into the page before
// the page loads anything, so a test that reaches the page without the mock cannot be written by accident.
import { expect, test as base } from '@playwright/test';
import { installNoPortSerial } from './serialMock.js';

export const test = base.extend<{ noPortSerial: void }>({
  noPortSerial: [
    async ({ page }, use) => {
      await page.addInitScript(installNoPortSerial);
      await use();
    },
    { auto: true },
  ],
});

export { expect };
