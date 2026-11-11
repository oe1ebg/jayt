import { describe, expect, it } from 'vitest';
import {
  Ft3185Read,
  Ft3185Write,
  Ftx1Read,
  Ftx1Write,
  JaytError,
  linkSettings,
  runMachine,
} from '../../src/index.js';
import type { MachineLike } from '../../src/index.js';
import { requestPort, WebSerialTransport } from '../../src/transport/webserial.js';
import type { WebSerialPortLike } from '../../src/transport/webserial.js';
import { done, ScriptedMachine, send, wait } from '../support/fakes.js';

/** A WebSerial port made of two TransformStreams: `push` puts bytes on the readable side, `sent` collects the writes. */
class FakePort implements WebSerialPortLike {
  readable: ReadableStream<Uint8Array> | null = null;
  writable: WritableStream<Uint8Array> | null = null;
  readonly opened: Parameters<WebSerialPortLike['open']>[0][] = [];
  readonly sent: number[][] = [];
  signals: { dataTerminalReady?: boolean; requestToSend?: boolean }[] = [];
  closes = 0;
  failOpen = false;
  #push: ((b: Uint8Array) => void) | null = null;
  #end: (() => void) | null = null;

  async open(options: Parameters<WebSerialPortLike['open']>[0]): Promise<void> {
    if (this.failOpen) throw new Error('busy');
    this.opened.push(options);
    this.readable = new ReadableStream<Uint8Array>({
      start: (c) => {
        this.#push = (b) => c.enqueue(b);
        this.#end = () => c.close();
      },
    });
    this.writable = new WritableStream<Uint8Array>({
      write: (chunk) => {
        this.sent.push(Array.from(chunk));
      },
    });
  }

  async close(): Promise<void> {
    this.closes += 1;
  }

  async setSignals(s: { dataTerminalReady?: boolean; requestToSend?: boolean }): Promise<void> {
    this.signals.push(s);
  }

  push(bytes: number[]): void {
    this.#push?.(Uint8Array.from(bytes));
  }

  hangUp(): void {
    this.#end?.();
  }
}

describe('WebSerialTransport', () => {
  it('opens with the settings of the radio, and sets DTR and RTS when the spec says so', async () => {
    const port = new FakePort();
    const t = await WebSerialTransport.open(port, linkSettings('ft3185'));
    expect(port.opened).toEqual([
      { baudRate: 115200, dataBits: 8, stopBits: 2, parity: 'none', flowControl: 'none' },
    ]);
    expect(port.signals).toEqual([{ dataTerminalReady: true, requestToSend: true }]);
    expect(t.reachesRadio).toBe(true);
    await t.close();

    const other = new FakePort();
    const t2 = await WebSerialTransport.open(other, linkSettings('ftx1'), 9600);
    expect(other.opened[0]?.baudRate).toBe(9600);
    expect(other.signals).toEqual([]);
    await t2.close();
  });

  it('refuses software flow control and reports an open that fails', async () => {
    await expect(
      WebSerialTransport.open(new FakePort(), { ...linkSettings('ftx1'), flow_control: 'software' }),
    ).rejects.toThrow(/software flow control/);
    const busy = new FakePort();
    busy.failOpen = true;
    await expect(WebSerialTransport.open(busy, linkSettings('ftx1'))).rejects.toMatchObject({
      kind: 'transport',
      message: expect.stringContaining('busy'),
    });
  });

  it('writes, reads, and a read that times out loses nothing that arrives later', async () => {
    const port = new FakePort();
    const t = await WebSerialTransport.open(port, linkSettings('ftx1'));
    await t.write(Uint8Array.of(1, 2, 3));
    expect(port.sent).toEqual([[1, 2, 3]]);
    expect(await t.read(0.01)).toEqual(new Uint8Array(0));
    port.push([7, 8]);
    expect(Array.from(await t.read(1))).toEqual([7, 8]);
    expect(t.now()).toBeGreaterThanOrEqual(0);
    await t.close();
  });

  it('a hang-up is an error of the read, a closed transport refuses calls, closing twice is harmless', async () => {
    const port = new FakePort();
    const t = await WebSerialTransport.open(port, linkSettings('ftx1'));
    port.hangUp();
    await expect(t.read(1)).rejects.toThrow(/gone/);
    await t.close();
    await t.close();
    expect(port.closes).toBe(1);
    await expect(t.read(0.01)).rejects.toBeInstanceOf(JaytError);
    await expect(t.write(Uint8Array.of(1))).rejects.toBeInstanceOf(JaytError);
  });

  it('a rate change closes and reopens the port at the new rate', async () => {
    const port = new FakePort();
    const t = await WebSerialTransport.open(port, linkSettings('ftx1'));
    await t.setBaud(9600);
    expect(port.opened.map((o) => o.baudRate)).toEqual([38400, 9600]);
    expect(port.closes).toBe(1);
    await t.write(Uint8Array.of(5));
    expect(port.sent).toEqual([[5]]);
    await t.close();
  });

  it('only drives a machine: the bytes written are the frames of send actions', async () => {
    const port = new FakePort();
    const t = await WebSerialTransport.open(port, linkSettings('ftx1'));
    const machine = new ScriptedMachine([[send(0x49, 0x44, 0x3b), wait(0.01)], [done()]]);
    const end = await runMachine(machine, t);
    expect(end.type).toBe('done');
    expect(port.sent).toEqual([[0x49, 0x44, 0x3b]]);
  });

  it('refuses a write-path machine before a byte is written', async () => {
    const port = new FakePort();
    const t = await WebSerialTransport.open(port, linkSettings('ftx1'));
    await expect(runMachine(new ScriptedMachine([[send(1)]], 'write'), t)).rejects.toThrow(/live writes are not enabled/);
    expect(port.sent).toEqual([]);
  });
});

describe('requestPort', () => {
  it('needs navigator.serial', async () => {
    await expect(requestPort()).rejects.toThrow(/WebSerial/);
    const port = new FakePort();
    let asked: unknown;
    Object.defineProperty(globalThis, 'navigator', {
      configurable: true,
      value: { serial: { requestPort: async (o: unknown) => ((asked = o), port) } },
    });
    try {
      expect(await requestPort([{ usbVendorId: 0x10c4 }])).toBe(port);
      expect(asked).toEqual({ filters: [{ usbVendorId: 0x10c4 }] });
    } finally {
      Reflect.deleteProperty(globalThis, 'navigator');
    }
  });
});

describe('WebSerialTransport and the write machines', () => {
  /** A port that fails the test if anything touches it. */
  const trapPort = (): WebSerialPortLike & { touched: string[] } => {
    const touched: string[] = [];
    const trap = (what: string) => () => {
      touched.push(what);
      throw new Error(`a write-path machine reached the port: ${what}`);
    };
    return {
      touched,
      get readable(): never {
        return trap('readable')();
      },
      get writable(): never {
        return trap('writable')();
      },
      open: trap('open'),
      close: async () => {
        touched.push('close');
      },
    } as never;
  };

  const writeMachines = (): MachineLike[] => [
    new Ftx1Write({ target: new Uint8Array(129011), live: true, backupDirGiven: true }),
    new Ftx1Write({ target: new Uint8Array(129011) }),
    new Ft3185Write({ target: new Uint8Array(6356), live: true, backup: new Uint8Array(6356) }),
  ];

  it.each([0, 1, 2])('open() refuses the real write machine %i before the port is opened', async (i) => {
    const port = trapPort();
    await expect(
      WebSerialTransport.open(port, linkSettings('ftx1'), undefined, writeMachines()[i]),
    ).rejects.toMatchObject({ kind: 'refused' });
    expect(port.touched).toEqual([]);
  });

  it('open() with a read machine opens the port as before', async () => {
    const port = new FakePort();
    const t = await WebSerialTransport.open(port, linkSettings('ft3185'), undefined, new Ft3185Read());
    expect(port.opened.length).toBe(1);
    await t.close();
  });

  it.each([0, 1, 2])('the transport itself refuses the real write machine %i, and so does the driver, before a byte is written', async (i) => {
    const port = new FakePort();
    const t = await WebSerialTransport.open(port, linkSettings('ftx1'));
    expect(() => t.checkMachine(writeMachines()[i] as MachineLike)).toThrow(/live writes are not enabled/);
    expect(() => t.checkMachine(new Ftx1Read())).not.toThrow();
    await expect(runMachine(writeMachines()[i] as MachineLike, t)).rejects.toMatchObject({ kind: 'refused' });
    expect(port.sent).toEqual([]);
  });

  it('the check of the transport alone is enough: with the driver check out of the way the transport still refuses', async () => {
    const port = new FakePort();
    const t = await WebSerialTransport.open(port, linkSettings('ftx1'));
    Object.defineProperty(t, 'reachesRadio', { value: false });
    await expect(runMachine(writeMachines()[0] as MachineLike, t)).rejects.toMatchObject({ kind: 'refused' });
    expect(port.sent).toEqual([]);
  });
});
