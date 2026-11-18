// Desktop WebDriver tier, flow 1: the file flow of packages/ui/tests/e2e in the real window. The e2e build's open_file ignores
// the web view and hands over a fixed synthetic FTX-1 fixture; save_file writes into a temp dir of the app.
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { channelField, clickButton, find, findAll, startApp, stopApp, waitFor } from './helpers.ts';

const NEW_NAME = 'EDIT';

describe('desktop e2e: open, edit, export', () => {
  let browser: WebdriverIO.Browser;

  beforeAll(async () => {
    browser = await startApp();
  });

  afterAll(async () => {
    await stopApp();
  });

  it('opens the fixture, edits one channel name and exports JSON', async () => {
    await clickButton(browser, 'Open a file…');

    // the file view: file name, the two chips (format, radio) and the view tabs
    const filename = await waitFor(browser, '.filebar .filename', 'displayed');
    expect((await filename.getText()).length).toBeGreaterThan(0);
    const chips = await findAll(browser, '.filebar .chip');
    expect(chips.length).toBeGreaterThanOrEqual(2);
    expect(await chips[1]?.getText()).toBe('FTX-1');
    await waitFor(browser, 'nav[aria-label="Views"]', 'displayed');

    // one channel: select the first row, change the name, apply
    await clickButton(browser, 'Channels');
    const firstRow = await waitFor(browser, '.grid tbody tr', 'clickable');
    await firstRow.click();
    const nameField = await channelField(browser, 'name');
    await nameField.waitForEnabled();
    await nameField.setValue(NEW_NAME);
    await clickButton(browser, 'Apply');
    await browser.waitUntil(async () => (await (await find(browser, '.grid tbody tr')).getText()).includes(NEW_NAME), {
      timeoutMsg: 'the edited channel name is not in the first row',
    });
    expect(await (await find(browser, '.filebar .chip.dirty')).getText()).toBe('edited');

    // export as JSON: the page shows no error banner and no alert
    await clickButton(browser, 'Export / import');
    await clickButton(browser, 'Save as JSON…');
    await browser.pause(1000);
    expect(await findAll(browser, '.banner.error')).toHaveLength(0);
  });
});
