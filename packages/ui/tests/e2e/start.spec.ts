// E2E-3: the built page opens from file:// and shows its start state (what apps/web/tests/integration/site.test.ts checks).
import { expect, test } from './support/test.js';
import { pageUrl } from './support/page.js';

test('the built page opens from file:// and shows the start page', async ({ page }) => {
  const problems: string[] = [];
  page.on('pageerror', (e) => problems.push(`pageerror: ${e.message}`));
  page.on('console', (m) => {
    if (m.type() === 'error') problems.push(`console error: ${m.text()}`);
  });

  await page.goto(pageUrl);
  await expect(page.getByRole('heading', { name: 'Open a codeplug file' })).toBeVisible();
  await expect(page.locator('.banner.error')).toHaveCount(0);

  // no editor is open: no view tabs, no file name
  await expect(page.getByRole('navigation', { name: 'Views' })).toHaveCount(0);
  await expect(page.locator('.filebar .filename')).toHaveCount(0);

  // the file input: the page makes it when "Open…" is pressed (it is never in the document), so it is present when the click
  // opens a file chooser
  const [chooser] = await Promise.all([page.waitForEvent('filechooser'), page.getByRole('button', { name: 'Open…', exact: true }).click()]);
  expect(chooser.isMultiple()).toBe(false);

  expect(problems).toEqual([]);
});
