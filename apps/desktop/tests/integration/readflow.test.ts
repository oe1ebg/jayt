// Integration tier: the shared UI logic over the desktop Platform, with a bridge that plays the Rust side. The Rust side
// itself is proved against the conformance transcripts in src-tauri/tests/replay.rs; here the other half of the seam: the
// ports the commands list go through the core's classification, a read's answer becomes a file the session opens, and the
// progress messages become the text the Radio tab shows.
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { check } from 'jayt';
import { offeredPorts, readFromRadio, createSession } from '@jayt/ui/logic';
import { describe, expect, it } from 'vitest';
import { createDesktopPlatform, toBase64, type Bridge, type ReadOutcome } from '../../src/desktopPlatform.ts';

const conformance = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../../../conformance');
const image = (name: string) => new Uint8Array(readFileSync(path.join(conformance, 'files', name)));

/** The Rust side as far as the seam goes: the ports, and a read that answers with an image and sends progress. */
function rustSide(images: Record<string, Uint8Array>, ports: unknown[]) {
  const invoked: string[] = [];
  const bridge: Bridge = {
    async invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
      invoked.push(command);
      if (command === 'list_ports') return ports as T;
      if (command === 'read') {
        const request = (args as { request: { port: string; radio: string } }).request;
        const channel = (args as { onProgress: { send: (m: unknown) => void } }).onProgress;
        for (const done of [0, 5, 10]) channel.send({ type: 'progress', phase: 'read', unit: 'blocks', done, total: 10 });
        const bytes = images[request.radio];
        if (!bytes) throw new Error(`no ${request.radio}`);
        const outcome: ReadOutcome = {
          status: 'completed',
          reason: null,
          details: {},
          frames: 1,
          image_base64: toBase64(bytes),
          image_bytes: bytes.length,
          image_sha256: null,
          format: null,
          layout: null,
          capture_path: null,
        };
        return outcome as T;
      }
      throw new Error(`unexpected command ${command}`);
    },
    channel<T>(onMessage: (m: T) => void) {
      return { send: (m: unknown) => onMessage(m as T) };
    },
  };
  return { bridge, invoked };
}

// the USB ids and interface numbers of the made-up example in the binding contract's sample (an FTX-1 bridge and a stranger)
const ports = [
  { name: '/dev/cu.example', kind: 'usb', vid: 4292, pid: 60016, interface: 0 },
  { name: '/dev/cu.other', kind: 'unknown' },
];

describe('the Radio tab over the desktop Platform', () => {
  it('offers the ports the core classifies as programming ports', async () => {
    const { bridge } = rustSide({}, ports);
    const platform = createDesktopPlatform(bridge);
    const offered = await offeredPorts(platform);
    expect(offered.ok).toBe(true);
    if (offered.ok) {
      expect(offered.value.map((p) => p.name)).toContain('/dev/cu.example');
      expect(offered.value.map((p) => p.name)).not.toContain('/dev/cu.other');
    }
  });

  it.each([
    ['ftx1', 'synthetic_ftx1_image_basic.bin', 'ftx1_image'],
    ['ft3185', 'synthetic_ft3185_image_basic.bin', 'ft3185_image'],
  ] as const)('reads a %s image, shows the progress and opens it in a session', async (radio, file, format) => {
    const bytes = image(file);
    const { bridge, invoked } = rustSide({ [radio]: bytes }, ports);
    const platform = createDesktopPlatform(bridge);
    const lines: string[] = [];
    const got = await readFromRadio(platform, '/dev/cu.example', radio, (t) => lines.push(t));
    expect(got.ok).toBe(true);
    if (!got.ok) return;
    expect(lines).toEqual(['read: 0 of 10 blocks 0 %', 'read: 5 of 10 blocks 50 %', 'read: 10 of 10 blocks 100 %']);
    expect(got.value.bytes).toEqual(bytes);
    const session = createSession();
    expect(session.open(got.value.name, got.value.bytes)).toBe(true);
    expect(session.state.source?.detected?.format).toBe(format);
    expect(session.state.inputReport).toEqual(check(bytes));
    // nothing but the read commands was invoked
    expect(new Set(invoked)).toEqual(new Set(['read']));
  });

  it('sends the ticked opt-ins by key and the wish for a recording, and tells where Rust saved it', async () => {
    const bytes = image('synthetic_ftx1_image_basic.bin');
    const requests: Record<string, unknown>[] = [];
    const bridge: Bridge = {
      async invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
        requests.push({ command, ...(args as { request: Record<string, unknown> }).request });
        const outcome: ReadOutcome = {
          status: 'completed',
          reason: null,
          details: {},
          frames: 1,
          image_base64: toBase64(bytes),
          image_bytes: bytes.length,
          image_sha256: null,
          format: null,
          layout: null,
          capture_path: '/home/user/ftx1-read-capture.json',
        };
        return outcome as T;
      },
      channel<T>(onMessage: (m: T) => void) {
        return { send: (m: unknown) => onMessage(m as T) };
      },
    };
    const captures: unknown[] = [];
    const got = await readFromRadio(createDesktopPlatform(bridge), '/dev/cu.example', 'ftx1', undefined, {
      optIns: ['cat_settings'],
      capture: true,
      onCapture: (c) => captures.push(c),
    });
    expect(got.ok).toBe(true);
    expect(requests).toEqual([
      { command: 'read', port: '/dev/cu.example', radio: 'ftx1', opt_ins: ['cat_settings'], capture: true },
    ]);
    expect(captures).toEqual([{ kind: 'saved', path: '/home/user/ftx1-read-capture.json' }]);
  });

  it('shows a Rust-side refusal as the error text of the tab', async () => {
    const { bridge } = rustSide({}, ports);
    const got = await readFromRadio(createDesktopPlatform(bridge), '/dev/cu.example', 'ftx1');
    expect(got).toEqual({ ok: false, error: 'no ftx1' });
  });
});
