import { EventEmitter } from 'node:events';
import { describe, expect, it } from 'vitest';
import { Ft3185Write, Ftx1Read, Ftx1Write, linkSettings, runMachine } from '../../src/index.js';
import type { MachineLike } from '../../src/index.js';
import { NodeSerialTransport } from '../../src/transport/node-serial.js';
import type { NodeSerialPortLike, NodeSerialPortOptions } from '../../src/transport/node-serial.js';
import { done, ScriptedMachine, send, wait } from '../support/fakes.js';

type Cb = (error?: Error | null) => void;

/** A fake of the `serialport` class: an EventEmitter that records what it is asked to do. */
class FakeSerialPort extends EventEmitter implements NodeSerialPortLike {
  static last: FakeSerialPort | null = null;
  static failOpen = false;
  isOpen = false;
  readonly written: number[][] = [];
  readonly updates: number[] = [];
  readonly signals: { dtr?: boolean; rts?: boolean }[] = [];
  closes = 0;

  constructor(readonly options: NodeSerialPortOptions) {
    super();
    FakeSerialPort.last = this;
  }
  override on(event: string, listener: (...args: never[]) => void): this {
    return super.on(event, listener as (...args: unknown[]) => void);
  }
  open(cb: Cb): void {
    if (FakeSerialPort.failOpen) return cb(new Error('no such port'));
    this.isOpen = true;
    cb(null);
  }
  write(data: Uint8Array, cb: Cb): void {
    this.written.push(Array.from(data));
    cb(null);
  }
  drain(cb: Cb): void {
    cb(null);
  }
  update(o: { baudRate: number }, cb: Cb): void {
    this.updates.push(o.baudRate);
    cb(null);
  }
  set(o: { dtr?: boolean; rts?: boolean }, cb: Cb): void {
    this.signals.push(o);
    cb(null);
  }
  close(cb: Cb): void {
    this.closes += 1;
    this.isOpen = false;
    cb(null);
  }
}

const open = (radio: 'ftx1' | 'ft3185', baud?: number) =>
  NodeSerialTransport.open('/dev/ttyFAKE0', linkSettings(radio), baud, FakeSerialPort);

describe('NodeSerialTransport', () => {
  it('opens with the settings of the radio and sets DTR and RTS when the spec says so', async () => {
    FakeSerialPort.failOpen = false;
    const t = await open('ft3185');
    expect(FakeSerialPort.last?.options).toEqual({
      path: '/dev/ttyFAKE0',
      baudRate: 115200,
      dataBits: 8,
      stopBits: 2,
      parity: 'none',
      rtscts: false,
      xon: false,
      xoff: false,
      autoOpen: false,
    });
    expect(FakeSerialPort.last?.signals).toEqual([{ dtr: true, rts: true }]);
    expect(t.reachesRadio).toBe(true);
    await t.close();
    const t2 = await open('ftx1', 9600);
    expect(FakeSerialPort.last?.options.baudRate).toBe(9600);
    expect(FakeSerialPort.last?.signals).toEqual([]);
    await t2.close();
  });

  it('reports a port that does not open', async () => {
    FakeSerialPort.failOpen = true;
    await expect(open('ftx1')).rejects.toMatchObject({ kind: 'transport', message: expect.stringContaining('no such port') });
    FakeSerialPort.failOpen = false;
  });

  it('without the optional peer the error says what to install', async () => {
    await expect(NodeSerialTransport.open('/dev/ttyFAKE0', linkSettings('ftx1'))).rejects.toThrow(/serialport/);
  });

  it('writes, reads with a timeout, joins chunks and changes the rate', async () => {
    const t = await open('ftx1');
    const port = FakeSerialPort.last as FakeSerialPort;
    await t.write(Uint8Array.of(1, 2));
    expect(port.written).toEqual([[1, 2]]);
    expect(await t.read(0.01)).toEqual(new Uint8Array(0));
    port.emit('data', Buffer.from([5]));
    port.emit('data', Buffer.from([6, 7]));
    expect(Array.from(await t.read(1))).toEqual([5, 6, 7]);
    // data that arrives while a read waits wakes it
    const waiting = t.read(5);
    port.emit('data', Buffer.from([9]));
    expect(Array.from(await waiting)).toEqual([9]);
    await t.setBaud(9600);
    expect(port.updates).toEqual([9600]);
    expect(t.now()).toBeGreaterThanOrEqual(0);
    await t.close();
    await t.close();
    expect(port.closes).toBe(1);
    await expect(t.read(0.01)).rejects.toThrow(/closed/);
  });

  it('an unplugged port or an error ends the reads, after the bytes that came before', async () => {
    const t = await open('ftx1');
    const port = FakeSerialPort.last as FakeSerialPort;
    port.emit('data', Buffer.from([1]));
    port.emit('close');
    expect(Array.from(await t.read(1))).toEqual([1]);
    await expect(t.read(1)).rejects.toThrow(/gone/);
    await expect(t.write(Uint8Array.of(1))).rejects.toThrow(/gone/);

    const t2 = await open('ftx1');
    const port2 = FakeSerialPort.last as FakeSerialPort;
    const pending = t2.read(5);
    port2.emit('error', new Error('EIO'));
    await expect(pending).rejects.toThrow(/EIO/);
  });

  it('only drives a machine, and refuses a write-path machine', async () => {
    const t = await open('ftx1');
    const port = FakeSerialPort.last as FakeSerialPort;
    const end = await runMachine(new ScriptedMachine([[send(0x49, 0x44, 0x3b), wait(0.01)], [done()]]), t);
    expect(end.type).toBe('done');
    expect(port.written).toEqual([[0x49, 0x44, 0x3b]]);

    const t2 = await open('ftx1');
    const port2 = FakeSerialPort.last as FakeSerialPort;
    await expect(runMachine(new ScriptedMachine([[send(1)]], 'write'), t2)).rejects.toThrow(/live writes are not enabled/);
    expect(port2.written).toEqual([]);
  });
});

describe('NodeSerialTransport and the write machines', () => {
  /** A `serialport` class that fails the test if it is even constructed. */
  class TrapSerialPort {
    constructor() {
      throw new Error('a write-path machine got as far as a serial port object');
    }
  }

  const writeMachines = (): MachineLike[] => [
    new Ftx1Write({ target: new Uint8Array(129011), live: true, backupDirGiven: true }),
    new Ftx1Write({ target: new Uint8Array(129011) }),
    new Ft3185Write({ target: new Uint8Array(6356), live: true, backup: new Uint8Array(6356) }),
  ];

  it.each([0, 1, 2])('open() refuses the real write machine %i before the port object exists', async (i) => {
    await expect(
      NodeSerialTransport.open(
        '/dev/ttyFAKE0',
        linkSettings('ftx1'),
        undefined,
        TrapSerialPort as unknown as typeof FakeSerialPort,
        writeMachines()[i],
      ),
    ).rejects.toMatchObject({ kind: 'refused' });
  });

  it('open() with a read machine opens the port as before', async () => {
    FakeSerialPort.failOpen = false;
    const t = await NodeSerialTransport.open(
      '/dev/ttyFAKE0',
      linkSettings('ftx1'),
      undefined,
      FakeSerialPort,
      new Ftx1Read({ plan: 'none' }),
    );
    expect(FakeSerialPort.last?.isOpen).toBe(true);
    await t.close();
  });

  it.each([0, 1, 2])('the transport itself refuses the real write machine %i, and so does the driver, before a byte is written', async (i) => {
    FakeSerialPort.failOpen = false;
    const t = await open('ftx1');
    const port = FakeSerialPort.last as FakeSerialPort;
    expect(() => t.checkMachine(writeMachines()[i] as MachineLike)).toThrow(/live writes are not enabled/);
    expect(() => t.checkMachine(new Ftx1Read())).not.toThrow();
    await expect(runMachine(writeMachines()[i] as MachineLike, t)).rejects.toMatchObject({ kind: 'refused' });
    expect(port.written).toEqual([]);
    expect(port.updates).toEqual([]);
    expect(port.closes).toBe(1);
  });

  it('the check of the transport alone is enough: with the driver check out of the way the transport still refuses', async () => {
    const t = await open('ftx1');
    const port = FakeSerialPort.last as FakeSerialPort;
    Object.defineProperty(t, 'reachesRadio', { value: false });
    await expect(runMachine(writeMachines()[0] as MachineLike, t)).rejects.toMatchObject({ kind: 'refused' });
    expect(port.written).toEqual([]);
  });
});
