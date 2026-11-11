// The driver: runs a sans-IO machine over a transport, as crates/jayt-serial's driver does for the CLI (ADR 0004).
//
//  1. `start` the machine and work through the actions it returns, in order.
//     send: write the frame (it already passed the machine's gate; the driver writes nothing else);
//     wait: from now on wait up to this long for input (the last wait of a list is in force);
//     set_baud: change the rate before anything else is sent;
//     save_backup: only a write machine asks for one, and a write machine runs on a simulated transport only: here it is an
//     error (nothing is sent). A simulated transport that runs a write machine handles the backup in its own driver;
//     progress: hand it to the callback; done / failed: the sequence ended, close the transport and return.
//  2. Then read from the transport until the wait in force runs out. Bytes that arrive are fed to the machine; every
//     call into the machine returns the wait that is in force afterwards. When the wait ran out the machine is told
//     how long it was (`tick`).
//  3. A transport error (a read, a write or a rate change) means the radio has gone: the machine is told
//     (`disconnected`), which ends the sequence.
import { JaytError, toJaytError } from './errors.js';
import type { Action, DoneAction, FailedAction, MachineLike, ProgressAction, SendAction } from './types.js';

/** Bytes in and out of a port, with a monotonic clock. The driver is the only caller of `write`. */
export interface Transport {
  /**
   * Whether bytes written here reach a real radio. Only a simulated transport may say no; the driver refuses to run
   * a write-path machine on any transport that says yes (AGENTS.md "Radio safety").
   */
  readonly reachesRadio: boolean;
  /**
   * A transport that reaches a radio refuses a machine of the write path here, on its own account and before the driver
   * starts the machine (the driver's check by `reachesRadio` is a second, separate one). Throws a `refused` error.
   * Simulated transports may leave it out.
   */
  checkMachine?(machine: MachineLike): void;
  /** Write all of `bytes` (and flush them to the device). */
  write(bytes: Uint8Array): Promise<void>;
  /** Wait up to `timeoutSeconds` for bytes; an empty array means nothing arrived in time. */
  read(timeoutSeconds: number): Promise<Uint8Array>;
  /** Change the serial rate; the other settings stay. */
  setBaud(baud: number): Promise<void>;
  /** Seconds since the transport was opened; monotonic. A fake runs a virtual clock. */
  now(): number;
  /** Release the port. Calling it twice is harmless. */
  close(): Promise<void>;
}

export interface RunOptions {
  /** Called for every `progress` action. */
  onProgress?: (progress: ProgressAction) => void;
  /** Called for every frame written, with the gate entry that admitted it. */
  onSent?: (sent: SendAction) => void;
  /** Called with every chunk of bytes that arrived. */
  onReceived?: (bytes: Uint8Array) => void;
  /** The most calls into the machine one run may make (default 1,000,000). */
  maxSteps?: number;
}

/** How a sequence ended. */
export type End = DoneAction | FailedAction;

/** The default for `maxSteps`: a full image read needs a few hundred. */
export const MAX_STEPS = 1_000_000;

/**
 * Run `machine` over `transport` to its end and close the transport. A machine of the write path is refused on a
 * transport that reaches a radio, before anything is started or sent.
 */
export async function runMachine(machine: MachineLike, transport: Transport, options: RunOptions = {}): Promise<End> {
  if (machine.path !== 'read' && transport.reachesRadio) {
    await transport.close();
    throw new JaytError('refused', 'live writes are not enabled: a write-path machine cannot run on a real port');
  }
  try {
    transport.checkMachine?.(machine);
  } catch (e) {
    await transport.close();
    throw e;
  }
  try {
    return await run(machine, transport, options);
  } finally {
    await transport.close();
  }
}

async function run(machine: MachineLike, transport: Transport, options: RunOptions): Promise<End> {
  const maxSteps = options.maxSteps ?? MAX_STEPS;
  let queue: Action[] = machine.start();
  let deadline: number | null = null;
  let since = transport.now();
  let steps = 0;

  const gone = (): void => {
    queue = machine.disconnected();
    deadline = null;
  };

  for (;;) {
    while (queue.length > 0) {
      const action = queue.shift() as Action;
      switch (action.type) {
        case 'send':
          try {
            await transport.write(action.frame);
            options.onSent?.(action);
          } catch {
            gone();
          }
          break;
        case 'wait':
          since = transport.now();
          deadline = since + action.seconds;
          break;
        case 'set_baud':
          try {
            await transport.setBaud(action.baud);
          } catch {
            gone();
          }
          break;
        case 'save_backup':
          throw new JaytError('driver', 'the read path stores no backup');
        case 'progress':
          options.onProgress?.(action);
          break;
        case 'done':
        case 'failed':
          return action;
      }
    }
    steps += 1;
    if (steps > maxSteps) {
      throw new JaytError('driver', `the protocol machine did not end within ${maxSteps} steps`);
    }
    const limit: number | null = deadline;
    if (limit === null) {
      throw new JaytError('driver', 'the protocol machine stalled: no action, no wait');
    }
    deadline = null;
    const now = transport.now();
    if (now >= limit) {
      queue.push(...machine.tick(Math.max(0, now - since)));
      continue;
    }
    let bytes: Uint8Array;
    try {
      bytes = await transport.read(limit - now);
    } catch {
      gone();
      continue;
    }
    if (bytes.length === 0) {
      deadline = limit;
    } else {
      options.onReceived?.(bytes);
      queue.push(...machine.feed(bytes));
    }
  }
}

/** Make a transport failure a [[JaytError]] of kind `transport`. */
export function transportError(cause: unknown, what: string): JaytError {
  const e = toJaytError(cause);
  return e.kind === 'internal' ? new JaytError('transport', `${what}: ${e.message}`) : e;
}
