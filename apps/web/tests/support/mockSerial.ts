// A WebSerial `SerialPort` made of streams, with no hardware behind it: `readable` / `writable` streams, `getInfo`, `open`,
// `close`, `setSignals`, like the browser's. Two flavours: a scripted port (the test pushes radio bytes) and a transcript
// port (a conformance transcript played as the radio: radio events are released once every host event before them has been
// written; a disconnect event errors the streams). Nothing here opens a real port.
import type { BrowserSerial, BrowserSerialPort } from '../../src/webRadio.ts';

export interface OpenCall {
  baudRate: number;
  dataBits?: number | undefined;
  stopBits?: number | undefined;
  parity?: string | undefined;
  flowControl?: string | undefined;
}

export class MockSerialPort implements BrowserSerialPort {
  readable: ReadableStream<Uint8Array> | null = null;
  writable: WritableStream<Uint8Array> | null = null;
  readonly opens: OpenCall[] = [];
  readonly signals: { dataTerminalReady?: boolean; requestToSend?: boolean }[] = [];
  readonly written: Uint8Array[] = [];
  closes = 0;
  failOpen: string | null = null;
  #controller: ReadableStreamDefaultController<Uint8Array> | null = null;
  #open = false;
  /** Called after each host write (a transcript port releases radio events here). */
  onWrite: () => void = () => undefined;
  /** Called when a stream opens. */
  onOpen: () => void = () => undefined;
  /** Set by a transcript port: writes fail from then on. */
  gone = false;

  constructor(readonly ids: { usbVendorId?: number; usbProductId?: number } = {}) {}

  getInfo(): { usbVendorId?: number; usbProductId?: number } {
    return this.ids;
  }

  get isOpen(): boolean {
    return this.#open;
  }

  async open(options: OpenCall): Promise<void> {
    if (this.failOpen !== null) throw new Error(this.failOpen);
    if (this.#open) throw new Error('InvalidStateError: the port is already open');
    this.opens.push(options);
    this.#open = true;
    this.readable = new ReadableStream<Uint8Array>({
      start: (c) => {
        this.#controller = c;
      },
    });
    this.writable = new WritableStream<Uint8Array>({
      write: (chunk) => {
        if (this.gone) throw new Error('NetworkError: the device has been lost');
        this.written.push(Uint8Array.from(chunk));
        this.onWrite();
      },
    });
    this.onOpen();
  }

  async setSignals(signals: { dataTerminalReady?: boolean; requestToSend?: boolean }): Promise<void> {
    this.signals.push(signals);
  }

  /** The radio sends bytes. */
  push(bytes: Uint8Array): void {
    this.#controller?.enqueue(bytes);
  }

  /** The radio goes away: pending and later reads fail (after the bytes already queued). */
  lose(): void {
    this.gone = true;
    this.#controller?.error(new Error('NetworkError: the device has been lost'));
  }

  async close(): Promise<void> {
    if (!this.#open) return;
    if (this.readable?.locked || this.writable?.locked) throw new Error('InvalidStateError: the streams are locked');
    this.#open = false;
    this.closes += 1;
    this.readable = null;
    this.writable = null;
    this.#controller = null;
  }
}

/** A `navigator.serial` whose dialog hands out the given ports, in order; `null` is the user pressing cancel. */
export class MockSerial implements BrowserSerial {
  readonly requests: { filters?: { usbVendorId?: number; usbProductId?: number }[] | undefined }[] = [];
  readonly #queue: (MockSerialPort | null)[];

  constructor(ports: (MockSerialPort | null)[]) {
    this.#queue = [...ports];
  }

  async requestPort(options?: { filters?: { usbVendorId?: number; usbProductId?: number }[] }): Promise<BrowserSerialPort> {
    this.requests.push({ filters: options?.filters });
    const next = this.#queue.shift();
    if (next === undefined || next === null) {
      const e = new Error('No port selected by the user.');
      e.name = 'NotFoundError';
      throw e;
    }
    return next;
  }
}
