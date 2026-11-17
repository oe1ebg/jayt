// Unit tier: the outputs of the functions on a zero FTX-1 image validate against the output schemas of spec/schema/
// (detect, check_report, diff, dump, info), and a value with a required key missing is refused. No fixture files.
import { describe, expect, it } from 'vitest';
import * as jayt from '../../src/index.js';
import { validateFile, without } from '../support/schema.js';

const image = (): Uint8Array => new Uint8Array(129_011);

const finding = { code: 'size', severity: 'error', rule: 'r', offset: 0, region: 'x', message: 'm' };

describe('output schemas', () => {
  it('detect validates, and a missing key is refused', () => {
    const d = jayt.detect(image());
    expect(validateFile(d, 'detect.schema.json')).toEqual([]);
    expect(validateFile(d, 'detect.schema.json', 'detected')).toEqual([]);
    expect(validateFile(without(d, 'size'), 'detect.schema.json')).not.toEqual([]);
    // the command line shape needs its `file`
    expect(validateFile(d, 'detect.schema.json', 'detected_cli')).not.toEqual([]);
    expect(validateFile({ ...d, file: 'a.bin' }, 'detect.schema.json', 'detected_cli')).toEqual([]);
  });

  it('check validates, and a missing key is refused', () => {
    const c = jayt.check(image());
    expect(validateFile(c, 'check_report.schema.json', 'check_report')).toEqual([]);
    const noOk = without(c, 'ok');
    expect(validateFile(noOk, 'check_report.schema.json', 'check_report')).not.toEqual([]);
    // without `ok` it is the command line shape, which needs its `file`
    expect(validateFile({ ...noOk, file: 'a.bin' }, 'check_report.schema.json')).toEqual([]);
    expect(validateFile({ format: null, findings: [{ ...finding, rule: undefined }], notes: [], ok: false }, 'check_report.schema.json')).not.toEqual([]);
  });

  it('diff validates, and a missing key is refused', () => {
    const d = jayt.diff(image(), image());
    expect(validateFile(d, 'diff.schema.json', 'diff_report')).toEqual([]);
    expect(validateFile(without(d, 'differs'), 'diff.schema.json')).not.toEqual([]);
  });

  it('dump validates in both forms, and a missing key is refused', () => {
    const first = jayt.regions(image())[0];
    expect(first).toBeDefined();
    const hex = jayt.dump(image(), first!.key);
    expect(validateFile(hex, 'dump.schema.json', 'region_dump')).toEqual([]);
    expect(validateFile(without(hex, 'hex'), 'dump.schema.json', 'region_dump')).not.toEqual([]);
    expect(validateFile([{ a: 1 }], 'dump.schema.json', 'region_decoded')).toEqual([]);
    expect(validateFile('text', 'dump.schema.json', 'region_decoded')).not.toEqual([]);
  });

  it('info validates, and a missing core key is refused', () => {
    const i = jayt.info(image());
    expect(validateFile(i, 'info.schema.json')).toEqual([]);
    expect(validateFile(i, 'info.schema.json', 'ftx1_image')).toEqual([]);
    expect(validateFile(without(i, 'file_size'), 'info.schema.json')).not.toEqual([]);
  });

  it('build facts: both shapes of a built file validate, a missing key is refused', () => {
    const facts = { bytes: 3, errors: 0, warnings: 0, notes: [], findings: [] };
    expect(validateFile({ data: [1, 2, 3], ...facts }, 'build_result.schema.json', 'build_result')).toEqual([]);
    expect(validateFile(facts, 'build_result.schema.json', 'build_facts')).toEqual([]);
    expect(validateFile({ output: 'a.bin', bytes: 3, errors: 0, warnings: 0, notes: [] }, 'build_result.schema.json', 'build_result_cli')).toEqual([]);
    expect(validateFile(without(facts, 'warnings'), 'build_result.schema.json')).not.toEqual([]);
    expect(validateFile({ data: [256], ...facts }, 'build_result.schema.json', 'build_result')).not.toEqual([]);
  });
});
