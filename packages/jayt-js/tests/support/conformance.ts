// Helpers of the integration tier: the shared conformance corpus (`conformance/`, SPEC R8) read from disk.
import { createHash } from 'node:crypto';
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

export function sha256(bytes: Uint8Array): string {
  return createHash('sha256').update(bytes).digest('hex');
}

export { buildCountry, exportCountry, hex, stem } from './names.js';

/** The byte fixtures of a conformance directory (everything that is not a `.json` companion), sorted by name. */
export function byteFixtures(dir: string): string[] {
  return readdirSync(path.join(conformanceDir, dir))
    .filter((n) => !n.endsWith('.json'))
    .sort();
}
