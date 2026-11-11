// Integration tier: every transcript of conformance/protocol replayed through the machines of the package, byte for byte,
// with the outcome the transcript records. The write transcripts go through `Ftx1Write` and `Ft3185Write` driven by the
// replay of the tests (the driver and the transports refuse a write machine on a port that reaches a radio, which the tests
// below prove with ports that fail the test when touched): the frames sent equal the recorded host frames under the
// recorded gate entries, and the backup handed to `save_backup` is the radio's image. Nothing here opens a port.
import { readdirSync } from 'node:fs';
import path from 'node:path';
import { describe, expect, it } from 'vitest';
import * as jayt from '../../src/index.js';
import { runMachine } from '../../src/index.js';
import { conformanceDir, sha256 } from '../support/conformance.js';
import { checkAction, contract } from '../support/contract.js';
import { FakeTransport } from '../support/fakes.js';
import {
  concat,
  eventBytes,
  images,
  machineFor,
  readTranscript,
  replay,
  TranscriptRadio,
  writeMachineFor,
} from '../support/replay.js';

const names = readdirSync(path.join(conformanceDir, 'protocol'))
  .filter((n) => n.endsWith('.transcript.json'))
  .sort();
const transcripts = names.map((n) => [n, readTranscript(n)] as const);
const reads = transcripts.filter(([, t]) => t.path === 'read');
const writes = transcripts.filter(([, t]) => t.path === 'write');

describe('conformance/protocol', () => {
  it('has the corpus', () => {
    expect(reads.length).toBe(15);
    expect(writes.length).toBe(20);
  });

  describe.each(reads)('%s', (_name, t) => {
    it('replays byte for byte and ends the way the transcript says', () => {
      const r = replay(machineFor(t), t);
      const o = t.outcome;
      expect(r.end.status).toBe(o.status);
      if (r.end.type === 'done') {
        expect(r.end.image === null ? null : sha256(r.end.image)).toBe(o.image_sha256);
        expect(r.end.details).toEqual(o.details);
      } else {
        expect(r.end.reason).toBe(o.reason);
        // the reference gate words its refusals itself
        const details = Object.fromEntries(Object.entries(o.details).filter(([k]) => k !== 'gate'));
        expect(r.end.details).toEqual(details);
      }
      expect(r.leftHost).toBe(0);
      if (r.end.type === 'done') expect(r.left).toBe(0);
      expect(r.sent).toBe(t.events.filter((e) => e.dir === 'h2r').length);
    });

    it('has recorded frames that hash to the digests of the transcript', () => {
      // the radio frames (blocks rebuilt here) and the host frames, each in event order
      const bytes = eventBytes(t);
      const h2r = concat(bytes.filter((_, i) => t.events[i]?.dir === 'h2r'));
      const r2h = concat(bytes.filter((_, i) => t.events[i]?.dir === 'r2h'));
      expect(sha256(h2r)).toBe(t.frames_sha256.h2r);
      expect(sha256(r2h)).toBe(t.frames_sha256.r2h);
    });
  });

  it('replays the gated read: the opt-in is not open, the gate refuses the frame the transcript records', () => {
    const t = readTranscript('ftx1_read_p105_gated.transcript.json');
    expect(t.opt_ins).toEqual([]);
    expect(t.outcome).toMatchObject({ status: 'refused', reason: 'not_admitted' });
    const r = replay(machineFor(t), t);
    expect(r.end).toMatchObject({ type: 'failed', status: 'refused', reason: 'not_admitted' });
    expect(r.end.type === 'failed' && r.end.gate).toBeTruthy();
    // it stopped at the recorded frame: everything the transcript has was consumed, nothing was sent beyond it
    expect(r.leftHost).toBe(0);
    expect(r.sent).toBe(t.events.filter((e) => e.dir === 'h2r').length);
  });

  it('every action the replays produced is a record of the contract, and every record occurs', () => {
    const seen = new Set<string>();
    for (const [, t] of transcripts) {
      for (const a of replay(machineFor(t), t).actions) {
        expect(checkAction(a, 'action')).toEqual([]);
        seen.add(a.type);
      }
    }
    expect([...seen].sort()).toEqual(Object.keys(contract.actions.records).sort());
  });

  it('a read machine never asks for a backup', () => {
    for (const [, t] of reads) expect(replay(machineFor(t), t).backups).toEqual([]);
  });

  it('the only write names of the package are the two gated write machines', () => {
    const exported = Object.keys(jayt);
    expect(exported.filter((k) => /write/i.test(k)).sort()).toEqual(['Ft3185Write', 'Ftx1Write']);
    expect(exported.filter((k) => /^(send|raw|unsafe|allow)/i.test(k))).toEqual([]);
    for (const [, t] of writes) expect(t.path).toBe('write');
  });
});

describe('the write transcripts through Ftx1Write and Ft3185Write', () => {
  describe.each(writes)('%s', (_name, t) => {
    it('replays byte for byte, hands over the radio\'s image as the backup, and ends the way the transcript says', () => {
      const machine = writeMachineFor(t);
      expect(machine.path).toBe('write');
      const r = replay(machine, t);
      const o = t.outcome;
      expect(r.end.status).toBe(o.status);
      if (r.end.type === 'done') {
        expect(r.end.image === null ? null : sha256(r.end.image)).toBe(o.image_sha256);
        expect(r.end.details).toEqual(o.details);
      } else {
        expect(r.end.reason).toBe(o.reason);
        const details = Object.fromEntries(Object.entries(o.details).filter(([k]) => k !== 'gate'));
        expect(r.end.details).toEqual(details);
        if (o.status === 'refused' && o.details['gate']) expect(r.end.gate).toBeTruthy();
      }
      expect(r.leftHost).toBe(0);
      if (r.end.type === 'done') expect(r.left).toBe(0);
      expect(r.sent).toBe(t.events.filter((e) => e.dir === 'h2r').length);
      // the host frames hash to the transcript's
      const bytes = eventBytes(t);
      const h2r = concat(bytes.filter((_, i) => t.events[i]?.dir === 'h2r'));
      expect(sha256(h2r)).toBe(t.frames_sha256.h2r);

      // the backup: one for a live FTX-1 write that reached the radio, the radio's own image; none otherwise
      const reached = t.radio === 'ftx1' && o.status !== 'refused' && o.status !== 'dry_run';
      expect(r.backups.length).toBe(reached ? 1 : 0);
      const radioImage = images(t).get((t as unknown as { radio_config: { image: string } }).radio_config.image);
      for (const b of r.backups) {
        expect(b.image).toEqual(radioImage);
        expect(Object.keys(b.identity).length).toBeGreaterThan(0);
      }
    });
  });

  it.each(writes)('%s: a dry run of the same arguments sends nothing', (_name, t) => {
    const dry = structuredClone(t);
    dry.host.args['live'] = false;
    const r = replay(writeMachineFor(dry), { ...dry, events: [] });
    expect(r.sent).toBe(0);
    expect(r.backups).toEqual([]);
    expect(r.actions.some((a) => a.type === 'send')).toBe(false);
    if (r.end.type === 'done') expect(r.end.status).toBe('dry_run');
  });

  it.each(writes)('%s: the driver refuses it on a transport that reaches a radio, and a simulated transport sees nothing', async (_name, t) => {
    const real = new FakeTransport([], true);
    await expect(runMachine(writeMachineFor(t), real)).rejects.toMatchObject({ kind: 'refused' });
    expect(real.written).toEqual([]);
    expect(real.closed).toBe(1);
  });

  it('the write opt-ins the transcripts use are ones the write machine accepts', () => {
    const used = new Set(writes.flatMap(([, t]) => t.opt_ins));
    expect([...used].sort()).toEqual(['cat_settings', 'rt_extra']);
  });
});

describe('the driver on a fake radio built from a transcript', () => {
  it.each(reads)('%s: runMachine ends the way the transcript says', async (_name, t) => {
    const radio = new TranscriptRadio(t);
    const end = await runMachine(machineFor(t), radio);
    expect(radio.mismatches).toEqual([]);
    expect(radio.closed).toBe(1);
    expect(end.status).toBe(t.outcome.status);
    if (end.type === 'done') {
      expect(end.image === null ? null : sha256(end.image)).toBe(t.outcome.image_sha256);
    } else {
      expect(end.reason).toBe(t.outcome.reason);
    }
    expect(radio.hostFramesWritten).toBe(t.events.filter((e) => e.dir === 'h2r').length);
  });
});

describe('the recorder on a fake radio built from a transcript', () => {
  it.each(reads)('%s: the capture has the digests, the host frames and the outcome of the transcript', async (_name, t) => {
    const radio = new TranscriptRadio(t);
    const recorder = new jayt.Recorder(() => radio.now());
    const end = await runMachine(machineFor(t), radio, { ...recorder.hooks });
    const doc = await recorder.document({ radio: t.radio, optIns: t.opt_ins, args: t.host.args }, end);
    // the host frames in order, with the gate entry; the digests of both directions equal the transcript's
    const hex = (b: Uint8Array): string => Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('');
    const recorded = doc.events.filter((e) => e.dir === 'h2r').map((e) => [e.entry, 'hex' in e ? e.hex : null]);
    const bytes = eventBytes(t);
    const expected = t.events.flatMap((e, i) => (e.dir === 'h2r' ? [[e.entry, hex(bytes[i] as Uint8Array)]] : []));
    expect(recorded).toEqual(expected);
    expect(doc.frames_sha256.h2r).toBe(t.frames_sha256.h2r);
    if (end.type === 'done') expect(doc.frames_sha256.r2h).toBe(t.frames_sha256.r2h);
    expect(doc.outcome.status).toBe(t.outcome.status);
    expect(doc.outcome.reason).toBe(t.outcome.reason);
    expect(doc.outcome.image_sha256).toBe(t.outcome.image_sha256);
    expect(doc.events.every((e) => typeof e.t_ms === 'number')).toBe(true);
  });
});
