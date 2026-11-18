// Replays a conformance protocol transcript through a machine of the package, the way the Rust and Python harnesses do:
// the recorded radio frames are fed in order, and when the recorded radio has nothing more to say before the next host
// frame (or the end) the wait in force times out ("nothing in a transcript is a wall-clock time"). The host frames the
// machine emits must equal the recorded ones byte for byte, with the gate entry the transcript names.
// This is the Node side (files read from disk, sync hashing, the write machines); the part shared with the browser tier is
// replay-core.ts.
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { Ft3185Write, Ftx1Write } from '../../src/index.js';
import type { MachineLike, Transport } from '../../src/index.js';
import { conformanceDir, readBytes, readJson, sha256 } from './conformance.js';
import { sameBytes } from './names.js';
import { blockRulesFrom, collectImages, eventBytesFrom, readMachineFor, replayBytes } from './replay-core.js';
import type { BlockRules, Replayed, Transcript } from './replay-core.js';
import type { ReplayEnv } from './shared-replay.js';

export { concat } from './names.js';
export { keyedFrame } from './replay-core.js';
export type { BlockRules, ImageDef, Replayed, Transcript, TranscriptEvent } from './replay-core.js';

export function readTranscript(name: string): Transcript {
  return readJson<Transcript>('protocol', name);
}

/** `max_len` and `end_limit` of the block read, from the protocol dictionary (not a copy of the numbers). */
export function blockRules(): BlockRules {
  const spec = JSON.parse(readFileSync(path.join(conformanceDir, '..', 'spec', 'dictionary', 'protocol_ftx1.json'), 'utf-8')) as unknown;
  return blockRulesFrom(spec);
}

export function images(t: Transcript): Map<string, Uint8Array> {
  const { images: out, pending } = collectImages(t, (p) => readBytes(p));
  for (const p of pending) if (sha256(p.bytes) !== p.want) throw new Error(`image ${p.what} does not match its digest`);
  return out;
}

/** The bytes of every event, blocks rebuilt from the named images with the keyed-frame rules. */
export function eventBytes(t: Transcript): Uint8Array[] {
  return eventBytesFrom(t, images(t), t.radio === 'ftx1' ? blockRules() : null);
}

/** What the assertions shared with the browser tier need, read from disk. */
export function nodeEnv(t: Transcript): ReplayEnv {
  return { images: images(t), rules: t.radio === 'ftx1' ? blockRules() : null, sha256 };
}

export function replay(machine: MachineLike, t: Transcript): Replayed {
  return replayBytes(machine, t, eventBytes(t));
}

/** The block keys of a write, in the order the machine asks for them: of each A0W frame, and of each A0R frame after `PS9;`. */
export function recordedKeys(t: Transcript): number[] {
  const bytes = eventBytes(t);
  const keys: number[] = [];
  let powered = false;
  t.events.forEach((e, i) => {
    if (e.dir !== 'h2r' || 'event' in e) return;
    const frame = bytes[i] as Uint8Array;
    const head = new TextDecoder().decode(frame.subarray(0, 3));
    if (head === 'A0W') keys.push(frame[3] as number);
    else if (e.label === 'PS9') powered = true;
    else if (powered && head === 'A0R') keys.push(frame[3] as number);
  });
  return keys;
}

/** The write machine of the package for the host call a transcript records. */
export function writeMachineFor(t: Transcript): MachineLike {
  const a = t.host.args;
  const imgs = images(t);
  const image = (ref: unknown): Uint8Array => {
    const name = (ref as { $image: string }).$image;
    return imgs.get(name) as Uint8Array;
  };
  if (t.radio === 'ft3185') {
    return new Ft3185Write({
      target: image(a['target']),
      live: Boolean(a['live']),
      ...(a['backup'] !== undefined ? { backup: image(a['backup']) } : {}),
    });
  }
  return new Ftx1Write({
    target: image(a['target']),
    live: Boolean(a['live']),
    backupDirGiven: a['backup_dir'] !== undefined,
    allBlocks: Boolean(a['force']),
    optIns: t.opt_ins,
    ...(a['ex_target'] !== undefined ? { exTarget: a['ex_target'] as Record<string, string> } : {}),
    ...(a['cat_target'] !== undefined ? { catTarget: a['cat_target'] as string[] } : {}),
    ...(a['backup_ve0'] !== undefined ? { backupVe0: a['backup_ve0'] as string } : {}),
    ...(a['restart_limit'] !== undefined ? { restartLimit: a['restart_limit'] as number } : {}),
    keys: recordedKeys(t),
  });
}

/** The machine of the package for the host call a transcript records. */
export function machineFor(t: Transcript): MachineLike {
  if (t.host.call === 'write') return writeMachineFor(t);
  return readMachineFor(t);
}

/**
 * A fake radio for the driver, from a transcript: a radio event is released once every host event before it in `events`
 * has been written ("a late answer is a radio event listed after a later host event"); a read with nothing released lets
 * the virtual clock run (a timeout); a `disconnect` event makes every later read and write fail; a host write must be
 * the next recorded host frame, byte for byte.
 */
export class TranscriptRadio implements Transport {
  readonly reachesRadio = false;
  clock = 0;
  closed = 0;
  readonly mismatches: string[] = [];
  readonly #t: Transcript;
  readonly #bytes: Uint8Array[];
  #hostSent = 0;
  #nextRadio = 0;
  #gone = false;

  constructor(t: Transcript) {
    this.#t = t;
    this.#bytes = eventBytes(t);
  }

  get hostFramesWritten(): number {
    return this.#hostSent;
  }

  async write(bytes: Uint8Array): Promise<void> {
    if (this.#gone) throw new Error('the port is gone');
    const hosts = this.#t.events.map((e, i) => [e, i] as const).filter(([e]) => e.dir === 'h2r');
    const next = hosts[this.#hostSent];
    if (!next) {
      this.mismatches.push(`frame ${this.#hostSent}: the transcript has no more host frames`);
    } else if (!sameBytes(this.#bytes[next[1]] as Uint8Array, bytes)) {
      this.mismatches.push(`frame ${this.#hostSent} (${next[0].label}) differs`);
    }
    this.#hostSent += 1;
  }

  async read(timeoutSeconds: number): Promise<Uint8Array> {
    if (this.#gone) throw new Error('the port is gone');
    const evs = this.#t.events;
    while (this.#nextRadio < evs.length && evs[this.#nextRadio]?.dir !== 'r2h') this.#nextRadio += 1;
    const i = this.#nextRadio;
    const ev = evs[i];
    if (!ev) {
      this.clock += timeoutSeconds;
      return new Uint8Array(0);
    }
    const hostBefore = evs.slice(0, i).filter((e) => e.dir === 'h2r').length;
    if (this.#hostSent < hostBefore) {
      this.clock += timeoutSeconds;
      return new Uint8Array(0);
    }
    this.#nextRadio += 1;
    if ('event' in ev) {
      this.#gone = true;
      throw new Error('the port is gone');
    }
    return this.#bytes[i] as Uint8Array;
  }

  async setBaud(): Promise<void> {
    if (this.#gone) throw new Error('the port is gone');
  }

  now(): number {
    return this.clock;
  }

  async close(): Promise<void> {
    this.closed += 1;
  }
}
