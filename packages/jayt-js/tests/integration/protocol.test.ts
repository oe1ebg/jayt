// Integration tier: every read-path transcript of conformance/protocol replayed through the machines of the package,
// byte for byte, with the outcome the transcript records. The write transcripts are not replayed: the package has no write
// machine (ADR 0015), which a test below proves.
import { readdirSync } from 'node:fs';
import path from 'node:path';
import { describe, expect, it } from 'vitest';
import * as jayt from '../../src/index.js';
import { runMachine } from '../../src/index.js';
import { conformanceDir, sha256 } from '../support/conformance.js';
import { checkAction, contract } from '../support/contract.js';
import { concat, eventBytes, machineFor, readTranscript, replay, TranscriptRadio } from '../support/replay.js';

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

  it('every action the replays produced is a record of the contract, and every record but the write machines\' occurs', () => {
    const seen = new Set<string>();
    for (const [, t] of reads) {
      for (const a of replay(machineFor(t), t).actions) {
        expect(checkAction(a, 'action')).toEqual([]);
        seen.add(a.type);
      }
    }
    expect([...seen].sort()).toEqual(Object.keys(contract.actions.records).filter((k) => k !== 'save_backup').sort());
  });

  it('has no write machine: nothing in the package builds one', () => {
    const exported = Object.keys(jayt);
    expect(exported.filter((k) => /write/i.test(k))).toEqual([]);
    for (const [, t] of writes) expect(t.path).toBe('write');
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
