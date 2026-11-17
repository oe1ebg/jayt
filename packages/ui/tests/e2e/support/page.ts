// Page helpers of the browser tier: the file:// URL of the built page and the way a file reaches it.
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import type { Page } from '@playwright/test';

/** apps/web/dist/index.html, resolved from this file (no absolute path in the source). */
export const pageUrl: string = pathToFileURL(
  path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../../../apps/web/dist/index.html'),
).href;

export interface InMemoryFile {
  name: string;
  mimeType: string;
  buffer: Buffer;
}

export function inMemoryFile(name: string, bytes: Uint8Array): InMemoryFile {
  return { name, mimeType: 'application/octet-stream', buffer: Buffer.from(bytes) };
}

/**
 * Give the page a file. The page makes its `<input type=file>` when "Open…" is pressed (browserPlatform.ts) and never puts it
 * into the document, so the file goes in through the file chooser that the click opens: the same input, set the way
 * setInputFiles sets it.
 */
export async function openFile(page: Page, file: InMemoryFile): Promise<void> {
  const [chooser] = await Promise.all([page.waitForEvent('filechooser'), page.getByRole('button', { name: 'Open…', exact: true }).click()]);
  await chooser.setFiles(file);
}
