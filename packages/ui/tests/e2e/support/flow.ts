// The main flow of the browser tier, shared by the two radios: open a fixture, check what the page says it is, edit one channel
// name and one setting through the controls, export JSON, compare the download with the core's document for the same edit.
// Only what the page shows and downloads is read; the app's state is never touched.
import { readFileSync } from 'node:fs';
import type { Page } from '@playwright/test';
import { expect, test } from './test.js';
import { edited, expectedDocument, firstChannel, loadFixture } from './fixtures.js';
import { inMemoryFile, openFile, pageUrl } from './page.js';

const NEW_NAME = 'EDIT';

export async function runMainFlow(page: Page, fixtureName: string): Promise<void> {
  const fixture = loadFixture(fixtureName);
  const channel = firstChannel(fixture);

  await page.goto(pageUrl);
  await openFile(page, inMemoryFile(fixture.name, fixture.bytes));

  // detected format and radio (the two chips of the file bar) match the fixture's .info.json; the editor (the view tabs) is open
  const chips = page.locator('.filebar .chip');
  await expect(chips.nth(0)).toHaveText(fixture.info.format);
  await expect(chips.nth(1)).toHaveText(fixture.info.radio);
  await expect(page.locator('.filebar .filename')).toHaveText(fixture.name);
  await expect(page.getByRole('navigation', { name: 'Views' })).toBeVisible();

  // one channel: select the first row of the channel list, change its name, apply
  await page.getByRole('button', { name: 'Channels', exact: true }).click();
  await page.locator('.grid tbody tr').first().click();
  await page.getByLabel('name', { exact: true }).fill(NEW_NAME);
  await page.getByRole('button', { name: 'Apply', exact: true }).click();
  await expect(page.locator('.grid tbody tr').first()).toContainText(NEW_NAME);
  await expect(page.locator('.filebar .chip.dirty')).toHaveText('edited');

  // one setting: the first enum setting of the form (a select), set to the first other value that has a name
  await page.getByRole('button', { name: 'Settings', exact: true }).click();
  await page.locator('details').evaluateAll((all) => all.forEach((d) => ((d as HTMLDetailsElement).open = true)));
  const select = page.locator('select[id^="s-"]').first();
  await expect(select).toBeVisible();
  const id = await select.getAttribute('id');
  if (id === null) throw new Error('the setting has no id');
  const { current, options } = await select.evaluate((el) => {
    const s = el as HTMLSelectElement;
    return { current: s.value, options: [...s.options].filter((o) => !o.text.includes('(no name)')).map((o) => o.value) };
  });
  const value = options.find((o) => o !== current);
  if (value === undefined) throw new Error(`the setting ${id} has no other value to choose`);
  await select.selectOption(value);
  await expect(page.locator('.setting.bad')).toHaveCount(0);

  // export as JSON and read the downloaded file
  await page.getByRole('button', { name: 'Export / import', exact: true }).click();
  const [download] = await Promise.all([page.waitForEvent('download'), page.getByRole('button', { name: 'Save as JSON…' }).click()]);
  // saveAs, not path(): path() throws when the browser runs on a remote Playwright server
  const file = test.info().outputPath('export.json');
  await download.saveAs(file);
  const downloaded: unknown = JSON.parse(readFileSync(file, 'utf-8'));

  const expected = expectedDocument(fixture, { slot: channel.slot, name: NEW_NAME, setting: { path: id.slice('s-'.length), value } });
  expect(edited(downloaded)).toEqual(expected);
}
