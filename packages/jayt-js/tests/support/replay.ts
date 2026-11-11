// Replays a conformance protocol transcript through a machine of the package, the way the Rust and Python harnesses do:
// the recorded radio frames are fed in order, and when the recorded radio has nothing more to say before the next host
// frame (or the end) the wait in force times out ("nothing in a transcript is a wall-clock time"). The host frames the
// machine emits must equal the recorded ones byte for byte, with the gate entry the transcript names.
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { Ft3185Read, Ft3185Write, Ftx1Read, Ftx1Write } from '../../src/index.js';
import type { Transport } from '../../src/index.js';
import type { Action, DoneAction, FailedAction, MachineLike, SaveBackupAction } from '../../src/index.js';
import { conformanceDir, hex, readBytes, readJson, sha256 } from './conformance.js';

export interface ImageDef {
  path?: string;
  from?: string;
  patches?: { offset: number; hex: string }[];
  sha256: string;
}

export type TranscriptEvent =
  | { dir: 'h2r' | 'r2h'; label: string; entry?: string; hex: string }
  | { dir: 'r2h'; label: string; block: { frame: string; addr: number; len: number; key: number; data: string } }
  | { dir: 'r2h'; label: string; event: 'disconnect' }
  | { dir: 'h2r'; label: string; entry?: string; hex: string; lost: true };

export interface Transcript {
  scenario: string;
  radio: 'ftx1' | 'ft3185';
  path: 'read' | 'write';
  opt_ins: string[];
  images: Record<string, ImageDef>;
  host: { call: string; args: Record<string, unknown> };
  events: TranscriptEvent[];
  outcome: {
    status: string;
    reason: string | null;
    image_sha256: string | null;
    details: Record<string, unknown>;
  };
  frames_sha256: { h2r: string; r2h: string };
}

export function readTranscript(name: string): Transcript {
  return readJson<Transcript>('protocol', name);
}

// ---- the radio side: block frames of cat_block_frame.ksy, built here from the images, not by the package -------------

interface BlockRules {
  max_len: number;
  end_limit: number;
}

/** `max_len` and `end_limit` of the block read, from the protocol dictionary (not a copy of the numbers). */
export function blockRules(): BlockRules {
  const spec = JSON.parse(readFileSync(path.join(conformanceDir, '..', 'spec', 'dictionary', 'protocol_ftx1.json'), 'utf-8')) as unknown;
  const found: Partial<BlockRules> = {};
  const walk = (v: unknown): void => {
    if (Array.isArray(v)) v.forEach(walk);
    else if (v && typeof v === 'object') {
      const o = v as Record<string, unknown>;
      if (typeof o['end_limit'] === 'number' && typeof o['max_len'] === 'number') {
        found.end_limit = o['end_limit'];
        found.max_len = o['max_len'];
      }
      Object.values(o).forEach(walk);
    }
  };
  walk(spec);
  if (found.end_limit === undefined || found.max_len === undefined) throw new Error('no end_limit in the dictionary');
  return found as BlockRules;
}

/** Command letters, key in clear, payload bytes `(b + key) mod 256`, BCC, `;`. */
export function keyedFrame(command: string, key: number, payload: Uint8Array): Uint8Array {
  const head = Array.from(new TextEncoder().encode(command));
  const body = Array.from(payload, (b) => (b + key) & 0xff);
  const frame = [...head, key, ...body];
  const bcc = frame.reduce((sum, b) => (sum + b) & 0xff, 0);
  return Uint8Array.from([...frame, bcc, 0x3b]);
}

export function images(t: Transcript): Map<string, Uint8Array> {
  const out = new Map<string, Uint8Array>();
  const get = (name: string): Uint8Array => {
    const have = out.get(name);
    if (have) return have;
    const def = t.images[name];
    if (!def) throw new Error(`no image ${name}`);
    let bytes: Uint8Array;
    if (def.path !== undefined) {
      bytes = readBytes(def.path);
    } else {
      bytes = Uint8Array.from(get(def.from as string));
      for (const patch of def.patches ?? []) bytes.set(hex(patch.hex), patch.offset);
    }
    expectDigest(bytes, def.sha256, name);
    out.set(name, bytes);
    return bytes;
  };
  for (const name of Object.keys(t.images)) get(name);
  return out;
}

function expectDigest(bytes: Uint8Array, want: string, what: string): void {
  if (sha256(bytes) !== want) throw new Error(`image ${what} does not match its digest`);
}

/** The bytes of every event, blocks rebuilt from the named images with the keyed-frame rules. */
export function eventBytes(t: Transcript): Uint8Array[] {
  const imgs = images(t);
  const rules = t.radio === 'ftx1' ? blockRules() : null;
  return t.events.map((e) => {
    if ('event' in e) return new Uint8Array(0);
    if ('block' in e) {
      if (!rules) throw new Error('block events are FTX-1 only');
      const { addr, len, key, frame, data } = e.block;
      let image = imgs.get(data) as Uint8Array;
      if (image.length < rules.end_limit) {
        const padded = new Uint8Array(rules.end_limit).fill(0xff);
        padded.set(image);
        image = padded;
      }
      const header = Uint8Array.of((addr >> 16) & 0xff, (addr >> 8) & 0xff, addr & 0xff, (len >> 8) & 0xff, len & 0xff);
      const payload = new Uint8Array(header.length + rules.max_len);
      payload.set(header);
      payload.set(image.subarray(addr, addr + len), header.length);
      if (frame === 'a0r_answer') return keyedFrame('A0R', key, payload);
      if (frame === 'a0w_request') return keyedFrame('A0W', key, payload);
      throw new Error(`block frame ${frame}`);
    }
    return hex(e.hex);
  });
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

// ---- the replay -------------------------------------------------------------------------------------------------------

export interface Replayed {
  end: DoneAction | FailedAction;
  /** Events the machine did not consume (host frames left unsent are an error; radio frames may stay after a failure). */
  left: number;
  leftHost: number;
  sent: number;
  progress: number;
  /** Every action the machine produced, in order. */
  actions: Action[];
  /** The backups the machine handed over (`save_backup`); each one was answered with `backupSaved()`. */
  backups: SaveBackupAction[];
}

export function replay(machine: MachineLike, t: Transcript): Replayed {
  const bytes = eventBytes(t);
  const evs = t.events;
  let pos = 0;
  let wait: number | null = null;
  let sent = 0;
  let progress = 0;
  const actions: Action[] = [];
  const backups: SaveBackupAction[] = [];
  let pending: Action[] = machine.start();
  actions.push(...pending);
  for (let guard = 0; guard < 100_000; guard++) {
    while (pending.length > 0) {
      const action = pending.shift() as Action;
      switch (action.type) {
        case 'send': {
          const ev = evs[pos];
          if (!ev) throw new Error(`the machine sent a frame after the transcript ended`);
          if (ev.dir !== 'h2r') throw new Error(`event ${pos}: the machine sent but the transcript has a radio frame (${ev.label})`);
          if (!sameBytes(bytes[pos] as Uint8Array, action.frame)) {
            throw new Error(`event ${pos} (${ev.label}): host frame differs`);
          }
          if ('entry' in ev && ev.entry !== undefined && ev.entry !== action.entry) {
            throw new Error(`event ${pos} (${ev.label}): gate entry ${action.entry}, recorded ${ev.entry}`);
          }
          pos += 1;
          sent += 1;
          break;
        }
        case 'wait':
          wait = action.seconds;
          break;
        case 'set_baud':
          break;
        case 'progress':
          progress += 1;
          break;
        case 'save_backup': {
          // nothing but progress may follow a request to store a backup in the same list
          if (pending.some((x) => x.type !== 'progress')) throw new Error('the machine went on after save_backup');
          backups.push(action);
          const more = machine.backupSaved();
          actions.push(...more);
          pending.push(...more);
          break;
        }
        case 'done':
        case 'failed': {
          const rest = evs.slice(pos);
          return {
            end: action,
            left: rest.length,
            leftHost: rest.filter((e) => e.dir === 'h2r').length,
            sent,
            progress,
            actions,
            backups,
          };
        }
      }
    }
    const ev = evs[pos];
    if (ev && ev.dir === 'r2h') {
      pos += 1;
      pending = 'event' in ev ? machine.disconnected() : machine.feed(bytes[pos - 1] as Uint8Array);
      actions.push(...pending);
    } else {
      if (wait === null) throw new Error(`event ${pos}: the machine waits for nothing and sends nothing`);
      const d = wait;
      wait = null;
      pending = machine.tick(d);
      actions.push(...pending);
    }
  }
  throw new Error('the replay does not end');
}

function sameBytes(a: Uint8Array, b: Uint8Array): boolean {
  return a.length === b.length && a.every((x, i) => x === b[i]);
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
  const a = t.host.args;
  if (t.radio === 'ft3185') return new Ft3185Read();
  return new Ftx1Read({
    ...(a['baud'] === 'auto' ? { baud: 'auto' as const } : {}),
    plan: (a['plan'] as 'rt' | 'adms' | 'none' | undefined) ?? 'rt',
    ...(Array.isArray(a['ex_keys']) ? { exKeys: a['ex_keys'] as string[] } : {}),
    optIns: t.opt_ins,
    // a read whose opt-in is not open (the gated transcript) asks for the read all the same: the gate refuses it
    cat: Boolean(a['cat']),
    p105: Boolean(a['p105']),
  });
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
