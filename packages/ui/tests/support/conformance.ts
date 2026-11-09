// Helpers of the integration tier: the shared conformance corpus (`conformance/`, SPEC R8) read from disk.
import { readdirSync, readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

export const conformanceDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../../conformance');

export function readBytes(...parts: string[]): Uint8Array {
  return new Uint8Array(readFileSync(path.join(conformanceDir, ...parts)));
}

export function readJson<T = unknown>(...parts: string[]): T {
  return JSON.parse(readFileSync(path.join(conformanceDir, ...parts), 'utf-8')) as T;
}

/** The byte fixtures of a conformance directory (everything that is not a `.json` companion), sorted by name. */
export function byteFixtures(dir: string): string[] {
  return readdirSync(path.join(conformanceDir, dir))
    .filter((n) => !n.endsWith('.json'))
    .sort();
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
