// Fakes for the tests: a scripted transport with a virtual clock and a scripted machine. Nothing here opens a port.
import type { Transport } from '../../src/driver.js';
import type { Action, MachineLike } from '../../src/types.js';

export type Step = { radio: Uint8Array } | { fail: string };

/** A transport that plays a script of radio bytes and failures; a read with nothing scripted lets the clock run. */
export class FakeTransport implements Transport {
  reachesRadio: boolean;
  readonly written: Uint8Array[] = [];
  readonly bauds: number[] = [];
  closed = 0;
  clock = 0;
  failWrites = false;
  failBaud = false;
  /** A transport's own check of the machine it is asked to run (the real transports refuse a write-path machine). */
  checkMachine?: (machine: MachineLike) => void;
  readonly #steps: Step[];

  constructor(steps: Step[] = [], reachesRadio = false) {
    this.#steps = [...steps];
    this.reachesRadio = reachesRadio;
  }

  async write(bytes: Uint8Array): Promise<void> {
    if (this.failWrites) throw new Error('write failed');
    this.written.push(bytes);
  }

  async read(timeoutSeconds: number): Promise<Uint8Array> {
    const step = this.#steps.shift();
    if (step === undefined) {
      this.clock += timeoutSeconds;
      return new Uint8Array(0);
    }
    if ('fail' in step) throw new Error(step.fail);
    return step.radio;
  }

  async setBaud(baud: number): Promise<void> {
    if (this.failBaud) throw new Error('baud failed');
    this.bauds.push(baud);
  }

  now(): number {
    return this.clock;
  }

  async close(): Promise<void> {
    this.closed += 1;
  }
}

/** A machine that answers each call with the next list of actions of its script and records the calls. */
export class ScriptedMachine implements MachineLike {
  readonly calls: string[] = [];
  readonly #replies: Action[][];
  readonly path: string;

  constructor(replies: Action[][], path = 'read') {
    this.#replies = [...replies];
    this.path = path;
  }

  #next(call: string): Action[] {
    this.calls.push(call);
    return this.#replies.shift() ?? [];
  }

  start(): Action[] {
    return this.#next('start');
  }
  feed(bytes: Uint8Array): Action[] {
    return this.#next(`feed ${Array.from(bytes).join(',')}`);
  }
  tick(seconds: number): Action[] {
    return this.#next(`tick ${seconds}`);
  }
  disconnected(): Action[] {
    return this.#next('disconnected');
  }
  backupSaved(): Action[] {
    return this.#next('backup_saved');
  }
}

export const done = (): Action => ({ type: 'done', status: 'completed', image: null, details: {} });
export const failed = (reason: string): Action => ({
  type: 'failed',
  status: 'aborted',
  reason,
  gate: null,
  message: `aborted: ${reason}`,
  details: {},
});
export const wait = (seconds: number): Action => ({ type: 'wait', seconds });
export const send = (...bytes: number[]): Action => ({ type: 'send', frame: Uint8Array.from(bytes), entry: 'R1' });
