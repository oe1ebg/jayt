// Desktop WebDriver tier, flows 2 and 3: the Radio panel over the scripted radio of the e2e build (no real port exists or is
// opened), and the write flow, which ends at the refusal of this build.
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { clickButton, startApp, stopApp } from './helpers.ts';

describe('desktop e2e: Radio panel', () => {
  let browser: WebdriverIO.Browser;

  beforeAll(async () => {
    browser = await startApp();
  });

  afterAll(async () => {
    await stopApp();
  });

  it('reads through the scripted radio and opens the result', async () => {
    await clickButton(browser, 'Read from a radio…');
    await browser.$('h2=Read from a radio').waitForDisplayed();

    // the desktop has no port dialog: ports are listed on demand (nothing is listed at start-up)
    await clickButton(browser, 'Find ports');
    await browser.waitUntil(
      async () => {
        const options = await browser.$$('//label[normalize-space(text())="Port"]//select/option');
        return (await options.length) > 0;
      },
      { timeoutMsg: 'the scripted radio offers no port' },
    );

    const read = browser.$('button=Read');
    await browser.waitUntil(async () => read.isEnabled(), { timeoutMsg: 'Read stays disabled' });
    await read.click();

    // the read opens the image in the session: the file view shows it
    const filename = browser.$('.filebar .filename');
    await filename.waitForDisplayed();
    expect((await filename.getText()).length).toBeGreaterThan(0);
    expect(await browser.$$('.filebar .chip')).not.toHaveLength(0);
  });

  it('refuses the write flow: live writes are not enabled in this build', async () => {
    await browser.$('nav[aria-label="Views"]').waitForDisplayed();
    // back to the Radio panel through the view tabs
    await clickButton(browser, 'Radio');
    await browser.$('h2=Write an image to the radio').waitForDisplayed();

    // write_plan: the scripted radio plans the image, and the panel asks for the backup folder
    await clickButton(browser, 'Choose image and show plan…');
    const confirm = browser.$('//label[starts-with(normalize-space(text()), "Type ")]//input');
    await confirm.waitForDisplayed();
    const label = await browser.$('//label[starts-with(normalize-space(text()), "Type ")]').getText();
    const model = /^Type (.+) to confirm/.exec(label.trim())?.[1];
    expect(model).toBeDefined();

    // the backup folder: choose_backup_dir answers for the e2e build without a native dialog (the contract's app-chosen temp dir)
    await clickButton(browser, 'Choose backup folder…');
    await browser.$('p.muted*=Backup folder:').waitForDisplayed();

    // write: the typed model name is accepted by the page; the Rust side refuses before any port is opened
    await confirm.setValue(model ?? '');
    const write = browser.$('button=Write to radio');
    await browser.waitUntil(async () => write.isEnabled(), { timeoutMsg: 'Write to radio stays disabled' });
    await write.click();
    const alert = browser.$('[role="alert"].error-text');
    await alert.waitForDisplayed();
    expect(await alert.getText()).toContain('live writes are not enabled in this build');
  });
});
