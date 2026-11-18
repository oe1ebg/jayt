// Integration tier: the conformance corpus through the JavaScript API. Every fixture of conformance/files: detect, info,
// export (plain and lossless) against the expected documents, build byte for byte, the YAML round trip. Every mutant of
// conformance/check: the findings. The same expectations the Rust and Python harnesses use.
import { describe, expect, it } from 'vitest';
import * as jayt from '../../src/index.js';
import type { Finding } from '../../src/index.js';
import { byteFixtures, exportCountry, readBytes, readJson, stem } from '../support/conformance.js';
import { expectChecked, expectDetected, expectInfo, expectLosslessRoundTrip } from '../support/shared-files.js';
import type { FileCase } from '../support/shared-files.js';

const fixtures = byteFixtures('files');

describe('conformance/files', () => {
  it('has the corpus', () => {
    expect(fixtures.length).toBeGreaterThanOrEqual(40);
  });

  describe.each(fixtures)('%s', (name) => {
    const bytes = readBytes('files', name);
    const expected = readJson<{ source: { format: string } }>('files', `${stem(name)}.json`);
    const fixture: FileCase = {
      name,
      bytes,
      expected,
      info: readJson<Record<string, unknown>>('files', `${stem(name)}.info.json`),
    };

    it('is detected by content', () => {
      expectDetected(fixture);
    });

    it('has the expected info', () => {
      expectInfo(fixture);
    });

    it('is checked as its own format (some fixtures hold odd values on purpose, so findings are allowed)', () => {
      expectChecked(fixture);
    });

    it('exports the expected plain and lossless documents', () => {
      const country = exportCountry(name);
      const plain = jayt.exportDocument(bytes, country === undefined ? {} : { country });
      expect(plain).toEqual(expected);
      const lossless = jayt.exportDocument(bytes, { lossless: true, ...(country === undefined ? {} : { country }) });
      expect(lossless).toEqual(readJson('files', `${stem(name)}.lossless.json`));
    });

    for (const withTemplate of [false, true]) {
      it(`builds back byte for byte from the lossless document${withTemplate ? ' with the file as template' : ''}`, () => {
        expectLosslessRoundTrip(fixture, withTemplate);
      });
    }

    it('round-trips its lossless document through YAML', () => {
      const country = exportCountry(name);
      const lossless = jayt.exportDocument(bytes, { lossless: true, ...(country === undefined ? {} : { country }) });
      const back = jayt.documentFromYaml(jayt.documentToYaml(lossless));
      expect(back).toEqual(lossless);
    });

    it('has no difference to itself', () => {
      const d = jayt.diff(bytes, bytes);
      expect(d.differs).toBe(false);
    });
  });
});

interface FindingsCase {
  input: 'file' | 'document';
  format: string;
  findings: Finding[];
}

const compared = (f: Finding) => ({
  code: f.code,
  severity: f.severity,
  rule: f.rule,
  offset: f.offset,
  region: f.region,
  path: f.path ?? null,
});

describe('conformance/check', () => {
  const mutants = byteFixtures('check');

  it('has the corpus', () => {
    expect(mutants.length).toBeGreaterThanOrEqual(50);
  });

  it.each(mutants)('%s reports the expected findings', (name) => {
    const want = readJson<FindingsCase>('check', `${stem(name)}.findings.json`);
    const bytes = readBytes('check', name);
    const report = jayt.check(bytes, { strict: true });
    expect(report.findings.map(compared)).toEqual(want.findings.map(compared));
    expect(report.ok).toBe(want.findings.length === 0);
    // errors only: the lax result is ok exactly when no finding is an error
    expect(jayt.check(bytes).ok).toBe(want.findings.every((f) => f.severity !== 'error'));
  });
});

describe('lookups against the spec', () => {
  it('reports the version the corpus was made for', () => {
    const version = readJson<{ spec_version: string }>('..', 'spec', 'dictionary', 'version.json');
    expect(jayt.specVersion().spec_version).toBe(version.spec_version);
  });
});
