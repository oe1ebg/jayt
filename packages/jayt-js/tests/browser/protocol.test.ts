// Browser tier: every read transcript of conformance/protocol replayed through the read machines of the web build, in
// headless Chromium and Firefox, with the assertions of tests/integration/protocol.test.ts. The write transcripts are not
// replayed here: the web build has no write machine. Nothing here opens a port.
import { describe, expect, it } from 'vitest';
import { loadReplayEnv, readJson, transcriptNames } from '../support/browser-corpus.js';
import type { Transcript } from '../support/replay-core.js';
import type { ReplayEnv } from '../support/shared-replay.js';
import {
  expectFrameDigests,
  expectGatedRead,
  expectNoBackup,
  expectReadCorpus,
  expectReadReplay,
  readTranscriptsOf,
} from '../support/shared-replay.js';

// loaded up front (files and Web Crypto are async), so the assertions run on preloaded data
const all = await Promise.all((await transcriptNames()).map(async (n) => [n, await readJson<Transcript>('protocol', n)] as const));
const reads = readTranscriptsOf(all);
const loaded = await Promise.all(reads.map(async ([n, t]) => [n, t, await loadReplayEnv(t)] as const));
const envs = new Map<string, ReplayEnv>(loaded.map(([n, , env]) => [n, env]));
const GATED = 'ftx1_read_p105_gated.transcript.json';

describe('conformance/protocol in the browser', () => {
  it('has the corpus', () => {
    expectReadCorpus(all);
  });

  describe.each(loaded.map(([n, t, env]) => [n, t, env] as const))('%s', (_name, t, env) => {
    it('replays byte for byte and ends the way the transcript says', async () => {
      await expectReadReplay(t, env);
    });

    it('has recorded frames that hash to the digests of the transcript', async () => {
      await expectFrameDigests(t, env);
    });
  });

  it('replays the gated read: the opt-in is not open, the gate refuses the frame the transcript records', () => {
    const t = reads.find(([n]) => n === GATED)?.[1];
    const env = envs.get(GATED);
    if (!t || !env) throw new Error(`${GATED} is not in the corpus`);
    expectGatedRead(t, env);
  });

  it('a read machine never asks for a backup', () => {
    for (const [n, t] of reads) expectNoBackup(t, envs.get(n) as ReplayEnv);
  });
});
