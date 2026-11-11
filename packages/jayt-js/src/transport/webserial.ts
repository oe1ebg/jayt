// WebSerial transport (browsers): opens a port the user picked (`navigator.serial.requestPort()`) with the settings of
// the radio's link description and carries bytes; it only drives a machine (see ../driver.ts). It writes nothing the driver
// did not take from a `send` action, and the driver refuses a write-path machine on it, since it reaches a radio.
//
// The browser types are described structurally here, so that the package needs no DOM typings.
import { JaytError } from '../errors.js';
import type { Transport } from '../driver.js';
import type { LinkSettings, MachineLike } from '../types.js';

/** What of a WebSerial `SerialPort` this transport uses. */
export interface WebSerialPortLike {
  readonly readable: ReadableStream<Uint8Array> | null;
  readonly writable: WritableStream<Uint8Array> | null;
  open(options: {
    baudRate: number;
    dataBits?: number;
    stopBits?: number;
    parity?: 'none' | 'even' | 'odd';
    flowControl?: 'none' | 'hardware';
    bufferSize?: number;
  }): Promise<void>;
  close(): Promise<void>;
  setSignals?(signals: { dataTerminalReady?: boolean; requestToSend?: boolean }): Promise<void>;
}

const EMPTY = new Uint8Array(0);

function now(): number {
  return globalThis.performance.now() / 1000;
}

export class WebSerialTransport implements Transport {
  readonly reachesRadio = true;

  readonly #port: WebSerialPortLike;
  readonly #link: LinkSettings;
  readonly #start = now();
  #reader: ReadableStreamDefaultReader<Uint8Array> | null = null;
  #writer: WritableStreamDefaultWriter<Uint8Array> | null = null;
  #pending: Promise<ReadableStreamReadResult<Uint8Array>> | null = null;
  #closed = false;

  private constructor(port: WebSerialPortLike, link: LinkSettings) {
    this.#port = port;
    this.#link = link;
  }

  /**
   * Open `port` with the serial settings of `link` (`linkSettings('ftx1')`) at `baud` (default: the link's default,
   * or `machine.openBaud`). Pass the `machine` the port is opened for and a machine of the write path is refused before the
   * port is opened (live writes are not enabled).
   */
  static async open(
    port: WebSerialPortLike,
    link: LinkSettings,
    baud: number = link.default_baud,
    machine?: MachineLike,
  ): Promise<WebSerialTransport> {
    // (this transport's own check; the driver has two more)
    if (machine !== undefined && machine.path !== 'read') {
      throw new JaytError('refused', 'live writes are not enabled: a write-path machine cannot run on a serial port');
    }
    if (link.flow_control === 'software') {
      throw new JaytError('transport', 'WebSerial cannot do software flow control, which this radio asks for');
    }
    const transport = new WebSerialTransport(port, link);
    await transport.#open(baud);
    return transport;
  }

  async #open(baud: number): Promise<void> {
    const link = this.#link;
    try {
      await this.#port.open({
        baudRate: baud,
        dataBits: link.data_bits,
        stopBits: link.stop_bits,
        parity: link.parity,
        flowControl: link.flow_control === 'hardware' ? 'hardware' : 'none',
      });
      if (!this.#port.readable || !this.#port.writable) {
        throw new Error('the port has no streams after open');
      }
      this.#reader = this.#port.readable.getReader();
      this.#writer = this.#port.writable.getWriter();
      if (link.assert_dtr_rts && this.#port.setSignals) {
        await this.#port.setSignals({ dataTerminalReady: true, requestToSend: true });
      }
    } catch (e) {
      throw new JaytError('transport', `could not open the port: ${e instanceof Error ? e.message : String(e)}`);
    }
  }

  /** Refuses a machine of the write path (live writes are not enabled); the driver calls it before it starts the machine. */
  checkMachine(machine: MachineLike): void {
    if (machine.path !== 'read') {
      throw new JaytError('refused', 'live writes are not enabled: a write-path machine cannot run on a serial port');
    }
  }

  async write(bytes: Uint8Array): Promise<void> {
    if (this.#closed || !this.#writer) throw new JaytError('transport', 'the port is closed');
    await this.#writer.write(bytes);
  }

  async read(timeoutSeconds: number): Promise<Uint8Array> {
    if (this.#closed || !this.#reader) throw new JaytError('transport', 'the port is closed');
    // one read stays pending across calls, so bytes that arrive after a timeout are not lost
    this.#pending ??= this.#reader.read();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const timeout = new Promise<'timeout'>((resolve) => {
      timer = setTimeout(() => resolve('timeout'), Math.max(0, timeoutSeconds) * 1000);
    });
    try {
      const got = await Promise.race([this.#pending, timeout]);
      if (got === 'timeout') return EMPTY;
      this.#pending = null;
      if (got.done) throw new JaytError('transport', 'the port is gone');
      return got.value;
    } catch (e) {
      this.#pending = null;
      throw e;
    } finally {
      clearTimeout(timer);
    }
  }

  async setBaud(baud: number): Promise<void> {
    // WebSerial has no rate change on an open port: close and open again with the same settings
    await this.#release();
    await this.#open(baud);
  }

  now(): number {
    return now() - this.#start;
  }

  async close(): Promise<void> {
    if (this.#closed) return;
    this.#closed = true;
    await this.#release();
  }

  async #release(): Promise<void> {
    const reader = this.#reader;
    const writer = this.#writer;
    this.#reader = null;
    this.#writer = null;
    this.#pending = null;
    try {
      await reader?.cancel();
    } catch {
      // the stream is gone already
    }
    reader?.releaseLock();
    try {
      await writer?.close();
    } catch {
      // the stream is gone already
    }
    writer?.releaseLock();
    try {
      await this.#port.close();
    } catch {
      // closing a port that went away is not an error
    }
  }
}

/** `navigator.serial.requestPort()` (a user gesture is needed); only here so callers need no DOM typings. */
export async function requestPort(
  filters: { usbVendorId?: number; usbProductId?: number }[] = [],
): Promise<WebSerialPortLike> {
  const serial = (globalThis as { navigator?: { serial?: { requestPort(o: unknown): Promise<WebSerialPortLike> } } })
    .navigator?.serial;
  if (!serial) throw new JaytError('transport', 'this browser has no WebSerial (navigator.serial)');
  return serial.requestPort({ filters });
}
