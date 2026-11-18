// Helpers of the desktop WebDriver tier: the binary of the e2e build, the session, and small page helpers.
// The app is started through the embedded WebDriver server of the e2e build (@wdio/tauri-service, driver provider `embedded`);
// stock tauri-driver is not used because it has no macOS support. The e2e build has a scripted radio: no real port is touched.
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { cleanupWdioSession, createTauriCapabilities, startWdioSession } from '@wdio/tauri-service';

type Browser = WebdriverIO.Browser;

let session: Browser | undefined;

const here = path.dirname(fileURLToPath(import.meta.url));

/** The root of the repository (apps/desktop/tests/e2e is four levels below it). */
export const repoRoot = path.resolve(here, '../../../..');

/** target/debug/jayt-desktop of the workspace target directory (CARGO_TARGET_DIR if set, else <repo root>/target). */
export function appBinary(): string {
  const targetDir = process.env['CARGO_TARGET_DIR'];
  const target = targetDir ? path.resolve(repoRoot, targetDir) : path.join(repoRoot, 'target');
  return path.join(target, 'debug', process.platform === 'win32' ? 'jayt-desktop.exe' : 'jayt-desktop');
}

/** The most characters of the page source that a failed lookup puts into its error message. */
export const PAGE_SOURCE_MAX_CHARS = 4000;

/** How long startApp waits for the app root to render: 30000 ms (30 s). */
export const APP_ROOT_TIMEOUT_MS = 30_000;

/** The first child of `<div id="app">`: mount() of packages/ui renders the Svelte App into that target, so this fails on an empty page. */
const APP_ROOT_SELECTOR = '#app > *';

type Element = WebdriverIO.Element;
type Elements = Element[];

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** Run a lookup or wait; on failure rethrow with the original message and the (cut) page source, the original error as `cause`. */
export async function withPageSource<T>(browser: Browser, action: () => Promise<T>): Promise<T> {
  try {
    return await action();
  } catch (original) {
    let page: string;
    try {
      const source = await browser.getPageSource();
      page = source.length > PAGE_SOURCE_MAX_CHARS ? `${source.slice(0, PAGE_SOURCE_MAX_CHARS)}… (cut)` : source;
    } catch (sourceError) {
      page = `(page source not available: ${messageOf(sourceError)})`;
    }
    throw new Error(`${messageOf(original)}\nPage source:\n${page}`, { cause: original });
  }
}

/** Look up one element (`browser.$`); a failure carries the page source. */
export function find(browser: Browser, selector: string): Promise<Element> {
  // awaiting the chainable returned by `$` yields the resolved element; its static type is the chainable, hence the cast
  return withPageSource(browser, async () => (await browser.$(selector)) as unknown as Element);
}

/** Look up all matching elements (`browser.$$`); a failure carries the page source. */
export function findAll(browser: Browser, selector: string): Promise<Elements> {
  return withPageSource(browser, async () => [...(await browser.$$(selector))] as unknown as Elements);
}

/** Wait until the element matching `selector` is in the given state and return it; a failure carries the page source. */
export function waitFor(
  browser: Browser,
  selector: string,
  state: 'exist' | 'displayed' | 'clickable' | 'enabled',
  options: { timeout?: number } = {},
): Promise<Element> {
  return withPageSource(browser, async () => {
    const element = (await browser.$(selector)) as unknown as Element;
    switch (state) {
      case 'exist':
        await element.waitForExist(options);
        break;
      case 'displayed':
        await element.waitForDisplayed(options);
        break;
      case 'clickable':
        await element.waitForClickable(options);
        break;
      case 'enabled':
        await element.waitForEnabled(options);
        break;
    }
    return element;
  });
}

/** Start the e2e build of the app and open a WebDriver session on its window. */
export async function startApp(): Promise<Browser> {
  const started = await startWdioSession(createTauriCapabilities(appBinary(), { driverProvider: 'embedded' }));
  session = started;
  try {
    await waitFor(started, APP_ROOT_SELECTOR, 'exist', { timeout: APP_ROOT_TIMEOUT_MS });
  } catch (error) {
    // no app process may outlive a failed start
    await stopApp();
    throw error;
  }
  return started;
}

/** End the session and stop the app; safe to call when the session never started. */
export async function stopApp(): Promise<void> {
  const current = session;
  session = undefined;
  if (current) {
    await cleanupWdioSession(current);
  }
}

/** Click a button by its exact visible text. */
export async function clickButton(browser: Browser, text: string): Promise<void> {
  const button = await waitFor(browser, `button=${text}`, 'clickable');
  await withPageSource(browser, () => button.click());
}

/** The text input of a channel form field (`<label class="field"><span class="label">key</span><input></label>`). */
export function channelField(browser: Browser, key: string): Promise<Element> {
  return find(browser, `//label[contains(@class,'field')][span[@class='label' and normalize-space()='${key}']]/input`);
}
