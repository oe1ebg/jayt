// The Platform of a plain browser: an `<input type=file>` for opening and a download link for saving. No radio. Used by
// apps/web; the desktop host brings its own.
import type { OpenedFile, OpenOptions, Platform } from './platform.js';

function pickFile(accept: string[] | undefined): Promise<File | null> {
  return new Promise((resolve) => {
    const input = document.createElement('input');
    input.type = 'file';
    // The format is found by content: no `accept` filter keeps a file with an unusual extension openable.
    if (accept && accept.length > 0) input.accept = accept.join(',');
    input.addEventListener('change', () => resolve(input.files?.[0] ?? null), { once: true });
    input.addEventListener('cancel', () => resolve(null), { once: true });
    input.click();
  });
}

function download(name: string, blob: Blob): void {
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = name;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 10_000);
}

export function createBrowserPlatform(): Platform {
  return {
    name: 'web',
    async openFile(options?: OpenOptions): Promise<OpenedFile | null> {
      const file = await pickFile(options?.accept);
      if (!file) return null;
      return { name: file.name, bytes: new Uint8Array(await file.arrayBuffer()) };
    },
    async saveBytes(name, bytes, mime = 'application/octet-stream') {
      download(name, new Blob([bytes as BlobPart], { type: mime }));
      return true;
    },
    async saveText(name, text, mime = 'text/plain') {
      download(name, new Blob([text], { type: `${mime};charset=utf-8` }));
      return true;
    },
  };
}
