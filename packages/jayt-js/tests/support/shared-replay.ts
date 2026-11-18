// Assertions on the read-transcript replays, shared by the Node integration tier and the browser tier (no `node:` module).
// The caller loads the images and the block rules up front and says how to hash; the assertions never touch a file.
import { expect } from 'vitest';
import { concat } from './names.js';
import { eventBytesFrom, readMachineFor, replayBytes } from './replay-core.js';
import type { BlockRules, Replayed, Transcript } from './replay-core.js';

export type Hasher = (bytes: Uint8Array) => string | Promise<string>;

/** What a replay needs besides the transcript: its images, the block rules (FTX-1 only) and a hash function. */
export interface ReplayEnv {
  images: Map<string, Uint8Array>;
  rules: BlockRules | null;
  sha256: Hasher;
}

/** The one rule that picks the transcript files of `conformance/protocol`, for both tiers. */
export function transcriptFileNames(listing: readonly string[]): string[] {
  return listing.filter((n) => n.endsWith('.transcript.json')).sort();
}

/** The read transcripts among the loaded ones, for both tiers (the web build has no write machine). */
export function readTranscriptsOf<T extends Transcript>(all: ReadonlyArray<readonly [string, T]>): Array<readonly [string, T]> {
  return all.filter(([, t]) => t.path === 'read');
}

/** The corpus guard: no empty set, and the read set has the size the corpus documents. */
export function expectReadCorpus(all: ReadonlyArray<readonly [string, Transcript]>): void {
  expect(all.length).toBeGreaterThan(0);
  expect(readTranscriptsOf(all).length).toBe(15);
}

function replayRead(t: Transcript, env: ReplayEnv): Replayed {
  return replayBytes(readMachineFor(t), t, eventBytesFrom(t, env.images, env.rules));
}

export async function expectReadReplay(t: Transcript, env: ReplayEnv): Promise<void> {
  const r = replayRead(t, env);
  const o = t.outcome;
  expect(r.end.status).toBe(o.status);
  if (r.end.type === 'done') {
    expect(r.end.image === null ? null : await env.sha256(r.end.image)).toBe(o.image_sha256);
    expect(r.end.details).toEqual(o.details);
  } else {
    expect(r.end.reason).toBe(o.reason);
    // the reference gate words its refusals itself
    const details = Object.fromEntries(Object.entries(o.details).filter(([k]) => k !== 'gate'));
    expect(r.end.details).toEqual(details);
  }
  expect(r.leftHost).toBe(0);
  if (r.end.type === 'done') expect(r.left).toBe(0);
  expect(r.sent).toBe(t.events.filter((e) => e.dir === 'h2r').length);
}

export async function expectFrameDigests(t: Transcript, env: ReplayEnv): Promise<void> {
  // the radio frames (blocks rebuilt here) and the host frames, each in event order
  const bytes = eventBytesFrom(t, env.images, env.rules);
  const h2r = concat(bytes.filter((_, i) => t.events[i]?.dir === 'h2r'));
  const r2h = concat(bytes.filter((_, i) => t.events[i]?.dir === 'r2h'));
  expect(await env.sha256(h2r)).toBe(t.frames_sha256.h2r);
  expect(await env.sha256(r2h)).toBe(t.frames_sha256.r2h);
}

/** The gated read: the opt-in is not open, the gate refuses the frame the transcript records. */
export function expectGatedRead(t: Transcript, env: ReplayEnv): void {
  expect(t.opt_ins).toEqual([]);
  expect(t.outcome).toMatchObject({ status: 'refused', reason: 'not_admitted' });
  const r = replayRead(t, env);
  expect(r.end).toMatchObject({ type: 'failed', status: 'refused', reason: 'not_admitted' });
  expect(r.end.type === 'failed' && r.end.gate).toBeTruthy();
  // it stopped at the recorded frame: everything the transcript has was consumed, nothing was sent beyond it
  expect(r.leftHost).toBe(0);
  expect(r.sent).toBe(t.events.filter((e) => e.dir === 'h2r').length);
}

export function expectNoBackup(t: Transcript, env: ReplayEnv): void {
  expect(replayRead(t, env).backups).toEqual([]);
}
