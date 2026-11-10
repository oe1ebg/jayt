// Unit tier: the web radio (Platform.radio over WebSerial) on mock ports: feature detection and its texts, the dialog
// filters (from the spec), choosing ports, the read-only surface, the one-operation-at-a-time rule, error paths, and that
// nothing touches `navigator.serial` when the module is loaded or the radio is created.
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it, vi } from 'vitest';
import { JaytError, linkSettings } from 'jayt';
import type { ProtocolTranscript } from 'jayt';
import type { ReadCapture } from '@jayt/ui';
import { createWebRadio, detectWebSerial, radioUsbFilters, RadioEndError } from '../../src/webRadio.ts';
import type { WebEnvironment } from '../../src/webRadio.ts';
import { MockSerial, MockSerialPort } from '../support/mockSerial.ts';

const here = path.dirname(fileURLToPath(import.meta.url));
const dictionary = (name: string): { link: { transport: { vid: string; pid: string } } } =>
  JSON.parse(readFileSync(path.join(here, '../../../../spec/dictionary', name), 'utf-8')) as never;

const ftx1Port = (): MockSerialPort => new MockSerialPort({ usbVendorId: 0x10c4, usbProductId: 0xea70 });
const envOf = (serial: MockSerial): (() => WebEnvironment) => () => ({ navigator: { serial } });

describe('feature detection', () => {
  it('uses navigator.serial when the browser has it', () => {
    const serial = new MockSerial([]);
    expect(detectWebSerial({ navigator: { serial } })).toEqual({ available: true, serial });
  });

  it('explains file:// (no WebSerial there) and says to serve the tool', () => {
    const s = detectWebSerial({ navigator: {}, location: { protocol: 'file:' }, isSecureContext: true });
    expect(s.available).toBe(false);
    if (!s.available) expect(s.reason).toMatch(/file:\/\/.*https.*localhost/s);
  });

  it('explains an insecure page', () => {
    const s = detectWebSerial({ navigator: {}, location: { protocol: 'http:' }, isSecureContext: false });
    expect(s.available).toBe(false);
    if (!s.available) expect(s.reason).toMatch(/secure context/);
  });

  it('explains a browser without WebSerial (Firefox, Safari) and points to the other tools', () => {
    const s = detectWebSerial({ navigator: {}, location: { protocol: 'https:' }, isSecureContext: true });
    expect(s.available).toBe(false);
    if (!s.available) expect(s.reason).toMatch(/Chromium.*Firefox or Safari.*command-line/s);
    expect(detectWebSerial({})).toMatchObject({ available: false });
  });

  it('is shown as `unavailable` on the radio, and choosing a port then fails with the same text', async () => {
    const radio = createWebRadio(() => ({ navigator: {}, location: { protocol: 'file:' } }));
    expect(radio.unavailable).toMatch(/file:\/\//);
    await expect(radio.choosePort!()).rejects.toThrow(/file:\/\//);
    expect(createWebRadio(envOf(new MockSerial([]))).unavailable).toBeUndefined();
  });
});

describe('the dialog', () => {
  it('filters by the USB ids of both radios, as the protocol dictionaries give them', () => {
    const want = ['protocol_ftx1.json', 'protocol_ft3185.json'].map((n) => {
      const t = dictionary(n).link.transport;
      return { usbVendorId: parseInt(t.vid, 16), usbProductId: parseInt(t.pid, 16) };
    });
    expect(radioUsbFilters()).toEqual(want);
    expect(want).toEqual([
      { usbVendorId: 0x10c4, usbProductId: 0xea70 },
      { usbVendorId: 0x26aa, usbProductId: 0x002d },
    ]);
  });

  it('asks the browser only when told to, lists only what the user chose and describes it by its USB ids', async () => {
    const serial = new MockSerial([ftx1Port()]);
    const radio = createWebRadio(envOf(serial));
    expect(await radio.listPorts()).toEqual([]);
    expect(serial.requests).toEqual([]);
    const chosen = await radio.choosePort!();
    expect(serial.requests).toEqual([{ filters: radioUsbFilters() }]);
    expect(chosen).toMatchObject({ kind: 'usb', vid: 0x10c4, pid: 0xea70 });
    expect(await radio.listPorts()).toEqual([chosen]);
  });

  it('returns null when the user cancels, and lists a port chosen twice once', async () => {
    const port = ftx1Port();
    const serial = new MockSerial([null, port, port]);
    const radio = createWebRadio(envOf(serial));
    expect(await radio.choosePort!()).toBeNull();
    const first = await radio.choosePort!();
    expect(await radio.choosePort!()).toEqual(first);
    expect(await radio.listPorts()).toHaveLength(1);
  });

  it('describes a port without USB ids as unknown, and passes on other errors of the dialog', async () => {
    const radio = createWebRadio(envOf(new MockSerial([new MockSerialPort()])));
    expect(await radio.choosePort!()).toMatchObject({ kind: 'unknown' });
    const broken = { requestPort: () => Promise.reject(new Error('SecurityError')) };
    await expect(createWebRadio(() => ({ navigator: { serial: broken } })).choosePort!()).rejects.toThrow('SecurityError');
  });
});

describe('read only', () => {
  it('has no write member and no machine of the write path behind it', () => {
    const radio = createWebRadio(envOf(new MockSerial([])));
    expect(Object.keys(radio).sort()).toEqual(['choosePort', 'identify', 'listPorts', 'read', 'unavailable']);
    expect(Object.keys(radio).filter((k) => /write|save|send/i.test(k))).toEqual([]);
  });

  it('refuses a port it was not given, the FT-3185 identity read and nothing is opened', async () => {
    const port = new MockSerialPort({ usbVendorId: 0x26aa, usbProductId: 0x002d });
    const radio = createWebRadio(envOf(new MockSerial([port])));
    const chosen = (await radio.choosePort!())!;
    await expect(radio.read({ port: 'elsewhere', radio: 'ftx1' }, () => undefined)).rejects.toThrow(/choose the port first/);
    await expect(radio.identify('elsewhere', 'ftx1')).rejects.toThrow(/choose the port first/);
    await expect(radio.identify(chosen.name, 'ft3185')).rejects.toMatchObject({ kind: 'unsupported' });
    expect(port.opens).toEqual([]);
  });

  it('refuses an opt-in the read path does not know (the core says no before the port is opened)', async () => {
    const port = ftx1Port();
    const radio = createWebRadio(envOf(new MockSerial([port])));
    const chosen = (await radio.choosePort!())!;
    await expect(radio.read({ port: chosen.name, radio: 'ftx1', optIns: ['write_everything'] }, () => undefined)).rejects.toBeInstanceOf(
      JaytError,
    );
    expect(port.opens).toEqual([]);
  });

  it.each(['link_change', 'rt_extra', 'cat_settings,p105', ''])(
    'refuses the opt-in %j of the write path or of no path, by key, before the port is opened (also when a capture is asked for)',
    async (key) => {
      const port = ftx1Port();
      const radio = createWebRadio(envOf(new MockSerial([port])));
      const chosen = (await radio.choosePort!())!;
      const captures: unknown[] = [];
      await expect(
        radio.read({ port: chosen.name, radio: 'ftx1', optIns: [key], capture: true }, () => undefined, (c) => captures.push(c)),
      ).rejects.toBeInstanceOf(JaytError);
      expect(port.opens).toEqual([]);
      expect(captures).toEqual([]);
    },
  );
});

describe('a read on a scripted port', () => {
  it('opens with the link settings of the radio, asserts DTR/RTS when the spec says so, and runs one operation at a time', async () => {
    const port = new MockSerialPort({ usbVendorId: 0x26aa, usbProductId: 0x002d });
    const radio = createWebRadio(envOf(new MockSerial([port])));
    const chosen = (await radio.choosePort!())!;
    const link = linkSettings('ft3185');
    const first = radio.read({ port: chosen.name, radio: 'ft3185' }, () => undefined);
    const firstEnd = first.catch((e: unknown) => e);
    // the FT-3185 waits for the radio; a second operation meanwhile is refused
    await vi.waitFor(() => expect(port.opens.length).toBe(1));
    await expect(radio.read({ port: chosen.name, radio: 'ft3185' }, () => undefined)).rejects.toThrow(/another radio operation/);
    expect(port.opens[0]).toMatchObject({ baudRate: link.default_baud, dataBits: link.data_bits, stopBits: link.stop_bits });
    if (link.assert_dtr_rts) expect(port.signals).toEqual([{ dataTerminalReady: true, requestToSend: true }]);
    // the radio goes away: the machine is told, the sequence ends, the port is released
    port.lose();
    const e = await firstEnd;
    expect(e).toBeInstanceOf(RadioEndError);
    expect((e as RadioEndError).end.status).toBe('aborted');
    expect(port.isOpen).toBe(false);
    expect(port.written).toEqual([]);
  });

  it('reports a port that cannot be opened, and is free for the next try', async () => {
    const port = new MockSerialPort({ usbVendorId: 0x26aa, usbProductId: 0x002d });
    port.failOpen = 'NetworkError: Failed to open serial port.';
    const radio = createWebRadio(envOf(new MockSerial([port])));
    const chosen = (await radio.choosePort!())!;
    await expect(radio.read({ port: chosen.name, radio: 'ft3185' }, () => undefined)).rejects.toMatchObject({
      kind: 'transport',
      message: expect.stringContaining('could not open'),
    });
    port.failOpen = null;
    const again = radio.read({ port: chosen.name, radio: 'ft3185' }, () => undefined).catch((e: unknown) => e);
    await vi.waitFor(() => expect(port.opens.length).toBe(1));
    port.lose();
    expect(await again).toBeInstanceOf(RadioEndError);
  });
});

describe('the recording of a read', () => {
  const ft3185Port = (): MockSerialPort => new MockSerialPort({ usbVendorId: 0x26aa, usbProductId: 0x002d });

  async function endedByLoss(radioKey: 'ft3185' | 'ftx1', extra: object) {
    const port = radioKey === 'ft3185' ? ft3185Port() : ftx1Port();
    const radio = createWebRadio(envOf(new MockSerial([port])));
    const chosen = (await radio.choosePort!())!;
    const captures: ReadCapture[] = [];
    const result = radio.read({ port: chosen.name, radio: radioKey, ...extra }, () => undefined, (c) => captures.push(c)).catch((e: unknown) => e);
    await vi.waitFor(() => expect(port.opens.length).toBe(1));
    port.lose();
    return { error: await result, captures, port };
  }

  it('is handed over as a transcript document when the read ended without an image, before the read rejects', async () => {
    const { error, captures, port } = await endedByLoss('ft3185', { capture: true });
    expect(error).toBeInstanceOf(RadioEndError);
    expect(captures).toHaveLength(1);
    const c = captures[0]!;
    expect(c.kind).toBe('document');
    if (c.kind !== 'document') return;
    expect(c.name).toBe('ft3185-read-capture.json');
    const doc = JSON.parse(c.text) as ProtocolTranscript;
    expect(doc).toMatchObject({ scenario: 'capture', radio: 'ft3185', path: 'read', opt_ins: [] });
    expect(doc.outcome).toMatchObject({ status: 'aborted', reason: 'disconnect', image_sha256: null });
    expect(doc.events.at(-1)).toMatchObject({ dir: 'r2h', event: 'disconnect' });
    expect(doc.events.every((e) => typeof e.t_ms === 'number')).toBe(true);
    expect(port.isOpen).toBe(false);
  });

  it('names the opt-ins and the read arguments the way the command-line tool records them', async () => {
    const { captures } = await endedByLoss('ftx1', { capture: true, optIns: ['p105', 'cat_settings'], exKeys: ['01-01-01'], baud: 38400 });
    const c = captures[0];
    expect(c?.kind).toBe('document');
    if (c?.kind !== 'document') return;
    const doc = JSON.parse(c.text) as ProtocolTranscript;
    expect(doc.opt_ins).toEqual(['cat_settings', 'p105']);
    expect(doc.host.args).toEqual({ baud: 38400, plan: 'rt', ex_keys: ['01-01-01'], cat: true, p105: true });
  });

  it('records nothing unless asked, and nothing is recorded without someone to hand it to', async () => {
    const off = await endedByLoss('ft3185', {});
    expect(off.captures).toEqual([]);
    // capture asked for but no callback: the read behaves as without
    const port = ft3185Port();
    const radio = createWebRadio(envOf(new MockSerial([port])));
    const chosen = (await radio.choosePort!())!;
    const result = radio.read({ port: chosen.name, radio: 'ft3185', capture: true }, () => undefined).catch((e: unknown) => e);
    await vi.waitFor(() => expect(port.opens.length).toBe(1));
    port.lose();
    expect(await result).toBeInstanceOf(RadioEndError);
  });
});
