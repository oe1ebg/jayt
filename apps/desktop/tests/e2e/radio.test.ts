// Desktop WebDriver tier, flows 2 and 3: the Radio panel over the scripted radio of the e2e build (no real port exists or is
// opened), and the write flow, which ends at the refusal of this build.
import { afterAll, beforeAll, describe, expect, it } from 'vitest';
import { clickButton, find, findAll, startApp, stopApp, waitFor } from './helpers.ts';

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
    await waitFor(browser, 'h2=Read from a radio', 'displayed');

    // the desktop has no port dialog: ports are listed on demand (nothing is listed at start-up)
    await clickButton(browser, 'Find ports');
    await browser.waitUntil(
      async () => {
        const options = await findAll(browser, '//label[normalize-space(text())="Port"]//select/option');
        return options.length > 0;
      },
      { timeoutMsg: 'the scripted radio offers no port' },
    );

    const read = await find(browser, 'button=Read');
    await browser.waitUntil(async () => read.isEnabled(), { timeoutMsg: 'Read stays disabled' });
    await read.click();

    // the read opens the image in the session: the file view shows it
    const filename = await waitFor(browser, '.filebar .filename', 'displayed');
    expect((await filename.getText()).length).toBeGreaterThan(0);
    expect(await findAll(browser, '.filebar .chip')).not.toHaveLength(0);
  });

  it('refuses the write flow: live writes are not enabled in this build', async () => {
    await waitFor(browser, 'nav[aria-label="Views"]', 'displayed');
    // back to the Radio panel through the view tabs
    await clickButton(browser, 'Radio');
    await waitFor(browser, 'h2=Write an image to the radio', 'displayed');

    // the panel was unmounted while the file view showed: its port list is empty again, so list the ports before planning
    await clickButton(browser, 'Find ports');
    await browser.waitUntil(
      async () => (await findAll(browser, '//label[normalize-space(text())="Port"]//select/option')).length > 0,
      { timeoutMsg: 'the scripted radio offers no port' },
    );

    // write_plan: the scripted radio plans the image, and the panel asks for the backup folder
    await clickButton(browser, 'Choose image and show plan…');
    const confirm = await waitFor(browser, '//label[starts-with(normalize-space(text()), "Type ")]//input', 'displayed');
    const label = await (await find(browser, '//label[starts-with(normalize-space(text()), "Type ")]')).getText();
    const model = /^Type (.+) to confirm/.exec(label.trim())?.[1];
    expect(model).toBeDefined();

    // the backup folder: choose_backup_dir answers for the e2e build without a native dialog (the contract's app-chosen temp dir)
    await clickButton(browser, 'Choose backup folder…');
    await waitFor(browser, 'p.muted*=Backup folder:', 'displayed');

    // write: the typed model name is accepted by the page; the Rust side refuses before any port is opened
    await confirm.setValue(model ?? '');
    const write = await find(browser, 'button=Write to radio');
    await browser.waitUntil(async () => write.isEnabled(), { timeoutMsg: 'Write to radio stays disabled' });
    await write.click();
    const alert = await waitFor(browser, '[role="alert"].error-text', 'displayed');
    expect(await alert.getText()).toContain('live writes are not enabled in this build');
  });
});
