// Integration tier: an enum setting the file holds as a number can be set by name, or by a number that is one of its
// codes (R-A1, R-B1). Over the synthetic FT-3185 image `settings_raw`; its pager codes are out of range, so every build
// is forced.
import { describe, expect, it } from 'vitest';
import * as jayt from '../../src/index.js';
import { readBytes } from '../support/conformance.js';

const bytes = readBytes('files', 'synthetic_ft3185_image_settings_raw.bin');
const doc = jayt.exportDocument(bytes, { lossless: true });
const settings = (d: unknown): Record<string, unknown> => (d as { settings: Record<string, unknown> }).settings;

// [setting, canonical name, its code]
const cases: Array<[string, string, number]> = [
  ['apo', '3.0H', 3],
  ['beep', 'HIGH', 2],
  ['prg_p1', 'HOME', 2],
  ['tot', '2MIN', 2],
];

describe('enum settings held as a number', () => {
  it.each(cases)('%s: set by name over a raw number stores the name', (key, name) => {
    expect(typeof settings(doc)[key]).toBe('number');
    const out = jayt.settingsSet(doc, key, name);
    expect(settings(out.document)[key]).toBe(name);
    const rebuilt = jayt.build(out.document, { force: true });
    expect(settings(jayt.exportDocument(rebuilt.data, { lossless: true }))[key]).toBe(name);
  });

  it.each(cases)('%s: a number that names a code builds the bytes of its name', (key, name, code) => {
    const byName = structuredClone(doc);
    settings(byName)[key] = name;
    const byNumber = structuredClone(doc);
    settings(byNumber)[key] = code;
    expect(jayt.build(byNumber, { force: true }).data).toEqual(jayt.build(byName, { force: true }).data);
    expect(settings(jayt.settingsSet(doc, key, code).document)[key]).toBe(name);
  });

  it('a name the item does not know is still an error', () => {
    expect(() => jayt.settingsSet(doc, 'apo', 'NOPE')).toThrow();
    const bad = structuredClone(doc);
    settings(bad)['apo'] = 'NOPE';
    expect(() => jayt.build(bad, { force: true })).toThrow();
  });
});
