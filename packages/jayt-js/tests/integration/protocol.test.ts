// Integration tier: every read-path transcript of conformance/protocol replayed through the machines of the package,
// byte for byte, with the outcome the transcript records. The write transcripts are not replayed: the package has no write
// machine (ADR 0015), which a test below proves.
import { readdirSync } from 'node:fs';
import path from 'node:path';
import { describe, expect, it } from 'vitest';
import * as jayt from '../../src/index.js';
import { runMachine } from '../../src/index.js';
import { conformanceDir, sha256 } from '../support/conformance.js';
import { concat, eventBytes, machineFor, readTranscript, replay, TranscriptRadio } from '../support/replay.js';

const names = readdirSync(path.join(conformanceDir, 'protocol'))
  .filter((n) => n.endsWith('.transcript.json'))
  .sort();
const transcripts = names.map((n) => [n, readTranscript(n)] as const);
const reads = transcripts.filter(([, t]) => t.path === 'read');
const writes = transcripts.filter(([, t]) => t.path === 'write');

/** The one read transcript the package cannot express: it asks for a read whose opt-in is not open, which the CLI and the
 * bindings never do (the opt-in decides the read), so the refusal by the gate is proved in the core's own tests. */
const GATED = new Set(['ftx1_read_p105_gated.transcript.json']);

describe('conformance/protocol', () => {
  it('has the corpus', () => {
    expect(reads.length).toBe(15);
    expect(writes.length).toBe(20);
  });

  describe.each(reads.filter(([n]) => !GATED.has(n)))('%s', (_name, t) => {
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

  it.each([...GATED])('%s is not expressible: the read is chosen by the opt-in', (name) => {
    const t = readTranscript(name);
    expect(t.opt_ins).toEqual([]);
    expect(t.outcome).toMatchObject({ status: 'refused', reason: 'not_admitted' });
    // with the opt-in the same plan is the completed read transcript
    const open = new jayt.Ftx1Read({ plan: 'none', optIns: ['p105'] });
    expect(open.path).toBe('read');
  });

  it('has no write machine: nothing in the package builds one', () => {
    const exported = Object.keys(jayt);
    expect(exported.filter((k) => /write/i.test(k))).toEqual([]);
    for (const [, t] of writes) expect(t.path).toBe('write');
  });
});

describe('the driver on a fake radio built from a transcript', () => {
  it.each(reads.filter(([n]) => !GATED.has(n)))('%s: runMachine ends the way the transcript says', async (_name, t) => {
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
