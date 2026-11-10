// Integration tier: every read-path transcript of conformance/protocol played as the radio behind a mock WebSerial port,
// driven through the web Platform (`createWebRadio`): the images, progress counts, endings and the frames written to the
// port must be the ones the transcript records. The virtual clock stands in for the wait: when the radio has nothing to say,
// the timers run on until the machine gives up or goes on. No hardware, no browser.
import { readdirSync } from 'node:fs';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { conformanceDir, sha256 } from '../../../../packages/jayt-js/tests/support/conformance.ts';
import { eventBytes, readTranscript } from '../../../../packages/jayt-js/tests/support/replay.ts';
import type { Transcript } from '../../../../packages/jayt-js/tests/support/replay.ts';
import { createWebRadio, RadioEndError } from '../../src/webRadio.ts';
import type { ReadCapture, ReadRequest } from '@jayt/ui';
import type { ProtocolTranscript } from 'jayt';
import { MockSerial, MockSerialPort } from '../support/mockSerial.ts';

const names = readdirSync(path.join(conformanceDir, 'protocol'))
  .filter((n) => n.endsWith('.transcript.json'))
  .sort();
const reads = names.map((n) => [n, readTranscript(n)] as const).filter(([, t]) => t.path === 'read');

/** A port that plays `t` as the radio. */
function transcriptPort(t: Transcript): MockSerialPort {
  const bytes = eventBytes(t);
  const port = new MockSerialPort({
    usbVendorId: t.radio === 'ftx1' ? 0x10c4 : 0x26aa,
    usbProductId: t.radio === 'ftx1' ? 0xea70 : 0x002d,
  });
  let next = 0;
  const release = (): void => {
    for (;;) {
      while (next < t.events.length && t.events[next]?.dir !== 'r2h') next += 1;
      const ev = t.events[next];
      if (!ev) return;
      const hostBefore = t.events.slice(0, next).filter((e) => e.dir === 'h2r').length;
      if (port.written.length < hostBefore) return;
      next += 1;
      if ('event' in ev) throw new Error('the read transcripts have no disconnect');
      port.push(bytes[next - 1] as Uint8Array);
    }
  };
  port.onWrite = release;
  port.onOpen = release;
  return port;
}

function requestOf(t: Transcript, name: string): ReadRequest {
  const a = t.host.args;
  return {
    port: name,
    radio: t.radio,
    plan: (a['plan'] as 'rt' | 'adms' | 'none' | undefined) ?? 'rt',
    ...(a['baud'] === 'auto' ? { baud: 'auto' as const } : {}),
    ...(Array.isArray(a['ex_keys']) ? { exKeys: a['ex_keys'] as string[] } : {}),
    optIns: t.opt_ins,
    cat: Boolean(a['cat']),
    p105: Boolean(a['p105']),
  };
}

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'performance'] });
});
afterEach(() => {
  vi.useRealTimers();
});

type Settled<T> = { ok: true; value: T } | { ok: false; error: unknown };

/** Let the virtual clock run until `promise` settles. */
async function settle<T>(promise: Promise<T>): Promise<Settled<T>> {
  let result: Settled<T> | null = null;
  void promise.then(
    (value) => (result = { ok: true, value }),
    (error: unknown) => (result = { ok: false, error }),
  );
  for (let i = 0; result === null && i < 200_000; i++) {
    const before = performance.now();
    await vi.advanceTimersToNextTimerAsync();
    // a wait that is not a whole number of milliseconds fires a sub-millisecond timer early: move the clock on
    if (performance.now() === before) await vi.advanceTimersByTimeAsync(1);
    // a real macrotask: stream plumbing may need more than the microtasks the fake clock yields
    if (vi.getTimerCount() === 0) await new Promise<void>((resolve) => setImmediate(resolve));
  }
  if (result === null) throw new Error('the read did not end');
  return result;
}

async function chooseOn(port: MockSerialPort) {
  const radio = createWebRadio(() => ({ navigator: { serial: new MockSerial([port]) } }));
  const choose = radio.choosePort;
  if (!choose) throw new Error('no port dialog');
  const chosen = await choose.call(radio);
  if (!chosen) throw new Error('no port chosen');
  return { radio, name: chosen.name };
}

describe('the web Platform over a mock WebSerial port', () => {
  it('has the corpus', () => {
    expect(reads.length).toBe(15);
  });

  describe.each(reads)('%s', (_name, t) => {
    it('reads what the transcript records, writes the recorded frames and reports the same progress', async () => {
      const port = transcriptPort(t);
      const { radio, name } = await chooseOn(port);
      const progress: unknown[] = [];
      const r = await settle(radio.read(requestOf(t, name), (p) => progress.push(p)));
      const o = t.outcome;
      if (r.ok) {
        expect(o.status).toBe('completed');
        expect(r.value.image === null ? null : sha256(r.value.image)).toBe(o.image_sha256);
        expect(r.value.details).toEqual(o.details);
      } else {
        expect(r.error).toBeInstanceOf(RadioEndError);
        const end = (r.error as RadioEndError).end;
        expect(end.status).toBe(o.status);
        expect(end.reason).toBe(o.reason);
        const details = Object.fromEntries(Object.entries(o.details).filter(([k]) => k !== 'gate'));
        expect(end.details).toEqual(details);
      }
      // frames: exactly the host frames of the transcript, in order
      const bytes = eventBytes(t);
      const host = bytes.filter((_, i) => t.events[i]?.dir === 'h2r');
      expect(port.written.map((w) => Array.from(w))).toEqual(host.map((h) => Array.from(h)));
      // the port is released
      expect(port.isOpen).toBe(false);
      expect(port.opens.length).toBe(port.closes);
      expect(port.opens[0]?.dataBits).toBe(8);
      if (r.ok && t.outcome.details['image_blocks'] !== undefined) expect(progress.length).toBeGreaterThan(0);
    });
  });

  describe.each(reads)('%s, recorded', (_name, t) => {
    it('hands over a capture whose host frames, digests and outcome are the transcript\'s', async () => {
      const port = transcriptPort(t);
      const { radio, name } = await chooseOn(port);
      const captures: ReadCapture[] = [];
      const r = await settle(radio.read({ ...requestOf(t, name), capture: true }, () => undefined, (c) => captures.push(c)));
      expect(captures).toHaveLength(1);
      const c = captures[0];
      if (c?.kind !== 'document') throw new Error('a document was expected');
      const doc = JSON.parse(c.text) as ProtocolTranscript;
      const hex = (b: Uint8Array): string => Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('');
      const bytes = eventBytes(t);
      expect(doc.events.filter((e) => e.dir === 'h2r').map((e) => ('hex' in e ? e.hex : null))).toEqual(
        bytes.filter((_, i) => t.events[i]?.dir === 'h2r').map(hex),
      );
      expect(doc.events.filter((e) => e.dir === 'h2r').map((e) => e.entry)).toEqual(t.events.flatMap((e) => (e.dir === 'h2r' ? [e.entry] : [])));
      expect(doc.frames_sha256.h2r).toBe(t.frames_sha256.h2r);
      if (r.ok) expect(doc.frames_sha256.r2h).toBe(t.frames_sha256.r2h);
      expect(doc.outcome.status).toBe(t.outcome.status);
      expect(doc.outcome.reason).toBe(t.outcome.reason);
      expect(doc.outcome.image_sha256).toBe(t.outcome.image_sha256);
      expect(doc.opt_ins).toEqual([...t.opt_ins].sort());
      // the same format as the transcripts: every key of the schema's required list is there
      for (const key of ['scenario', 'radio', 'sequence', 'path', 'opt_ins', 'doc', 'images', 'host', 'radio_config', 'events', 'outcome', 'frames_sha256']) {
        expect(doc).toHaveProperty(key);
      }
    });
  });

  it('searches the baud rate on FTX-1 (set_baud closes and reopens the port at the new rate)', async () => {
    const t = readTranscript('ftx1_read_no_answer.transcript.json');
    const port = transcriptPort(t);
    const { radio, name } = await chooseOn(port);
    const r = await settle(radio.read(requestOf(t, name), () => undefined));
    expect(r.ok).toBe(false);
    expect(port.opens.length).toBeGreaterThan(1);
    expect(new Set(port.opens.map((o) => o.baudRate)).size).toBeGreaterThan(1);
  });

  it('reads the FT-3185 through a repeated start frame (quirk start_repeat) and opens its port once', async () => {
    const t = readTranscript('ft3185_read_start_repeat.transcript.json');
    const port = transcriptPort(t);
    const { radio, name } = await chooseOn(port);
    const r = await settle(radio.read(requestOf(t, name), () => undefined));
    expect(r.ok).toBe(true);
    expect(port.opens.length).toBe(1);
  });
});
