// Helpers of the conformance harness that run in Node and in the browser: no `node:` module, no I/O.

export function hex(text: string): Uint8Array {
  const digits = text.replace(/\s+/g, '');
  return Uint8Array.from({ length: digits.length / 2 }, (_, i) => parseInt(digits.slice(2 * i, 2 * i + 2), 16));
}

export function stem(name: string): string {
  return name.slice(0, name.lastIndexOf('.'));
}

/** The RadioCountry a fixture was exported with (the file does not store it); see conformance/README.md. */
export function exportCountry(name: string): string | undefined {
  if (name.includes('country_uk')) return '3';
  if (name.includes('country_us')) return '1';
  return undefined;
}

/** The RadioCountry an RT Systems file is built with: 4 (made up) except for `country_us`. */
export function buildCountry(name: string): string | undefined {
  if (!name.includes('_rt_')) return undefined;
  return name.includes('country_us') ? '1' : '4';
}

/** Byte equality that needs no Node `Buffer`. */
export function sameBytes(a: Uint8Array, b: Uint8Array): boolean {
  return a.length === b.length && a.every((x, i) => x === b[i]);
}

export function concat(parts: Uint8Array[]): Uint8Array {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
}
