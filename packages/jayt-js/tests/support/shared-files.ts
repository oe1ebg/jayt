// Assertions on one conformance/files fixture, shared by the Node integration tier and the browser tier (no `node:`
// module). The caller reads the fixture and its companions; the assertions never touch a file.
import { expect } from 'vitest';
import * as jayt from '../../src/index.js';
import { buildCountry, exportCountry, sameBytes } from './names.js';

export interface FileCase {
  name: string;
  bytes: Uint8Array;
  /** The expected plain document (`<stem>.json`). */
  expected: { source: { format: string } };
  /** The expected `info` output (`<stem>.info.json`). */
  info: Record<string, unknown>;
}

export function expectDetected({ bytes, expected, info }: FileCase): void {
  const d = jayt.detect(bytes);
  expect(d.format).toBe(expected.source.format);
  expect(d.size).toBe(bytes.length);
  expect(d.notes).toEqual([]);
  if (d.format === 'ftx1_rt') expect(d.layout).toBe(info['layout']);
  if (d.format === 'ftx1_sd') expect(d.layout).toBe(info['kind']);
  if (d.format === 'ftx1_rt' || d.format === 'ft3185_rt') expect(d.image_state).toBe(info['image_state']);
}

export function expectInfo({ bytes, info }: FileCase): void {
  expect(jayt.info(bytes)).toEqual(info);
}

export function expectChecked({ bytes, expected }: FileCase): void {
  const report = jayt.check(bytes);
  expect(report.format).toBe(expected.source.format);
  expect(report.ok).toBe(report.findings.every((f) => f.severity !== 'error'));
}

export function expectLosslessRoundTrip({ name, bytes }: FileCase, withTemplate: boolean): void {
  const country = exportCountry(name);
  const lossless = jayt.exportDocument(bytes, { lossless: true, ...(country === undefined ? {} : { country }) });
  const to = lossless.source?.format;
  const buildWith = buildCountry(name);
  // `force`: a fixture with out-of-range values on purpose is built and reported, not refused
  const built = jayt.build(lossless, {
    force: true,
    ...(withTemplate ? { template: bytes } : {}),
    ...(to === undefined ? {} : { to }),
    ...(buildWith === undefined ? {} : { country: buildWith }),
  });
  expect(sameBytes(built.data, bytes)).toBe(true);
  // the file is the same bytes, so the check of the build finds what the check of the fixture finds
  const own = jayt.check(bytes).findings;
  expect(built.errors).toBe(own.filter((f) => f.severity === 'error').length);
  expect(built.warnings).toBe(own.filter((f) => f.severity === 'warning').length);
}
