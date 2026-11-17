// Integration tier: the real outputs of the JavaScript API on every fixture of conformance/files validate against the
// output schemas of spec/schema/ (detect, check, diff, dump in both forms, info, build facts).
import { describe, expect, it } from 'vitest';
import * as jayt from '../../src/index.js';
import { JaytError } from '../../src/index.js';
import { buildCountry, byteFixtures, exportCountry, readBytes } from '../support/conformance.js';
import { validateFile, without } from '../support/schema.js';

const fixtures = byteFixtures('files');

describe('output schemas on conformance/files', () => {
  it.each(fixtures)('%s: detect, check, info, diff, dump and build validate', (name) => {
    const bytes = readBytes('files', name);
    expect(validateFile(jayt.detect(bytes), 'detect.schema.json', 'detected')).toEqual([]);
    expect(validateFile(jayt.check(bytes), 'check_report.schema.json', 'check_report')).toEqual([]);
    expect(validateFile(jayt.info(bytes), 'info.schema.json')).toEqual([]);
    expect(validateFile(jayt.diff(bytes, bytes), 'diff.schema.json', 'diff_report')).toEqual([]);

    // the first region in both forms: the hex form always, the decoded form where the region has decoded fields
    const first = jayt.regions(bytes)[0];
    expect(first).toBeDefined();
    expect(validateFile(jayt.dump(bytes, first!.key), 'dump.schema.json', 'region_dump')).toEqual([]);
    for (const r of jayt.regions(bytes)) {
      let decoded: unknown;
      try {
        decoded = jayt.dump(bytes, r.key, { decoded: true });
      } catch (e) {
        // a region without decoded fields is a request error, not a shape
        expect(e).toBeInstanceOf(JaytError);
        continue;
      }
      expect(validateFile(decoded, 'dump.schema.json', 'region_decoded')).toEqual([]);
      break;
    }

    const country = exportCountry(name);
    const lossless = jayt.exportDocument(bytes, { lossless: true, ...(country === undefined ? {} : { country }) });
    const to = lossless.source?.format;
    const buildWith = buildCountry(name);
    const built = jayt.build(lossless, {
      force: true,
      template: bytes,
      ...(to === undefined ? {} : { to }),
      ...(buildWith === undefined ? {} : { country: buildWith }),
    });
    const result = { ...built, data: Array.from(built.data) };
    expect(validateFile(result, 'build_result.schema.json', 'build_result')).toEqual([]);
  });

  it('refuses the output of a fixture with a required key missing', () => {
    const bytes = readBytes('files', fixtures[0]!);
    expect(validateFile(without(jayt.info(bytes), 'format'), 'info.schema.json')).not.toEqual([]);
    expect(validateFile(without(jayt.detect(bytes), 'notes'), 'detect.schema.json')).not.toEqual([]);
    expect(validateFile(without(jayt.diff(bytes, bytes), 'ranges'), 'diff.schema.json')).not.toEqual([]);
  });
});
