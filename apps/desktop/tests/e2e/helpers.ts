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

/** Start the e2e build of the app and open a WebDriver session on its window. */
export async function startApp(): Promise<Browser> {
  session = await startWdioSession(createTauriCapabilities(appBinary(), { driverProvider: 'embedded' }));
  return session;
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
  const button = browser.$(`button=${text}`);
  await button.waitForClickable();
  await button.click();
}

/** The text input of a channel form field (`<label class="field"><span class="label">key</span><input></label>`). */
export function channelField(browser: Browser, key: string) {
  return browser.$(`//label[contains(@class,'field')][span[@class='label' and normalize-space()='${key}']]/input`);
}
