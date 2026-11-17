// E2E-6: input that is not a codeplug is refused and the page stays usable. The inputs are built here, in memory: bytes that
// are no radio format, and a truncated copy of a conformance file. Nothing is added to the repository.
import { loadFixture } from './support/fixtures.js';
import { inMemoryFile, openFile, pageUrl } from './support/page.js';
import { expect, test } from './support/test.js';

test('non-radio and truncated input is refused, and a valid file opens afterwards', async ({ page }) => {
  await page.goto(pageUrl);
  const views = page.getByRole('navigation', { name: 'Views' });
  const refusal = page.locator('.banner.error');

  const noise = Uint8Array.from({ length: 300 }, (_, i) => (i * 37 + 11) & 0xff);
  const image = loadFixture('synthetic_ftx1_image_basic.bin');
  const inputs = [
    { name: 'not-a-radio.bin', bytes: noise },
    { name: 'cut-short.bin', bytes: image.bytes.slice(0, 1000) },
  ];
  for (const input of inputs) {
    await openFile(page, inMemoryFile(input.name, input.bytes));
    // the refusal names the file; no editor opens, and with no document there is no export control at all
    await expect(refusal).toBeVisible();
    await expect(refusal).toContainText(`${input.name}:`);
    await expect(views).toHaveCount(0);
    await expect(page.getByRole('heading', { name: 'Open a codeplug file' })).toBeVisible();
    await expect(page.getByRole('button', { name: 'Save as JSON…' })).toHaveCount(0);
    await refusal.getByRole('button', { name: 'Dismiss' }).click();
    await expect(refusal).toHaveCount(0);
  }

  // the page stays usable: a valid fixture opens
  await openFile(page, inMemoryFile(image.name, image.bytes));
  await expect(views).toBeVisible();
  await expect(page.locator('.filebar .chip').nth(0)).toHaveText(image.info.format);
  await expect(refusal).toHaveCount(0);
});
