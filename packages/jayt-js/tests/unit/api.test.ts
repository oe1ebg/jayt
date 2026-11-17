// Unit tier: every function on tiny synthetic inputs (a zero FTX-1 image, hand-written documents). No fixture files.
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import * as jayt from '../../src/index.js';
import { JaytError } from '../../src/index.js';
import type { RadioDocument } from '../../src/index.js';

const image = (): Uint8Array => new Uint8Array(129_011);
const text = (s: string): Uint8Array => new TextEncoder().encode(s);

/** A small hand-written document; the generated type is wide, the functions only need the keys the tests use. */
const doc = (): RadioDocument =>
  ({
    radio: 'FTX-1',
    channels: [{ slot: 1, number: 1, name: 'ONE' }],
    settings: { apo: 3 },
  }) as unknown as RadioDocument;

function thrown(f: () => unknown): JaytError {
  try {
    f();
  } catch (e) {
    expect(e).toBeInstanceOf(JaytError);
    return e as JaytError;
  }
  throw new Error('did not throw');
}

describe('files', () => {
  it('detect, check and info of a zero image', () => {
    const d = jayt.detect(image());
    expect(d).toMatchObject({ format: 'ftx1_image', radio: 'FTX-1', size: 129_011 });
    expect(d.notes).toEqual([]);
    const c = jayt.check(image());
    expect(c.format).toBe('ftx1_image');
    expect(Array.isArray(c.findings)).toBe(true);
    expect(typeof c.ok).toBe('boolean');
    expect(typeof jayt.info(image())).toBe('object');
  });

  it('strict check fails on any finding', () => {
    const bytes = image();
    bytes[100] = 0x55;
    const lax = jayt.check(bytes);
    const strict = jayt.check(bytes, { strict: true });
    expect(lax.ok).toBe(lax.findings.every((f) => f.severity !== 'error'));
    expect(strict.ok).toBe(strict.findings.length === 0);
  });

  it('exports and builds back byte for byte', () => {
    const lossless = jayt.exportDocument(image(), { lossless: true, country: 'US' });
    expect(lossless.radio).toBe('FTX-1');
    expect(jayt.exportDocument(image()).radio).toBe('FTX-1');
    const built = jayt.build(lossless, { to: 'ftx1_image' });
    expect(built.data).toEqual(image());
    expect(built.errors).toBe(0);
    expect(built.notes.length).toBeGreaterThan(0);
    expect(built.data).toBeInstanceOf(Uint8Array);
    expect(jayt.build(lossless).data).toEqual(image());
  });

  it('`export` is the same function as exportDocument', () => {
    expect(jayt.export).toBe(jayt.exportDocument);
  });

  it('diff and dump', () => {
    const b = image();
    b[200] = 7;
    expect(jayt.diff(image(), b).differs).toBe(true);
    expect(jayt.diff(image(), image()).differs).toBe(false);
    expect(thrown(() => jayt.dump(image(), 'no.such.region')).kind).toBe('request');
    expect(thrown(() => jayt.dump(image(), 'no.such.region', { decoded: true }))).toBeInstanceOf(JaytError);
  });

  it('regions lists the tiling with parents and spaces', () => {
    const r = jayt.regions(image());
    expect(r.length).toBeGreaterThan(5);
    const home = r.find((x) => x.key === 'ftx1_image.home');
    expect(home).toMatchObject({ space: 'file', parent: null, kind: expect.any(String) });
    expect(home?.size).toBeGreaterThan(0);
    const normal = r.find((x) => x.key === 'ftx1_image.mem_ch_new.normal');
    expect(normal?.parent).toBe('ftx1_image.mem_ch_new');
    expect(thrown(() => jayt.regions(new Uint8Array([0, 1, 2]))).kind).toBe('unknown_format');
    expect(thrown(() => jayt.regions('x' as unknown as Uint8Array)).kind).toBe('request');
  });

  it('convert gives the other radio and can build its file', () => {
    const fragment = { radio: 'FTX-1', channels: [] } as unknown as RadioDocument;
    const c = jayt.convert(fragment, 'FT-3185');
    expect(c.document.radio).toBe('FT-3185');
    expect(c.file).toBeUndefined();
    const built = jayt.convert(fragment, 'FT-3185', { to: 'ft3185_image', region: 'USA' });
    expect(built.file?.data.length ?? 0).toBeGreaterThan(0);
    expect(built.file?.errors).toBe(0);
    // a template is a document or the bytes of a file
    const notFt3185 = { radio: 'FTX-1' } as unknown as RadioDocument;
    expect(thrown(() => jayt.convert(fragment, 'FT-3185', { template: notFt3185 })).kind).toBe('document');
    expect(thrown(() => jayt.convert(fragment, 'FT-3185', { template: text('{"radio": "FTX-1"}') })).kind).toBe('document');
    expect(thrown(() => jayt.convert(fragment, 'FT-3185', { template: Uint8Array.of(1, 2, 3) })).kind).toBe(
      'unknown_format',
    );
  });
});

describe('errors', () => {
  it('a parse error carries kind, offset and region; other errors have none', () => {
    const e = thrown(() => jayt.detect(new Uint8Array(3)));
    expect(e).toMatchObject({ name: 'JaytError', kind: 'unknown_format', offset: undefined, region: undefined });
    expect(e.message).toMatch(/not a recognised file/);
    // a document with a bad radio key is a document error
    expect(thrown(() => jayt.build({} as unknown as RadioDocument)).kind).toBe('document');
  });

  it('the builder refuses a value outside its enum as a document error', () => {
    const edited = jayt.channelsSet(jayt.exportDocument(image(), { lossless: true }), 5, { mode: 'NOPE' });
    const e = thrown(() => jayt.build(edited.document, { to: 'ftx1_image' }));
    expect(e.kind).toBe('document');
    expect(e.message).toMatch(/not in enum/);
  });

  it('wrong argument types are request errors', () => {
    expect(thrown(() => jayt.detect('x' as unknown as Uint8Array)).kind).toBe('request');
    expect(thrown(() => jayt.check([1] as unknown as Uint8Array)).kind).toBe('request');
    expect(thrown(() => jayt.build(doc(), { template: 'x' as unknown as Uint8Array })).kind).toBe('request');
    expect(thrown(() => jayt.dictLookup(5 as unknown as string)).kind).toBe('request');
    expect(thrown(() => jayt.documentFromYaml(5 as unknown as string)).kind).toBe('request');
    expect(thrown(() => jayt.channelsGet(5 as unknown as RadioDocument)).kind).toBe('request');
    expect(thrown(() => jayt.channelsSet(doc(), 1.5, { name: 'X' })).kind).toBe('request');
    expect(thrown(() => jayt.channelsSet(doc(), 1, 'x' as unknown as Record<string, unknown>)).kind).toBe('request');
    expect(thrown(() => jayt.channelsDelete(doc(), 5 as unknown as number[])).kind).toBe('request');
    expect(thrown(() => jayt.exportDocument(image(), { country: 'Atlantis' })).kind).toBe('document');
  });
});

describe('documents', () => {
  it('YAML round trip', () => {
    const d = doc();
    const yaml = jayt.documentToYaml(d);
    expect(yaml).toContain('radio: FTX-1');
    expect(jayt.documentFromYaml(yaml)).toEqual(d);
    expect(thrown(() => jayt.documentFromYaml('a: [')).kind).toBe('document');
  });

  it('channel edits return a new document and leave the input alone', () => {
    const d = doc();
    expect(jayt.channelsGet(d)).toMatchObject({ radio: 'FTX-1', list: 'channels', count: 1 });
    expect(jayt.channelsGet(d, { list: 'channels', slots: [1] }).count).toBe(1);
    expect(thrown(() => jayt.channelsGet(d, { slots: [9] })).kind).toBe('request');
    const set = jayt.channelsSet(d, 1, { name: 'TWO' });
    expect(set).toMatchObject({ created: false, slot: 1 });
    expect((set.document as unknown as { channels: { name: string }[] }).channels[0]?.name).toBe('TWO');
    expect((d as unknown as { channels: { name: string }[] }).channels[0]?.name).toBe('ONE');
    expect(thrown(() => jayt.channelsSet(d, 1, { slot: 4 })).kind).toBe('request');
    const gone = jayt.channelsDelete(d, [1]);
    expect(gone.removed).toBe(1);
    expect((gone.document as unknown as { channels: unknown[] }).channels).toEqual([]);
    expect(thrown(() => jayt.channelsDelete(d, [5])).kind).toBe('request');
  });

  it('channelLists names the lists of a radio from the schema, channels_* edit all of them', () => {
    const ftx1 = jayt.channelLists('ftx1');
    expect(ftx1.radio).toBe('FTX-1');
    const get = (n: string) => ftx1.lists.find((l) => l.list === n);
    expect(get('channels')).toMatchObject({ address: 'slot', create: true, delete: true, fixed_size: null });
    expect(get('pms')).toMatchObject({ address: 'slot', create: false, delete: true });
    expect(get('home')).toMatchObject({ address: 'index', delete: false });
    expect(get('band_stack.vfo_a')).toMatchObject({ address: 'index', fixed_size: 45, delete: false });
    expect(get('qmb')?.fixed_size).toBe(10);
    const wx = jayt.channelLists('ft3185').lists.find((l) => l.list === 'special.wx');
    expect(wx).toMatchObject({ address: 'position', fixed_size: 10, delete: false });
    expect(thrown(() => jayt.channelLists('FTX-1' as never)).kind).toBe('request');

    const d = { radio: 'FTX-1', vfo: [{ index: 0, name: 'A' }, { index: 1, name: 'B' }] } as unknown as RadioDocument;
    const vfo = jayt.channelsGet(d, { list: 'vfo' });
    expect(vfo.count).toBe(2);
    const set = jayt.channelsSet(d, 1, { name: 'VFOB' }, { list: 'vfo' });
    expect(set).toMatchObject({ list: 'vfo', slot: 1, created: false, changed: ['name'] });
    expect(jayt.channelsGet(set.document, { list: 'vfo', slots: [1] }).entries[0]).toMatchObject({ name: 'VFOB' });
    const refused = thrown(() => jayt.channelsDelete(d, [0], { list: 'vfo' }));
    expect(refused.kind).toBe('request');
    expect(refused.message).toContain('cannot be removed');
    expect(thrown(() => jayt.channelsSet(d, 0, { index: 3 }, { list: 'vfo' })).kind).toBe('request');
    expect(thrown(() => jayt.channelsGet(d, { list: 'bogus' })).message).toContain('band_stack.vfo_a');
  });

  it('setting edits return a new document', () => {
    const d = doc();
    expect(jayt.settingsGet(d, { setting: 'apo' }).value).toBe(3);
    expect(typeof jayt.settingsGet(d).value).toBe('object');
    expect(thrown(() => jayt.settingsGet(d, { setting: 'nope' })).kind).toBe('request');
    const set = jayt.settingsSet(d, 'apo', 5);
    expect(set).toMatchObject({ old: 3, new: 5 });
    expect((set.document as unknown as { settings: { apo: number } }).settings.apo).toBe(5);
    expect((d as unknown as { settings: { apo: number } }).settings.apo).toBe(3);
    expect(thrown(() => jayt.settingsSet(d, 'apo', 'x')).kind).toBe('request');
  });
});

describe('the spec', () => {
  it('version and lookups', () => {
    expect(jayt.specVersion().spec_version).toMatch(/^\d+\.\d+\.\d+$/);
    const l = jayt.dictLookup('FA');
    expect(l.count).toBe(l.entries.length);
    expect(jayt.dictLookup('FA', { limit: 1 }).count).toBeLessThanOrEqual(1);
    expect(thrown(() => jayt.dictLookup(' ')).kind).toBe('request');
    const s = jayt.dictSearch('frequency', { limit: 2 });
    expect(s.shown).toBeLessThanOrEqual(2);
    expect(s.total).toBeGreaterThanOrEqual(s.shown);
    expect(thrown(() => jayt.dictSearch('')).kind).toBe('request');
    expect(typeof jayt.catDescribe('FA')).toBe('object');
    expect(thrown(() => jayt.catDescribe('FA', { radio: 'IC-7300' })).kind).toBe('request');
    expect(typeof jayt.tones()).toBe('object');
    expect(typeof jayt.tones({ radio: 'FT-3185' })).toBe('object');
    expect(thrown(() => jayt.tones({ radio: 'x' })).kind).toBe('request');
  });

  it('link settings of both radios', () => {
    expect(jayt.linkSettings('ftx1')).toMatchObject({ default_baud: 38400, data_bits: 8, parity: 'none', assert_dtr_rts: false });
    expect(jayt.linkSettings('ft3185')).toMatchObject({ default_baud: 115200, stop_bits: 2, assert_dtr_rts: true });
    expect(thrown(() => jayt.linkSettings('ic7300' as 'ftx1')).kind).toBe('request');
  });

  it('usb ids of both radios are those of the protocol dictionaries', () => {
    const dir = path.join(path.dirname(fileURLToPath(import.meta.url)), '../../../../spec/dictionary');
    for (const radio of ['ftx1', 'ft3185'] as const) {
      const t = (JSON.parse(readFileSync(path.join(dir, `protocol_${radio}.json`), 'utf-8')) as {
        link: { transport: { vid: string; pid: string } };
      }).link.transport;
      expect(jayt.linkSettings(radio).usb_ids).toEqual({ vid: parseInt(t.vid, 16), pid: parseInt(t.pid, 16) });
    }
  });
});
