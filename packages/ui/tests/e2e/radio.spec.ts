// E2E-4: the radio panel with the no-port serial mock, and the write flow that stays refused (ADR 0017: the web tool has no
// write member, the panel shows the refused state instead of hiding the section). The mock rejects requestPort(), so the
// panel never gets a port.
import { expect, test } from './support/test.js';
import { pageUrl } from './support/page.js';

test('the radio panel shows the no-port state and the write flow is refused', async ({ page }) => {
  await page.goto(pageUrl);
  await page.getByRole('button', { name: 'Read from a radio…' }).click();
  await expect(page.getByRole('heading', { name: 'Read from a radio' })).toBeVisible();

  // choosing a port: the mock rejects with NotFoundError, which the web radio treats as a cancelled dialog
  await page.getByRole('button', { name: 'Choose port…' }).click();

  // no port name, no connected state, nothing to read from
  await expect(page.getByLabel('Port', { exact: true }).locator('option')).toHaveCount(0);
  await expect(page.getByText('(from the port)')).toHaveCount(0);
  await expect(page.getByText(/\bconnected\b/i)).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Read', exact: true })).toBeDisabled();
  await expect(page.getByRole('button', { name: 'Identify' })).toBeDisabled();

  // no live write action is offered; the refusal is in the DOM with its message
  for (const name of ['Write to radio', 'Choose image and show plan…', 'Choose backup folder…', 'Download backup…']) {
    await expect(page.getByRole('button', { name })).toHaveCount(0);
  }
  await expect(page.getByRole('heading', { name: 'Write an image to the radio' })).toBeVisible();
  await expect(page.getByRole('alert')).toHaveText(
    'Writing to a radio is not available in the web tool. Nothing was opened or sent. Use the desktop app or the jayt command-line tool to write.',
  );
});
