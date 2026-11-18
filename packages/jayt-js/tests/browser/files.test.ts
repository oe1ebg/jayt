// Browser tier: every fixture of conformance/files through the web build of the package (detect, info, check, lossless
// round trip), in headless Chromium and Firefox. The assertions are the ones of tests/integration/files.test.ts.
import { describe, expect, it } from 'vitest';
import { byteFixtures, readBytes, readJson } from '../support/browser-corpus.js';
import { stem } from '../support/names.js';
import { expectChecked, expectDetected, expectInfo, expectLosslessRoundTrip } from '../support/shared-files.js';
import type { FileCase } from '../support/shared-files.js';

// loaded up front, so the assertions stay synchronous
const names = await byteFixtures('files');
const cases: FileCase[] = await Promise.all(
  names.map(async (name) => ({
    name,
    bytes: await readBytes('files', name),
    expected: await readJson<FileCase['expected']>('files', `${stem(name)}.json`),
    info: await readJson<FileCase['info']>('files', `${stem(name)}.info.json`),
  })),
);

describe('conformance/files in the browser', () => {
  it('has the corpus', () => {
    expect(cases.length).toBeGreaterThanOrEqual(40);
  });

  describe.each(cases.map((c) => [c.name, c] as const))('%s', (_name, fixture) => {
    it('is detected by content', () => {
      expectDetected(fixture);
    });

    it('has the expected info', () => {
      expectInfo(fixture);
    });

    it('is checked as its own format (some fixtures hold odd values on purpose, so findings are allowed)', () => {
      expectChecked(fixture);
    });

    for (const withTemplate of [false, true]) {
      it(`builds back byte for byte from the lossless document${withTemplate ? ' with the file as template' : ''}`, () => {
        expectLosslessRoundTrip(fixture, withTemplate);
      });
    }
  });
});
