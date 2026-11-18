// Loads the shared conformance corpus into a browser test. The files are read on the vitest server by the commands of
// vitest.config.ts (read-only, confined to conformance/ and the one protocol dictionary); nothing is copied into the
// package. Hashing is Web Crypto. No `node:` module here.
import { commands } from 'vitest/browser';
import { blockRulesFrom, collectImages } from './replay-core.js';
import type { Transcript } from './replay-core.js';
import { transcriptFileNames } from './shared-replay.js';
import type { ReplayEnv } from './shared-replay.js';

interface CorpusCommands {
  conformanceList(dir: string): Promise<string[]>;
  conformanceBase64(...parts: string[]): Promise<string>;
  conformanceText(...parts: string[]): Promise<string>;
  protocolFtx1Text(): Promise<string>;
}

const server = commands as unknown as CorpusCommands;

export async function readBytes(...parts: string[]): Promise<Uint8Array> {
  const binary = atob(await server.conformanceBase64(...parts));
  return Uint8Array.from(binary, (c) => c.charCodeAt(0));
}

export async function readJson<T = unknown>(...parts: string[]): Promise<T> {
  return JSON.parse(await server.conformanceText(...parts)) as T;
}

/** The byte fixtures of a conformance directory (everything that is not a `.json` companion), sorted by name. */
export async function byteFixtures(dir: string): Promise<string[]> {
  return (await server.conformanceList(dir)).filter((n) => !n.endsWith('.json')).sort();
}

export async function transcriptNames(): Promise<string[]> {
  return transcriptFileNames(await server.conformanceList('protocol'));
}

export async function sha256(bytes: Uint8Array): Promise<string> {
  const digest = await crypto.subtle.digest('SHA-256', new Uint8Array(bytes));
  return Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, '0')).join('');
}

/** The images and block rules of a transcript, loaded and checked against their digests. */
export async function loadReplayEnv(t: Transcript): Promise<ReplayEnv> {
  const files = new Map<string, Uint8Array>();
  for (const def of Object.values(t.images)) {
    if (def.path !== undefined) files.set(def.path, await readBytes(def.path));
  }
  const { images, pending } = collectImages(t, (p) => files.get(p) as Uint8Array);
  for (const p of pending) {
    if ((await sha256(p.bytes)) !== p.want) throw new Error(`image ${p.what} does not match its digest`);
  }
  const rules = t.radio === 'ftx1' ? blockRulesFrom(JSON.parse(await server.protocolFtx1Text())) : null;
  return { images, rules, sha256 };
}
