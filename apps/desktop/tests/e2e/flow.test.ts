// Desktop WebDriver tier, flow 1: the file flow of packages/ui/tests/e2e in the real window. The e2e build's open_file ignores
// the web view and hands over a fixed synthetic FTX-1 fixture; save_file writes into a temp dir of the app.
import type { Browser } from 'webdriverio';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { channelField, clickButton, startApp, stopApp } from './helpers.ts';

const NEW_NAME = 'EDIT';

describe('desktop e2e: open, edit, export', () => {
  let browser: Browser;

  beforeAll(async () => {
    browser = await startApp();
  });

  afterAll(async () => {
    await stopApp();
  });

  it('opens the fixture, edits one channel name and exports JSON', async () => {
    await clickButton(browser, 'Open a file…');

    // the file view: file name, the two chips (format, radio) and the view tabs
    const filename = browser.$('.filebar .filename');
    await filename.waitForDisplayed();
    expect((await filename.getText()).length).toBeGreaterThan(0);
    const chips = await browser.$$('.filebar .chip');
    expect(chips.length).toBeGreaterThanOrEqual(2);
    expect(await chips[1]?.getText()).toBe('ftx1');
    await browser.$('nav[aria-label="Views"]').waitForDisplayed();

    // one channel: select the first row, change the name, apply
    await clickButton(browser, 'Channels');
    const firstRow = browser.$('.grid tbody tr');
    await firstRow.waitForClickable();
    await firstRow.click();
    const name = channelField(browser, 'name');
    await name.waitForEnabled();
    await name.setValue(NEW_NAME);
    await clickButton(browser, 'Apply');
    await browser.waitUntil(async () => (await browser.$('.grid tbody tr').getText()).includes(NEW_NAME), {
      timeoutMsg: 'the edited channel name is not in the first row',
    });
    expect(await browser.$('.filebar .chip.dirty').getText()).toBe('edited');

    // export as JSON: the page shows no error banner and no alert
    await clickButton(browser, 'Export / import');
    await clickButton(browser, 'Save as JSON…');
    await browser.pause(1000);
    expect(await browser.$$('.banner.error')).toHaveLength(0);
  });
});
