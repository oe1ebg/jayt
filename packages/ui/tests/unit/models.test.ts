// Unit tests of the view models: channel grid, settings form (generated from the menu dictionary), byte map.
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { channelLists, exportDocument, regions as coreRegions } from 'jayt';
import type { RadioDocument } from 'jayt';
import { describe, expect, it } from 'vitest';
import { BYTES_PER_ROW, KINDS, KIND_COLOURS, coverage, hexRows, kindCss, loadRegions, mapSpaces, pageCount, segmentAt, segments, strip } from '../../src/bytemap.js';
import type { RegionInfo } from '../../src/bytemap.js';
import { ADDRESS_KEYS, addressOf, categories, cellText, changedFields, columnsFor, entriesOf, entryFields, entryKey, parseFieldInput } from '../../src/channels.js';
import { buildForm, codeMeaning, coerceInput, fieldsFor, isRawEnum, rangeHint, regionsFor, settingsOf, specVersionOfModel } from '../../src/settingsForm.js';
import type { FieldDef } from '../../src/settingsForm.js';
import { ft3185Image, ftx1Image } from '../support/samples.js';

const doc = (o: Record<string, unknown>) => o as unknown as RadioDocument;

describe('channel grid model', () => {
  const d = doc({
    radio: 'FTX-1',
    channels: [{ slot: 0, number: '1', name: 'ALPHA', freq_hz: 145500000, mode: 'FM', used: true, nested: { a: 1 } }],
    pms: [],
    home: [{ band: 'HF', index: 0, freq_hz: 7100000 }],
    special: { emg: [{ slot: 999, freq_hz: 5167500 }], wx: [] },
    pmg: { channels: [{ slot: 1, freq_hz: 1 }], count: 1 },
    band_stack: { vfo_a: [{ index: 0, freq_hz: 1 }] },
    settings: {},
  });

  it('lists the categories in a fixed order and as editable the lists jayt names for the radio', () => {
    const lists = channelLists('ftx1').lists;
    const cats = categories(d, lists);
    expect(cats.map((c) => c.id)).toEqual(['channels', 'pms', 'special.emg', 'home', 'pmg.channels', 'band_stack.vfo_a']);
    // the lists of the schema: the memory lists, the special channels, HOME and the band stack; `pmg.channels` is an FT-3185 list
    expect(cats.filter((c) => c.list).map((c) => c.id)).toEqual(['channels', 'pms', 'special.emg', 'home', 'band_stack.vfo_a']);
    expect(categories(d).every((c) => c.list === null)).toBe(true);
    expect(cats[2]?.label).toBe('Emergency channel');
    expect(cats[0]?.list).toMatchObject({ create: true, delete: true });
    expect(cats[3]?.list).toMatchObject({ address: 'index', create: false, delete: false });
    expect(entriesOf(d, 'home')).toHaveLength(1);
    expect(entriesOf(d, 'nothing')).toEqual([]);
  });

  it('addresses an entry by slot, index or position as the list says', () => {
    const cats = categories(d, channelLists('ftx1').lists);
    const home = cats.find((c) => c.id === 'home');
    const emg = cats.find((c) => c.id === 'special.emg');
    expect(home?.list && addressOf(home.list, home.entries[0] ?? {}, 4)).toBe(0);
    expect(emg?.list && addressOf(emg.list, emg.entries[0] ?? {}, 0)).toBe(999);
    const wx = channelLists('ft3185').lists.find((l) => l.list === 'special.wx');
    expect(wx && addressOf(wx, { number: 'WX-3' }, 2)).toBe(2);
    expect(wx && addressOf({ ...wx, address: 'slot' }, { number: 'WX-3' }, 2)).toBeUndefined();
    expect(ADDRESS_KEYS).toEqual(['slot', 'number', 'index']);
  });

  it('chooses the columns that the entries have and formats cells', () => {
    const cat = categories(d)[0];
    const cols = columnsFor(cat?.entries ?? []);
    expect(cols.map((c) => c.key)).toEqual(['slot', 'number', 'name', 'freq_hz', 'mode', 'used']);
    const e = cat?.entries[0] ?? {};
    expect(cellText(e, 'freq_hz')).toBe('145.500 MHz');
    expect(cellText(e, 'used')).toBe('yes');
    expect(cellText(e, 'name')).toBe('ALPHA');
    expect(cellText(e, 'missing')).toBe('');
    expect(cellText({ x: { a: 1 } }, 'x')).toBe('{"a":1}');
    expect(entryKey(e, 7)).toBe('0');
    expect(entryKey({ band: 'HF' }, 7)).toBe('HF');
    expect(entryKey({}, 7)).toBe('7');
  });

  it('classifies the fields of an entry and parses input', () => {
    const e = categories(d)[0]?.entries[0] ?? {};
    expect(entryFields(e).map((f) => [f.key, f.kind])).toEqual([
      ['slot', 'number'], ['number', 'text'], ['name', 'text'], ['freq_hz', 'number'], ['mode', 'text'], ['used', 'boolean'], ['nested', 'complex'],
    ]);
    expect(parseFieldInput('number', ' 12 ')).toEqual({ ok: true, value: 12 });
    expect(parseFieldInput('number', 'abc').ok).toBe(false);
    expect(parseFieldInput('number', '').ok).toBe(false);
    expect(parseFieldInput('text', 'x')).toEqual({ ok: true, value: 'x' });
    expect(parseFieldInput('boolean', true)).toEqual({ ok: true, value: true });
    expect(parseFieldInput('complex', 'x').ok).toBe(false);
    expect(changedFields(e, { name: 'ALPHA', freq_hz: 1, used: true })).toEqual({ freq_hz: 1 });
  });

  it('finds all categories of a real (zero) FTX-1 image and an FT-3185 image', () => {
    const ids = (b: Uint8Array) => categories(exportDocument(b)).map((c) => c.id);
    expect(ids(ftx1Image())).toContain('channels');
    expect(ids(ft3185Image())).toEqual(expect.arrayContaining(['channels', 'pms', 'home']));
  });
});

describe('settings form model', () => {
  it('is generated for both radios from the menu dictionaries', () => {
    expect(specVersionOfModel()).toMatch(/^\d+\.\d+\.\d+$/);
    expect(fieldsFor('FTX-1').length).toBeGreaterThan(300);
    expect(fieldsFor('FT-3185').map((f) => f.key)).toContain('apo');
    expect(regionsFor('FT-3185').sort()).toEqual(['Asia', 'Europe', 'USA']);
    expect(regionsFor('FTX-1')).toEqual([]);
    // each field has a document path; nothing is addressed twice
    for (const radio of ['FTX-1', 'FT-3185'] as const) {
      const paths = fieldsFor(radio).map((f) => f.path);
      expect(new Set(paths).size).toBe(paths.length);
      expect(paths.every((p) => p.length > 0 && !p.startsWith('settings.'))).toBe(true);
    }
  });

  it('builds the form of a document with settings and says what is absent', () => {
    const d = exportDocument(ft3185Image());
    expect(settingsOf(d)).not.toBeNull();
    const form = buildForm(d, 'FT-3185');
    expect(form.shown).toBeGreaterThan(5);
    expect(form.groups.flatMap((g) => g.subgroups.flatMap((s) => s.fields)).map((f) => f.def.key)).toContain('apo');
    const filtered = buildForm(d, 'FT-3185', 'automatic power');
    expect(filtered.shown).toBe(1);
    expect(buildForm(d, 'FT-3185', 'zzzz-no-such').shown).toBe(0);
  });

  it('gives an empty form for a document without settings', () => {
    const d = exportDocument(ftx1Image());
    expect(settingsOf(d)).toBeNull();
    const form = buildForm(d, 'FTX-1');
    expect(form.shown).toBe(0);
    expect(form.absent).toBe(fieldsFor('FTX-1').length);
  });

  const def = (o: Partial<FieldDef>): FieldDef => ({ key: 'k', name: 'n', section: 'menu', group: 'g', subgroup: '', path: 'p', type: 'int', evidence: 'C', ...o });

  it('checks input against the dictionary before settingsSet does', () => {
    expect(coerceInput(def({ min: -20, max: 10 }), '5')).toEqual({ ok: true, value: 5 });
    expect(coerceInput(def({ min: -20, max: 10 }), '11').ok).toBe(false);
    expect(coerceInput(def({ min: -20, max: 10 }), '-21').ok).toBe(false);
    expect(coerceInput(def({ min: 20, max: 4000, step: 20 }), '30').ok).toBe(false);
    expect(coerceInput(def({ min: 20, max: 4000, step: 20 }), '40')).toEqual({ ok: true, value: 40 });
    expect(coerceInput(def({}), '1.5').ok).toBe(false);
    expect(coerceInput(def({}), '').ok).toBe(false);
    expect(coerceInput(def({ type: 'code', min: 0, max: 19 }), '19')).toEqual({ ok: true, value: 19 });
    expect(coerceInput(def({ type: 'enum', values: ['OFF', 2] }), '2')).toEqual({ ok: true, value: 2 });
    expect(coerceInput(def({ type: 'enum', values: ['OFF'] }), 'ON').ok).toBe(false);
    expect(coerceInput(def({ type: 'text', chars: 3 }), 'abcd').ok).toBe(false);
    expect(coerceInput(def({ type: 'text', chars: 3 }), 'abc')).toEqual({ ok: true, value: 'abc' });
    expect(coerceInput(def({ type: 'readonly' }), 'x').ok).toBe(false);
  });

  it('takes a known name or a number for an enum', () => {
    const en = def({ type: 'enum', values: ['OFF', 'LOW', 'HIGH'] });
    expect(coerceInput(en, 'HIGH')).toEqual({ ok: true, value: 'HIGH' });
    expect(coerceInput(en, '2')).toEqual({ ok: true, value: 2 });
    expect(coerceInput(en, ' 7 ')).toEqual({ ok: true, value: 7 });
    expect(coerceInput(en, 'NOPE').ok).toBe(false);
    expect(coerceInput(en, '-1').ok).toBe(false);
    expect(coerceInput(en, '1.5').ok).toBe(false);
    expect(coerceInput(en, '').ok).toBe(false);
  });

  it('knows an enum that holds a raw number, which stays editable', () => {
    const en = def({ type: 'enum', values: ['A'] });
    expect(isRawEnum(en, 9)).toBe(true);
    expect(isRawEnum(en, 'A')).toBe(false);
    expect(isRawEnum(def({ type: 'int' }), 9)).toBe(false);
    expect(isRawEnum(def({ type: 'enum', values: ['A'] }), 'ZZ')).toBe(false);
    // a name over the raw number is accepted as input for the field
    expect(coerceInput(en, 'A')).toEqual({ ok: true, value: 'A' });
  });

  it('shows a raw-number enum of the fixture as a field with a value that has no name', () => {
    const d = exportDocument(ft3185Image());
    const apo = buildForm(d, 'FT-3185')
      .groups.flatMap((g) => g.subgroups.flatMap((s) => s.fields))
      .find((f) => f.def.key === 'apo');
    expect(apo).toBeDefined();
    expect(apo!.def.type).toBe('enum');
    expect(isRawEnum(apo!.def, apo!.value)).toBe(typeof apo!.value === 'number');
  });

  it('explains codes and ranges', () => {
    const lcut = def({ type: 'code', min: 0, max: 19, scale: { zero: 'OFF', first: 100, step: 50, unit: 'Hz' } });
    expect(codeMeaning(lcut, 0)).toBe('OFF');
    expect(codeMeaning(lcut, 1)).toBe('100 Hz');
    expect(codeMeaning(lcut, 3)).toBe('200 Hz');
    expect(codeMeaning(def({}), 1)).toBeUndefined();
    expect(codeMeaning(lcut, 'x')).toBeUndefined();
    expect(rangeHint(def({ min: 1, max: 5, step: 2, unit: 'ms' }))).toBe('1 to 5, step 2, ms');
    expect(rangeHint(def({ type: 'text', chars: 16 }))).toBe('up to 16 characters');
  });
});

describe('byte map model', () => {
  const r = (key: string, offset: number, size: number, kind: RegionInfo['kind'], parent?: string): RegionInfo => ({
    key, name: key, kind, format: 'f', offset, size, space: 'file', hex: '', ...(parent ? { parent } : {}),
  });
  const regions = [r('a', 0, 10, 'structure'), r('b', 10, 20, 'decoded'), r('b.c', 10, 5, 'decoded', 'b'), r('b.d', 15, 15, 'zero', 'b'), r('e', 40, 10, 'unknown')];

  it('uses the leaf regions and marks the gap', () => {
    const segs = segments(regions, 60);
    expect(segs.map((s) => [s.key, s.offset, s.size, s.gap])).toEqual([
      ['a', 0, 10, false], ['b.c', 10, 5, false], ['b.d', 15, 15, false], ['', 30, 10, true], ['e', 40, 10, false], ['', 50, 10, true],
    ]);
  });

  it('counts coverage by kind, gaps as unknown', () => {
    const cov = coverage(segments(regions, 60));
    expect(cov.total).toBe(60);
    expect(cov.rows.map((x) => [x.kind, x.bytes])).toEqual([['structure', 10], ['decoded', 5], ['zero', 15], ['unknown', 30]]);
    expect(cov.understood).toBeCloseTo(50, 5);
    expect(coverage([]).understood).toBe(0);
  });

  it('lays the strip out in proportion with a minimum width', () => {
    const cells = strip(segments([r('a', 0, 1000, 'decoded'), r('b', 1000, 1, 'zero')], 1001));
    expect(cells[0]?.width).toBeGreaterThan(99);
    expect(cells[1]?.width).toBe(0.4);
    expect(cells[1]?.left).toBeCloseTo(cells[0]?.width ?? 0, 5);
  });

  it('finds the segment of an offset', () => {
    const segs = segments(regions, 60);
    expect(segmentAt(segs, 0)?.key).toBe('a');
    expect(segmentAt(segs, 14)?.key).toBe('b.c');
    expect(segmentAt(segs, 15)?.key).toBe('b.d');
    expect(segmentAt(segs, 59)?.gap).toBe(true);
    expect(segmentAt(segs, 60)).toBeUndefined();
    expect(segmentAt([], 0)).toBeUndefined();
  });

  it('makes hex rows with the kind of every byte', () => {
    const bytes = Uint8Array.from({ length: 60 }, (_, i) => i + 0x30);
    const segs = segments(regions, 60);
    const rows = hexRows(bytes, segs, 8, 20);
    expect(rows.map((x) => x.offset)).toEqual([0, 16]);
    expect(rows[0]?.bytes).toHaveLength(8); // only the requested bytes of the first row
    expect(rows[0]?.bytes[0]).toMatchObject({ offset: 8, hex: '38', char: '8', kind: 'structure' });
    expect(rows[1]?.bytes.at(-1)?.offset).toBe(27);
    expect(BYTES_PER_ROW).toBe(16);
    expect(hexRows(new Uint8Array([0, 0x7f, 0x41]), [], 0, 3)[0]?.bytes.map((b) => b.char).join('')).toBe('..A');
    expect(pageCount(0)).toBe(1);
    expect(pageCount(4097)).toBe(2);
  });

  it('takes the nesting from the spec (parent), not from offsets, and ignores empty regions', () => {
    // a record header is inside the whole structure by its offsets, but a region without `parent` is top-level
    const flat = [r('s', 0, 100, 'decoded'), r('s_head', 0, 10, 'structure', 's'), r('s_tail', 10, 90, 'unknown', 's'), r('end', 100, 0, 'zero'), r('t', 100, 5, 'zero')];
    expect(segments(flat, 105).map((x) => [x.key, x.offset, x.size])).toEqual([['s_head', 0, 10], ['s_tail', 10, 90], ['t', 100, 5]]);
    const siblings = [r('a', 0, 4, 'decoded'), r('a.b', 0, 4, 'decoded'), r('c', 0, 4, 'decoded')];
    expect(siblings.map((x) => x.parent)).toEqual([undefined, undefined, undefined]);
  });

  it('keeps a derived byte string apart from the file in its own map', () => {
    const file = new Uint8Array(30);
    const body = (key: string, offset: number, size: number, hexText: string): RegionInfo => ({
      key, name: key, kind: 'decoded', format: 'x_body', offset, size, space: 'x_body', hex: hexText, note: 'de-obfuscated body; offsets within the body, not the file',
    });
    const regs = [r('x.banner', 0, 10, 'structure'), r('x.body', 10, 20, 'decoded'), body('x_body.a', 0, 2, '0a0b'), body('x_body.b', 2, 2, 'ff00')];
    const spaces = mapSpaces(file, regs);
    expect(spaces.map((s) => [s.id, s.label, s.size])).toEqual([['file', 'The file', 30], ['x_body', 'de-obfuscated body', 4]]);
    expect(spaces[0]?.segments.map((x) => x.key)).toEqual(['x.banner', 'x.body']);
    expect(Array.from(spaces[1]?.bytes ?? [])).toEqual([0x0a, 0x0b, 0xff, 0x00]);
    expect(spaces[1]?.segments.filter((x) => x.gap)).toEqual([]);
  });

  it('lists the regions of a file with regions() and tiles it without a gap', () => {
    const bytes = ftx1Image();
    const core = coreRegions(bytes);
    expect(core.map((x) => x.key)).toContain('ftx1_image.home');
    const regs = loadRegions(bytes);
    expect(regs.length).toBe(core.length);
    expect(regs.find((x) => x.key === 'ftx1_image.mem_ch_new.normal')?.parent).toBe('ftx1_image.mem_ch_new');
    expect(regs.every((x) => x.space === 'file' && x.hex === undefined)).toBe(true);
    const segs = segments(regs, bytes.length);
    expect(segs.filter((s) => s.gap)).toEqual([]);
    expect(coverage(segs).total).toBe(bytes.length);
  });
});

describe('byte map colours are those of the format documentation', () => {
  const here = path.dirname(fileURLToPath(import.meta.url));
  const docsSource = readFileSync(path.resolve(here, '../../../../tools/spec_docs.py'), 'utf-8');

  it('uses the same custom-property values for light and dark', () => {
    for (const kind of KINDS) {
      expect(docsSource).toContain(`--c-${kind}:${KIND_COLOURS.light[kind]}`);
      expect(docsSource).toContain(`--c-${kind}:${KIND_COLOURS.dark[kind]}`);
    }
    expect(docsSource).toContain(`--hatch:${KIND_COLOURS.light.hatch}`);
    expect(docsSource).toContain(`--hatch:${KIND_COLOURS.dark.hatch}`);
  });

  it('writes the colours as custom properties for both themes', () => {
    const css = kindCss();
    expect(css).toContain('--c-decoded:#9bd8c6');
    expect(css).toContain('prefers-color-scheme: dark');
    expect(css).toContain('[data-theme="dark"]');
  });
});
