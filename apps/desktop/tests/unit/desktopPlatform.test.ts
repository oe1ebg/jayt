// Unit tier: the desktop Platform against a fake of the Tauri bridge. No Tauri, no DOM, no radio.
import { describe, expect, it } from 'vitest';
import {
  createDesktopPlatform,
  fromBase64,
  toBase64,
  type Bridge,
  type IdentifyOutcome,
  type ReadOutcome,
} from '../../src/desktopPlatform.ts';

interface Call {
  command: string;
  args: Record<string, unknown> | undefined;
}

/** A bridge that records the calls and answers from a table; a channel is an object that remembers its callback. */
function fakeBridge(answers: Record<string, unknown>) {
  const calls: Call[] = [];
  const channels: Array<{ send: (m: unknown) => void }> = [];
  const bridge: Bridge = {
    async invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
      calls.push({ command, args });
      const answer = answers[command];
      if (answer instanceof Error) throw answer;
      if (typeof answer === 'function') return (answer as (a?: Record<string, unknown>) => T)(args);
      return answer as T;
    },
    channel<T>(onMessage: (message: T) => void) {
      const c = { send: (m: unknown) => onMessage(m as T) };
      channels.push(c);
      return c;
    },
  };
  return { bridge, calls, channels };
}

const completed = (extra: Partial<ReadOutcome> = {}): ReadOutcome => ({
  status: 'completed',
  reason: null,
  details: { id: '0840', usage: 4 },
  frames: 10,
  image_base64: toBase64(new Uint8Array([1, 2, 3, 250, 255])),
  image_bytes: 5,
  image_sha256: 'x',
  format: 'ftx1_image',
  layout: 'rt',
  capture_path: null,
  ...extra,
});

describe('base64 helpers', () => {
  it('round-trip every byte value and a long input', () => {
    const all = Uint8Array.from({ length: 256 }, (_, i) => i);
    expect(fromBase64(toBase64(all))).toEqual(all);
    const long = new Uint8Array(200_000).map((_, i) => (i * 7) & 0xff);
    expect(fromBase64(toBase64(long))).toEqual(long);
    expect(toBase64(new Uint8Array(0))).toBe('');
    expect(fromBase64('')).toEqual(new Uint8Array(0));
  });
});

describe('files', () => {
  it('opens through the native dialog and decodes the bytes; a cancel is null', async () => {
    const { bridge, calls } = fakeBridge({ open_file: { name: 'a.bin', data_base64: toBase64(new Uint8Array([9, 8])) } });
    const p = createDesktopPlatform(bridge);
    expect(p.name).toBe('desktop');
    expect(await p.openFile({ title: 'Open', accept: ['.bin'] })).toEqual({ name: 'a.bin', bytes: new Uint8Array([9, 8]) });
    // only the title goes to Rust: never a path, and the format filter is not passed on (formats are found by content)
    expect(calls[0]).toEqual({ command: 'open_file', args: { request: { title: 'Open' } } });
    const none = fakeBridge({ open_file: null });
    const q = createDesktopPlatform(none.bridge);
    expect(await q.openFile()).toBeNull();
    expect(none.calls[0]?.args).toEqual({ request: {} });
  });

  it('saves bytes and text through the native dialog', async () => {
    const { bridge, calls } = fakeBridge({ save_file: true });
    const p = createDesktopPlatform(bridge);
    expect(await p.saveBytes('x.bin', new Uint8Array([1, 2]), 'application/octet-stream')).toBe(true);
    expect(await p.saveText('x.json', '{"é":1}', 'application/json')).toBe(true);
    expect(calls[0]).toEqual({
      command: 'save_file',
      args: { request: { suggested_name: 'x.bin', data_base64: toBase64(new Uint8Array([1, 2])) } },
    });
    const sent = calls[1]?.args as { request: { data_base64: string } };
    expect(new TextDecoder().decode(fromBase64(sent.request.data_base64))).toBe('{"é":1}');
    const cancelled = createDesktopPlatform(fakeBridge({ save_file: false }).bridge);
    expect(await cancelled.saveText('a.txt', 'a')).toBe(false);
  });

  it('passes a failed dialog or write on as a rejection', async () => {
    const p = createDesktopPlatform(fakeBridge({ open_file: new Error('too big'), save_file: new Error('disk full') }).bridge);
    await expect(p.openFile()).rejects.toThrow('too big');
    await expect(p.saveBytes('a', new Uint8Array(0))).rejects.toThrow('disk full');
  });
});

describe('the radio side', () => {
  it('lists the ports through list_ports', async () => {
    const ports = [{ name: '/dev/cu.x', kind: 'usb', vid: 4292, pid: 60016, interface: 0 }];
    const { bridge, calls } = fakeBridge({ list_ports: ports });
    expect(await createDesktopPlatform(bridge).radio.listPorts()).toEqual(ports);
    expect(calls).toEqual([{ command: 'list_ports', args: undefined }]);
  });

  it('identifies an FTX-1 and refuses to identify anything else before calling Rust', async () => {
    const outcome: IdentifyOutcome = {
      status: 'completed',
      reason: null,
      details: { id: '0840', model: 'AH084M' },
      display: 'FTX-1 (Optima)',
      frames: 4,
    };
    const { bridge, calls } = fakeBridge({ identify: outcome });
    const radio = createDesktopPlatform(bridge).radio;
    expect(await radio.identify('/dev/cu.x', 'ftx1')).toEqual({ id: '0840', model: 'AH084M', display: 'FTX-1 (Optima)' });
    expect(calls[0]?.command).toBe('identify');
    expect((calls[0]?.args as { request: unknown }).request).toEqual({ port: '/dev/cu.x' });
    await expect(radio.identify('/dev/cu.x', 'ft3185')).rejects.toThrow(/only the FTX-1/);
    expect(calls).toHaveLength(1);
    const failed = createDesktopPlatform(fakeBridge({ identify: { ...outcome, status: 'aborted', reason: 'timeout' } }).bridge).radio;
    await expect(failed.identify('p', 'ftx1')).rejects.toThrow('identify aborted (timeout)');
  });

  it('reads an image, decodes it and forwards the progress messages', async () => {
    const f = fakeBridge({
      read: (args?: Record<string, unknown>) => {
        // the Rust side sends progress on the channel during the call
        const channel = args?.['onProgress'] as { send: (m: unknown) => void };
        channel.send({ type: 'progress', phase: 'read', unit: 'blocks', done: 1, total: 2 });
        channel.send({ type: 'progress', phase: 'read', unit: 'blocks', done: 2, total: 2 });
        return completed();
      },
    });
    const seen: unknown[] = [];
    const result = await createDesktopPlatform(f.bridge).radio.read({ port: '/dev/cu.x', radio: 'ftx1', plan: 'adms' }, (p) =>
      seen.push(p),
    );
    expect(result.image).toEqual(new Uint8Array([1, 2, 3, 250, 255]));
    expect(result.details).toEqual({ id: '0840', usage: 4 });
    expect(seen).toEqual([
      { type: 'progress', phase: 'read', unit: 'blocks', done: 1, total: 2 },
      { type: 'progress', phase: 'read', unit: 'blocks', done: 2, total: 2 },
    ]);
    expect(f.calls[0]?.command).toBe('read');
    expect((f.calls[0]?.args as { request: unknown }).request).toEqual({ port: '/dev/cu.x', radio: 'ftx1', plan: 'adms' });
  });

  it('asks for a capture only when told to, and reports where Rust saved it, for a failed read too', async () => {
    const f = fakeBridge({ read: completed({ capture_path: '/tmp/c.json' }) });
    const radio = createDesktopPlatform(f.bridge).radio;
    const seen: unknown[] = [];
    await radio.read({ port: 'p', radio: 'ft3185' }, () => undefined, (c) => seen.push(c));
    expect((f.calls[0]?.args as { request: unknown }).request).toEqual({ port: 'p', radio: 'ft3185' });
    expect(seen).toEqual([]);
    await radio.read({ port: 'p', radio: 'ft3185', capture: true }, () => undefined, (c) => seen.push(c));
    expect((f.calls[1]?.args as { request: unknown }).request).toEqual({ port: 'p', radio: 'ft3185', capture: true });
    expect(seen).toEqual([{ kind: 'saved', path: '/tmp/c.json' }]);
    // a read that ended aborted was recorded too: the place is reported before the read rejects; a cancelled dialog is null
    const failed = createDesktopPlatform(fakeBridge({ read: completed({ status: 'aborted', reason: 'timeout', image_base64: null }) }).bridge).radio;
    await expect(failed.read({ port: 'p', radio: 'ftx1', capture: true }, () => undefined, (c) => seen.push(c))).rejects.toThrow('read aborted');
    expect(seen.at(-1)).toEqual({ kind: 'saved', path: null });
  });

  it('turns a read that did not complete into an error, and a plan "none" into no image', async () => {
    const aborted = createDesktopPlatform(fakeBridge({ read: completed({ status: 'aborted', reason: 'timeout', image_base64: null }) }).bridge);
    await expect(aborted.radio.read({ port: 'p', radio: 'ftx1' }, () => undefined)).rejects.toThrow('read aborted (timeout)');
    const refused = createDesktopPlatform(fakeBridge({ read: completed({ status: 'refused', reason: null, image_base64: null }) }).bridge);
    await expect(refused.radio.read({ port: 'p', radio: 'ftx1' }, () => undefined)).rejects.toThrow('read refused');
    const none = createDesktopPlatform(fakeBridge({ read: completed({ image_base64: null, image_bytes: null }) }).bridge);
    const r = await none.radio.read({ port: 'p', radio: 'ftx1', plan: 'none' }, () => undefined);
    expect(r.image).toBeNull();
  });

  it('passes the baud search and EX keys on', async () => {
    const f = fakeBridge({ read: completed({}) });
    const radio = createDesktopPlatform(f.bridge).radio;
    await radio.read({ port: 'p', radio: 'ftx1', baud: 'auto', exKeys: ['01-01-01'] }, () => undefined);
    expect(f.calls.at(-1)?.args?.['request']).toEqual({ port: 'p', radio: 'ftx1', baud: 'auto', ex_keys: ['01-01-01'] });
    await radio.read({ port: 'p', radio: 'ftx1', baud: 38400 }, () => undefined);
    expect(f.calls.at(-1)?.args?.['request']).toEqual({ port: 'p', radio: 'ftx1', baud: 38400 });
  });

  it('passes the read opt-ins on by key, unchanged, and nothing when none is named', async () => {
    const f = fakeBridge({ read: completed({}) });
    const radio = createDesktopPlatform(f.bridge).radio;
    await radio.read({ port: 'p', radio: 'ftx1', plan: 'none', optIns: ['cat_settings', 'p105'] }, () => undefined);
    expect(f.calls.at(-1)?.args?.['request']).toEqual({ port: 'p', radio: 'ftx1', plan: 'none', opt_ins: ['cat_settings', 'p105'] });
    // the flags may be given when they agree with the keys
    await radio.read({ port: 'p', radio: 'ftx1', optIns: ['p105'], cat: false, p105: true }, () => undefined);
    expect(f.calls.at(-1)?.args?.['request']).toEqual({ port: 'p', radio: 'ftx1', opt_ins: ['p105'] });
    await radio.read({ port: 'p', radio: 'ftx1', optIns: [] }, () => undefined);
    expect(f.calls.at(-1)?.args?.['request']).toEqual({ port: 'p', radio: 'ftx1' });
    // a key the read path does not have is not judged here: it goes to Rust, whose core refuses it (src-tauri tests)
    await radio.read({ port: 'p', radio: 'ftx1', optIns: ['link_change'] }, () => undefined);
    expect(f.calls.at(-1)?.args?.['request']).toEqual({ port: 'p', radio: 'ftx1', opt_ins: ['link_change'] });
  });

  it('refuses a flag that disagrees with the opt-in keys, before calling Rust (no opt-in is made up from a flag)', async () => {
    const f = fakeBridge({ read: completed({}) });
    const radio = createDesktopPlatform(f.bridge).radio;
    for (const extra of [
      { cat: true },
      { p105: true },
      { cat: true, optIns: ['p105'] },
      { p105: false, optIns: ['p105'] },
      { cat: false, optIns: ['cat_settings'] },
    ]) {
      await expect(radio.read({ port: 'p', radio: 'ftx1', ...extra }, () => undefined)).rejects.toThrow(/opt-in/);
    }
    expect(f.calls).toEqual([]);
  });

  it('passes a Rust-side refusal on as the rejection', async () => {
    const p = createDesktopPlatform(fakeBridge({ read: new Error('"/x" is not a serial port that can be a radio\'s programming port') }).bridge);
    await expect(p.radio.read({ port: '/x', radio: 'ftx1' }, () => undefined)).rejects.toThrow(/not a serial port/);
  });

  it('offers the write flow as three members on the radio and nothing else new', () => {
    const p = createDesktopPlatform(fakeBridge({}).bridge);
    expect(Object.keys(p.radio).sort()).toEqual(['chooseBackupDir', 'identify', 'listPorts', 'planWrite', 'read', 'write']);
    expect(Object.keys(p).sort()).toEqual(['name', 'openFile', 'radio', 'saveBytes', 'saveText']);
  });

  it('invokes only commands the Rust side registers', async () => {
    const f = fakeBridge({ list_ports: [], identify: { status: 'completed', details: {}, display: null }, read: completed(), open_file: null, save_file: true });
    const p = createDesktopPlatform(f.bridge);
    await p.radio.listPorts();
    await p.radio.identify('p', 'ftx1');
    await p.radio.read({ port: 'p', radio: 'ftx1' }, () => undefined);
    await p.openFile();
    await p.saveBytes('a', new Uint8Array(0));
    await p.saveText('a', '');
    expect([...new Set(f.calls.map((c) => c.command))].sort()).toEqual(['identify', 'list_ports', 'open_file', 'read', 'save_file']);
  });
});

const rawPlan = (extra: Record<string, unknown> = {}) => ({
  status: 'dry_run',
  reason: null,
  details: { planned_blocks: 3 },
  radio: 'ftx1',
  model: 'FTX-1',
  port: '/dev/cu.x',
  file_name: 'image.bin',
  target_format: 'ftx1_image',
  target_bytes: 10,
  target_sha256: 'ff',
  ranges: ['0x0-0xf'],
  all_blocks: false,
  opt_ins: [],
  frames: 0,
  steps: ['a'],
  plan_id: 'jayt-plan-1',
  valid_seconds: 600,
  confirmation: 'FTX-1',
  live_writes_enabled: false,
  note: 'n',
  ...extra,
});

describe('the write flow', () => {
  it('plans through write_plan with the port and the options by key, never a path or bytes, and converts the answer', async () => {
    const f = fakeBridge({ write_plan: rawPlan() });
    const p = createDesktopPlatform(f.bridge);
    const plan = await p.radio.planWrite!({ port: '/dev/cu.x' });
    expect(f.calls).toEqual([{ command: 'write_plan', args: { request: { port: '/dev/cu.x' } } }]);
    expect(plan).toMatchObject({
      status: 'dry_run',
      planId: 'jayt-plan-1',
      fileName: 'image.bin',
      targetSha256: 'ff',
      confirmation: 'FTX-1',
      liveWritesEnabled: false,
      validSeconds: 600,
      allBlocks: false,
    });
    await p.radio.planWrite!({ port: '/dev/cu.x', allBlocks: true, optIns: ['rt_extra'] });
    expect(f.calls[1]?.args).toEqual({ request: { port: '/dev/cu.x', all_blocks: true, opt_ins: ['rt_extra'] } });
  });

  it('passes a cancelled dialog on as null and a refusal of Rust as the rejection', async () => {
    expect(await createDesktopPlatform(fakeBridge({ write_plan: null }).bridge).radio.planWrite!({ port: 'p' })).toBeNull();
    const p = createDesktopPlatform(fakeBridge({ write_plan: new Error('the file fails the check') }).bridge);
    await expect(p.radio.planWrite!({ port: 'p' })).rejects.toThrow(/fails the check/);
  });

  it('chooses the backup folder through choose_backup_dir', async () => {
    const f = fakeBridge({ choose_backup_dir: '/backups' });
    expect(await createDesktopPlatform(f.bridge).radio.chooseBackupDir!()).toBe('/backups');
    expect(f.calls).toEqual([{ command: 'choose_backup_dir', args: undefined }]);
  });

  it('writes with the plan id and the typed text only, on a progress channel, and converts the ending', async () => {
    const f = fakeBridge({
      write: (args?: Record<string, unknown>) => {
        (args?.['onProgress'] as { send: (m: unknown) => void }).send({ type: 'progress', phase: 'write', unit: 'blocks', done: 1, total: 2 });
        return { status: 'completed', reason: null, details: { blocks_written: 1 }, frames: 9, backup_path: '/b/x.bin', message: null };
      },
    });
    const seen: unknown[] = [];
    const r = await createDesktopPlatform(f.bridge).radio.write!({ planId: 'jayt-plan-1', confirmation: 'FTX-1' }, (m) => seen.push(m));
    expect(r).toEqual({ status: 'completed', reason: null, details: { blocks_written: 1 }, frames: 9, backupPath: '/b/x.bin', message: null });
    expect(seen).toHaveLength(1);
    // exactly these keys: no port, no path, no image
    expect(Object.keys((f.calls[0]?.args as { request: object }).request).sort()).toEqual(['confirmation', 'plan_id']);
    expect((f.calls[0]?.args as { request: object }).request).toEqual({ plan_id: 'jayt-plan-1', confirmation: 'FTX-1' });
  });

  it('shows the refusal of a real port (live writes are not enabled in this build) as the rejection', async () => {
    const p = createDesktopPlatform(fakeBridge({ write: new Error('live writes are not enabled in this build: ... Nothing was opened or sent') }).bridge);
    await expect(p.radio.write!({ planId: 'x', confirmation: 'FTX-1' }, () => undefined)).rejects.toThrow(/live writes are not enabled in this build/);
  });

  it('invokes only commands the Rust side registers (the full list)', async () => {
    const f = fakeBridge({
      write_plan: rawPlan(),
      choose_backup_dir: '/b',
      write: { status: 'refused', reason: 'x', details: {}, frames: 0, backup_path: null, message: null },
    });
    const p = createDesktopPlatform(f.bridge);
    await p.radio.planWrite!({ port: 'p' });
    await p.radio.chooseBackupDir!();
    await p.radio.write!({ planId: 'i', confirmation: 'c' }, () => undefined);
    expect(f.calls.map((c) => c.command)).toEqual(['write_plan', 'choose_backup_dir', 'write']);
  });
});
