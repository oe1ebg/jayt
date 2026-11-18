// The part of the transcript replay that runs in Node and in the browser (no `node:` module, no I/O, no hashing): the
// transcript types, the radio side built from the images, and the replay loop. Reading files and hashing are done by the
// caller (replay.ts under Node, browser-corpus.ts in the browser).
import { Ft3185Read, Ftx1Read } from '../../src/index.js';
import type { Action, DoneAction, FailedAction, MachineLike, SaveBackupAction } from '../../src/index.js';
import { hex, sameBytes } from './names.js';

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

// ---- the radio side: block frames of cat_block_frame.ksy, built here from the images, not by the package -------------

export interface BlockRules {
  max_len: number;
  end_limit: number;
}

/** `max_len` and `end_limit` of the block read, from the parsed protocol dictionary (not a copy of the numbers). */
export function blockRulesFrom(spec: unknown): BlockRules {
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

/** An image whose digest the caller still has to compare with `want` (hashing is sync in Node and async in the browser). */
export interface PendingDigest {
  bytes: Uint8Array;
  want: string;
  what: string;
}

/** The images a transcript names, built from files (`read`) and patches; the digests are returned, not checked. */
export function collectImages(
  t: Transcript,
  read: (path: string) => Uint8Array,
): { images: Map<string, Uint8Array>; pending: PendingDigest[] } {
  const out = new Map<string, Uint8Array>();
  const pending: PendingDigest[] = [];
  const get = (name: string): Uint8Array => {
    const have = out.get(name);
    if (have) return have;
    const def = t.images[name];
    if (!def) throw new Error(`no image ${name}`);
    let bytes: Uint8Array;
    if (def.path !== undefined) {
      bytes = read(def.path);
    } else {
      bytes = Uint8Array.from(get(def.from as string));
      for (const patch of def.patches ?? []) bytes.set(hex(patch.hex), patch.offset);
    }
    pending.push({ bytes, want: def.sha256, what: name });
    out.set(name, bytes);
    return bytes;
  };
  for (const name of Object.keys(t.images)) get(name);
  return { images: out, pending };
}

/** The bytes of every event, blocks rebuilt from the named images with the keyed-frame rules. */
export function eventBytesFrom(t: Transcript, imgs: Map<string, Uint8Array>, rules: BlockRules | null): Uint8Array[] {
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

/** Replays `t` through `machine`; `bytes` are the event bytes of `t` (`eventBytesFrom`). */
export function replayBytes(machine: MachineLike, t: Transcript, bytes: Uint8Array[]): Replayed {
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

/** The read machine of the package for the host call a transcript records (never a write machine). */
export function readMachineFor(t: Transcript): MachineLike {
  if (t.host.call === 'write') throw new Error('readMachineFor: a write transcript');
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
