// Node transport on the optional peer dependency `serialport` (>= 12): opens a port by path with the settings of the
// radio's link description and carries bytes; it only drives a machine (see ../driver.ts) and the driver refuses a
// write-path machine on it, since it reaches a radio. Nothing here imports `serialport` until `openNodeSerial` is
// called without a constructor, so the package works without it.
import { JaytError } from '../errors.js';
import type { Transport } from '../driver.js';
import type { LinkSettings, MachineLike } from '../types.js';

/** What of a `serialport` `SerialPort` this transport uses. */
export interface NodeSerialPortLike {
  on(event: 'data', listener: (chunk: Uint8Array) => void): unknown;
  on(event: 'error', listener: (error: Error) => void): unknown;
  on(event: 'close', listener: () => void): unknown;
  open(callback: (error?: Error | null) => void): unknown;
  write(data: Uint8Array, callback: (error?: Error | null) => void): unknown;
  drain(callback: (error?: Error | null) => void): unknown;
  update(options: { baudRate: number }, callback: (error?: Error | null) => void): unknown;
  set(options: { dtr?: boolean; rts?: boolean }, callback: (error?: Error | null) => void): unknown;
  close(callback: (error?: Error | null) => void): unknown;
  readonly isOpen: boolean;
}

export interface NodeSerialPortOptions {
  path: string;
  baudRate: number;
  dataBits: number;
  stopBits: number;
  parity: 'none' | 'even' | 'odd';
  rtscts: boolean;
  xon: boolean;
  xoff: boolean;
  autoOpen: false;
}

export type NodeSerialPortConstructor = new (options: NodeSerialPortOptions) => NodeSerialPortLike;

const EMPTY = new Uint8Array(0);

function now(): number {
  return globalThis.performance.now() / 1000;
}

function promisify(call: (cb: (error?: Error | null) => void) => unknown): Promise<void> {
  return new Promise((resolve, reject) => {
    call((error) => (error ? reject(error) : resolve()));
  });
}

function concat(chunks: Uint8Array[]): Uint8Array {
  if (chunks.length === 1) return chunks[0] as Uint8Array;
  const out = new Uint8Array(chunks.reduce((n, c) => n + c.length, 0));
  let at = 0;
  for (const c of chunks) {
    out.set(c, at);
    at += c.length;
  }
  return out;
}

export class NodeSerialTransport implements Transport {
  readonly reachesRadio = true;

  readonly #port: NodeSerialPortLike;
  readonly #start = now();
  #chunks: Uint8Array[] = [];
  #wake: (() => void) | null = null;
  #failure: JaytError | null = null;
  #closed = false;

  private constructor(port: NodeSerialPortLike) {
    this.#port = port;
    port.on('data', (chunk) => {
      this.#chunks.push(Uint8Array.from(chunk));
      this.#wake?.();
    });
    port.on('error', (error) => {
      this.#failure = new JaytError('transport', `serial I/O: ${error.message}`);
      this.#wake?.();
    });
    port.on('close', () => {
      if (!this.#closed) this.#failure = new JaytError('transport', 'the port is gone');
      this.#wake?.();
    });
  }

  /**
   * Open the port at `path` with the serial settings of `link` (`linkSettings('ftx1')`) at `baud` (default: the link's
   * default, or `machine.openBaud`). `SerialPort` is the class of the `serialport` package; leave it out to import that
   * package (an optional peer dependency) now. Pass the `machine` the port is opened for and a machine of the write path
   * is refused before the port is opened (live writes are not enabled).
   */
  static async open(
    path: string,
    link: LinkSettings,
    baud: number = link.default_baud,
    SerialPort?: NodeSerialPortConstructor,
    machine?: MachineLike,
  ): Promise<NodeSerialTransport> {
    // (this transport's own check; the driver has two more)
    if (machine !== undefined && machine.path !== 'read') {
      throw new JaytError('refused', 'live writes are not enabled: a write-path machine cannot run on a serial port');
    }
    const Port = SerialPort ?? (await importSerialPort());
    const port = new Port({
      path,
      baudRate: baud,
      dataBits: link.data_bits,
      stopBits: link.stop_bits,
      parity: link.parity,
      rtscts: link.flow_control === 'hardware',
      xon: link.flow_control === 'software',
      xoff: link.flow_control === 'software',
      autoOpen: false,
    });
    const transport = new NodeSerialTransport(port);
    try {
      await promisify((cb) => port.open(cb));
      if (link.assert_dtr_rts) await promisify((cb) => port.set({ dtr: true, rts: true }, cb));
    } catch (e) {
      throw new JaytError('transport', `could not open ${path}: ${e instanceof Error ? e.message : String(e)}`);
    }
    return transport;
  }

  /** Refuses a machine of the write path (live writes are not enabled); the driver calls it before it starts the machine. */
  checkMachine(machine: MachineLike): void {
    if (machine.path !== 'read') {
      throw new JaytError('refused', 'live writes are not enabled: a write-path machine cannot run on a serial port');
    }
  }

  async write(bytes: Uint8Array): Promise<void> {
    this.#throwIfGone();
    await promisify((cb) => this.#port.write(bytes, cb));
    await promisify((cb) => this.#port.drain(cb));
  }

  async read(timeoutSeconds: number): Promise<Uint8Array> {
    this.#throwIfGone();
    if (this.#chunks.length === 0) {
      let timer: ReturnType<typeof setTimeout> | undefined;
      await new Promise<void>((resolve) => {
        this.#wake = resolve;
        timer = setTimeout(resolve, Math.max(0, timeoutSeconds) * 1000);
      });
      clearTimeout(timer);
      this.#wake = null;
    }
    this.#throwIfGone();
    if (this.#chunks.length === 0) return EMPTY;
    const bytes = concat(this.#chunks);
    this.#chunks = [];
    return bytes;
  }

  async setBaud(baud: number): Promise<void> {
    this.#throwIfGone();
    await promisify((cb) => this.#port.update({ baudRate: baud }, cb));
  }

  now(): number {
    return now() - this.#start;
  }

  async close(): Promise<void> {
    if (this.#closed) return;
    this.#closed = true;
    if (this.#port.isOpen) {
      try {
        await promisify((cb) => this.#port.close(cb));
      } catch {
        // closing a port that went away is not an error
      }
    }
  }

  #throwIfGone(): void {
    if (this.#closed) throw new JaytError('transport', 'the port is closed');
    // a failure that came after the last bytes still lets those bytes be read first
    if (this.#failure && this.#chunks.length === 0) throw this.#failure;
  }
}

async function importSerialPort(): Promise<NodeSerialPortConstructor> {
  const name = 'serialport';
  try {
    const mod = (await import(/* @vite-ignore */ /* webpackIgnore: true */ name)) as {
      SerialPort?: NodeSerialPortConstructor;
    };
    if (!mod.SerialPort) throw new Error('the module has no SerialPort export');
    return mod.SerialPort;
  } catch (e) {
    throw new JaytError(
      'transport',
      `the optional peer dependency "serialport" (>= 12) is needed for the Node transport: ${
        e instanceof Error ? e.message : String(e)
      }`,
    );
  }
}
