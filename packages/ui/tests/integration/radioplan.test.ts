// Integration tier: the read plans and the EX keys of the Radio tab's request (`plan`, `exKeys`, `optIns` of a ReadRequest)
// replayed over the conformance transcripts through both Platforms, with simulated transports only. The web Platform plays the
// radio behind a mock WebSerial port (the machine of the core runs for real, on a virtual clock); the desktop Platform talks to a
// bridge that stands for the Rust side, whose own replay is proved in apps/desktop/src-tauri/tests. No radio, no port, no browser.
// The requests are built by hand here, so the tests do not depend on the helpers of src/radio.ts.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { sha256 } from '../../../jayt-js/tests/support/conformance.ts';
import { eventBytes, readTranscript } from '../../../jayt-js/tests/support/replay.ts';
import type { Transcript } from '../../../jayt-js/tests/support/replay.ts';
import { createDesktopPlatform } from '../../../../apps/desktop/src/desktopPlatform.ts';
import type { Bridge, ReadOutcome } from '../../../../apps/desktop/src/desktopPlatform.ts';
import { createWebRadio, RadioEndError } from '../../../../apps/web/src/webRadio.ts';
import { MockSerial, MockSerialPort } from '../../../../apps/web/tests/support/mockSerial.ts';
import type { ReadRequest } from '../../src/platform.js';

/** A port that plays `t` as the radio (the radio's frames are released as the host's frames arrive). */
function transcriptPort(t: Transcript): MockSerialPort {
  const bytes = eventBytes(t);
  const port = new MockSerialPort({ usbVendorId: 0x10c4, usbProductId: 0xea70 });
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
    if (performance.now() === before) await vi.advanceTimersByTimeAsync(1);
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

const exKeysOf = (t: Transcript): string[] => (Array.isArray(t.host.args['ex_keys']) ? (t.host.args['ex_keys'] as string[]) : []);
const planOf = (t: Transcript): 'rt' | 'adms' | 'none' => (t.host.args['plan'] as 'rt' | 'adms' | 'none' | undefined) ?? 'rt';

/** The request the transcript was recorded with, as the Radio tab would send it. */
function requestOf(t: Transcript, port: string): ReadRequest {
  const request: ReadRequest = { port, radio: 'ftx1', plan: planOf(t) };
  if (exKeysOf(t).length > 0) request.exKeys = [...exKeysOf(t)];
  if (t.opt_ins.length > 0) request.optIns = [...t.opt_ins];
  return request;
}

const hostFrames = (t: Transcript): number[][] =>
  eventBytes(t)
    .filter((_, i) => t.events[i]?.dir === 'h2r')
    .map((b) => Array.from(b));

// plan rt with EX keys, plan none with EX keys, plan none with an opt-in
const covered = ['ftx1_read_ok', 'ftx1_read_resync', 'ftx1_read_p105'].map((n) => [n, readTranscript(`${n}.transcript.json`)] as const);

describe('the read plans over the web Platform (mock WebSerial port)', () => {
  it('covers plan rt and plan none, with and without EX keys', () => {
    expect(covered.map(([, t]) => planOf(t))).toEqual(['rt', 'none', 'none']);
    expect(exKeysOf(covered[0]![1]).length).toBeGreaterThan(0);
    expect(exKeysOf(covered[1]![1]).length).toBeGreaterThan(0);
    expect(exKeysOf(covered[2]![1])).toEqual([]);
  });

  describe.each(covered)('%s', (_name, t) => {
    it('sends the recorded frames and ends with the recorded result', async () => {
      const port = transcriptPort(t);
      const { radio, name } = await chooseOn(port);
      const r = await settle(radio.read(requestOf(t, name), () => undefined));
      expect(r.ok).toBe(true);
      if (!r.ok) return;
      expect(t.outcome.status).toBe('completed');
      if (planOf(t) === 'none') {
        // no image is read: the details are the result
        expect(r.value.image).toBeNull();
        expect(t.outcome.image_sha256).toBeNull();
      } else {
        expect(r.value.image === null ? null : sha256(r.value.image)).toBe(t.outcome.image_sha256);
      }
      expect(r.value.details).toEqual(t.outcome.details);
      expect(port.written.map((w) => Array.from(w))).toEqual(hostFrames(t));
      expect(port.isOpen).toBe(false);
    });
  });

  it('reads the chosen EX keys, and only those, after the plan', async () => {
    const [, t] = covered[1]!;
    const port = transcriptPort(t);
    const { radio, name } = await chooseOn(port);
    const r = await settle(radio.read(requestOf(t, name), () => undefined));
    expect(r.ok).toBe(true);
    const exFrames = port.written.map((w) => Buffer.from(w).toString('latin1')).filter((s) => s.startsWith('EX'));
    expect(exFrames).toEqual(exKeysOf(t).map((k) => `EX${k.replaceAll('-', '')};`));
    // the details object is keyed by EX key; its key order is not part of the contract, the frames above carry the order
    if (r.ok) expect(Object.keys((r.value.details['ex'] ?? {}) as object).sort()).toEqual([...exKeysOf(t)].sort());
  });

  it('refuses an EX key outside the allowlist through the existing error path, before any frame for it', async () => {
    const [, t] = covered[1]!;
    const port = transcriptPort(t);
    const { radio, name } = await chooseOn(port);
    const request = requestOf(t, name);
    request.exKeys = [...exKeysOf(t), '99-99-99'];
    const r = await settle(radio.read(request, () => undefined));
    expect(r.ok).toBe(false);
    if (!r.ok && r.error instanceof RadioEndError) expect(r.error.end.status).toBe('refused');
    const sent = port.written.map((w) => Buffer.from(w).toString('latin1'));
    expect(sent.some((s) => s.includes('999999'))).toBe(false);
    expect(port.isOpen).toBe(false);
  });

  it('replays a default request (no plan, no EX keys, no opt-ins) to the same result as the explicit plan rt', async () => {
    const t = readTranscript('ftx1_read_bad_checksum.transcript.json');
    expect(planOf(t)).toBe('rt');
    const runs = [] as { ok: boolean; status: string | null; reason: string | null; frames: number[][] }[];
    for (const withPlan of [false, true]) {
      const port = transcriptPort(t);
      const { radio, name } = await chooseOn(port);
      const request: ReadRequest = withPlan ? { port: name, radio: 'ftx1', plan: 'rt' } : { port: name, radio: 'ftx1' };
      const r = await settle(radio.read(request, () => undefined));
      const end = !r.ok && r.error instanceof RadioEndError ? r.error.end : null;
      runs.push({ ok: r.ok, status: end?.status ?? null, reason: end?.reason ?? null, frames: port.written.map((w) => Array.from(w)) });
    }
    expect(runs[0]).toEqual(runs[1]);
    expect(runs[0]?.status).toBe(t.outcome.status);
    expect(runs[0]?.frames).toEqual(hostFrames(t));
  });
});

/** A bridge standing for the Rust `read` command: it records the arguments and answers with the transcript's outcome. */
function rustSideOf(t: Transcript, status = t.outcome.status, reason = t.outcome.reason) {
  const requests: Record<string, unknown>[] = [];
  const bridge: Bridge = {
    async invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
      if (command !== 'read') throw new Error(`unexpected command ${command}`);
      requests.push((args as { request: Record<string, unknown> }).request);
      const outcome: ReadOutcome = {
        status,
        reason,
        details: t.outcome.details,
        frames: 0,
        image_base64: null,
        image_bytes: null,
        image_sha256: null,
        format: null,
        layout: null,
        capture_path: null,
      };
      return outcome as T;
    },
    channel<T>(onMessage: (m: T) => void) {
      return { send: (m: unknown) => onMessage(m as T) };
    },
  };
  return { bridge, requests };
}

describe('the read plans over the desktop Platform (bridge for the Rust side)', () => {
  it.each(covered)('%s: plan, EX keys and opt-ins reach the Rust command by key, and the details come back', async (_name, t) => {
    const { bridge, requests } = rustSideOf(t);
    const radio = createDesktopPlatform(bridge).radio;
    const r = await radio!.read(requestOf(t, '/dev/cu.example'), () => undefined);
    expect(r.image).toBeNull();
    expect(r.details).toEqual(t.outcome.details);
    expect(requests).toEqual([
      {
        port: '/dev/cu.example',
        radio: 'ftx1',
        plan: planOf(t),
        ...(exKeysOf(t).length > 0 ? { ex_keys: exKeysOf(t) } : {}),
        ...(t.opt_ins.length > 0 ? { opt_ins: t.opt_ins } : {}),
      },
    ]);
  });

  it('sends a default request without plan, ex_keys or opt_ins', async () => {
    const { bridge, requests } = rustSideOf(covered[0]![1]);
    await createDesktopPlatform(bridge).radio!.read({ port: 'P', radio: 'ftx1' }, () => undefined);
    expect(requests).toEqual([{ port: 'P', radio: 'ftx1' }]);
  });

  it('shows a refusal of the Rust side (an EX key outside the allowlist) as the error of the read', async () => {
    const { bridge } = rustSideOf(covered[1]![1], 'refused', 'not_admitted');
    const request: ReadRequest = { port: 'P', radio: 'ftx1', plan: 'none', exKeys: ['99-99-99'] };
    await expect(createDesktopPlatform(bridge).radio!.read(request, () => undefined)).rejects.toThrow('read refused (not_admitted)');
  });
});
