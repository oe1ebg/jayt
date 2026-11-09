// Unit tests of the session: open by content, the edits through the radio document, undo/redo, export/import, build,
// convert, diff, bytes, and the radio side over a fake platform. Inputs are synthetic (tests/support/samples.ts).
import { documentFromYaml } from 'jayt';
import type { ClassifiedPort } from 'jayt';
import { describe, expect, it } from 'vitest';
import { asRec, getPath } from '../../src/doc.js';
import { chosenPort, offeredPorts, progressText, readFromRadio } from '../../src/radio.js';
import { createSession, loadSource } from '../../src/session.js';
import type { Platform } from '../../src/platform.js';
import { fakePlatform, ft3185Image, ftx1Image } from '../support/samples.js';

const enc = (s: string) => new TextEncoder().encode(s);

function opened(bytes = ftx1Image(), name = 'demo.bin') {
  const s = createSession();
  expect(s.open(name, bytes)).toBe(true);
  return s;
}

describe('open', () => {
  it('opens a file by content and keeps its check first', () => {
    const s = opened();
    expect(s.state.source?.detected?.format).toBe('ftx1_image');
    expect(s.state.source?.kind).toBe('file');
    expect(s.state.inputReport?.format).toBe('ftx1_image');
    expect(s.state.report).toBe(s.state.inputReport);
    expect(s.radio).toBe('FTX-1');
    expect(s.format).toBe('ftx1_image');
    expect(s.hasUnknownHex()).toBe(true);
    expect(s.state.dirty).toBe(false);
  });

  it('keeps the RadioCountry it was opened with for a revert and a build', () => {
    const s = createSession();
    expect(s.open('demo.bin', ftx1Image(), { country: ' US ' })).toBe(true);
    expect(s.state.country).toBe('US');
    s.setChannel('channels', 1, { name: 'X' });
    expect(s.revert()).toBe(true);
    expect(s.state.country).toBe('US');
    expect(s.open('demo.bin', ftx1Image())).toBe(true);
    expect(s.state.country).toBe('');
  });

  it('opens a radio document given as text, JSON or YAML', () => {
    const s = createSession();
    expect(s.open('doc.yaml', enc('radio: FTX-1\nchannels: []\n'))).toBe(true);
    expect(s.state.source?.kind).toBe('document');
    expect(s.state.source?.detected).toBeNull();
    expect(s.radio).toBe('FTX-1');
    expect(s.byteMap().ok).toBe(false);
    expect(s.open('doc.json', enc('{"radio":"FT-3185"}'))).toBe(true);
    expect(s.radio).toBe('FT-3185');
  });

  it('reports what it cannot open and keeps the previous file', () => {
    const s = opened();
    expect(s.open('junk.bin', new Uint8Array([1, 2, 3]))).toBe(false);
    expect(s.state.error).toMatch(/junk\.bin/);
    expect(s.state.source?.name).toBe('demo.bin');
    expect(s.open('note.txt', enc('hello there, this is no document'))).toBe(false);
    expect(s.state.error).toMatch(/not a known file/);
    s.clearError();
    expect(s.state.error).toBeNull();
    expect(loadSource('x', new Uint8Array(0)).ok).toBe(false);
  });

  it('opens through the platform and closes', async () => {
    const p = fakePlatform();
    const s = createSession();
    expect(await s.openWith(p)).toBe(false); // the user cancels
    p.next.push({ name: 'a.bin', bytes: ftx1Image() });
    expect(await s.openWith(p)).toBe(true);
    s.close();
    expect(s.state.source).toBeNull();
    expect(s.radio).toBeNull();
    expect(s.format).toBeUndefined();
    expect(s.hasUnknownHex()).toBe(false);
  });
});

describe('edits go through the radio document', () => {
  it('creates, changes and deletes a channel, checks after every edit, and undoes', () => {
    const s = opened();
    expect(s.setChannel('channels', 5, { name: 'TEST', freq_hz: 145500000 })).toBe(true);
    expect(s.state.dirty).toBe(true);
    expect(s.state.log.at(-1)).toMatch(/created channels slot 5/);
    const entries = getPath(s.state.document, 'channels') as Array<Record<string, unknown>>;
    expect(entries.find((e) => e['slot'] === 5)?.['name']).toBe('TEST');
    // the opened input is untouched
    expect(getPath(s.state.source, 'kind')).toBe('file');
    expect(s.state.report).not.toBe(s.state.inputReport);

    expect(s.setChannel('channels', 5, { name: 'TWO' })).toBe(true);
    expect(s.state.log.at(-1)).toMatch(/name/);
    expect(s.setChannel('channels', 5, { name: 'TWO' })).toBe(true); // no change: no new edit
    expect(s.state.log).toHaveLength(2);

    expect(s.deleteChannels('channels', [5])).toBe(true);
    expect((getPath(s.state.document, 'channels') as unknown[]).length).toBe(0);
    expect(s.deleteChannels('channels', [5])).toBe(false);
    expect(s.state.error).toMatch(/no entry/);

    expect(s.undo()).toBe(true);
    expect((getPath(s.state.document, 'channels') as unknown[]).length).toBe(1);
    expect(s.state.canRedo).toBe(true);
    expect(s.redo()).toBe(true);
    expect((getPath(s.state.document, 'channels') as unknown[]).length).toBe(0);
    expect(s.redo()).toBe(false);
    while (s.undo());
    expect(s.state.dirty).toBe(false);
    expect(s.undo()).toBe(false);
  });

  it('shows the core refusing a bad value, without changing the document', () => {
    const s = opened();
    const before = s.state.document;
    expect(s.setChannel('channels', 1, { freq_hz: 'fast' })).toBe(false);
    expect(s.state.error).toMatch(/freq_hz/);
    expect(s.state.document).toBe(before);
  });

  it('sets a setting and refuses an unknown one', () => {
    const s = opened(ft3185Image(), 'ft.bin');
    expect(s.setSetting('apo', '3.0H')).toBe(true);
    expect(getPath(s.state.document, 'settings.apo')).toBe('3.0H');
    expect(s.state.log.at(-1)).toMatch(/apo/);
    expect(s.setSetting('apo', '3.0H')).toBe(true); // same value: nothing to record
    expect(s.state.log).toHaveLength(1);
    expect(s.setSetting('no.such.setting', 1)).toBe(false);
    expect(s.state.error).not.toBeNull();
    expect(s.revert()).toBe(true);
    expect(getPath(s.state.document, 'settings.apo')).not.toBe('3.0H');
    expect(s.state.dirty).toBe(false);
  });

  it('edits the lists of fixed structure in place and refuses to remove from them', () => {
    const s = opened(ft3185Image());
    const lists = s.lists();
    expect(lists.map((l) => l.list).sort()).toEqual(['channels', 'home', 'pmg.channels', 'pms', 'special.wx', 'vfo']);
    expect(lists.find((l) => l.list === 'home')).toMatchObject({ address: 'index', delete: false, create: false });
    expect(s.setChannel('special.wx', 4, { name: 'WXFIVE' })).toBe(true);
    expect(s.state.log.at(-1)).toMatch(/special\.wx slot 4: name/);
    expect((getPath(s.state.document, 'special.wx') as Array<Record<string, unknown>>)[4]?.['name']).toBe('WXFIVE');
    expect(s.setChannel('pmg.channels', 2, { freq_hz: 145500000 })).toBe(true);
    expect(s.setChannel('home', 0, { freq_hz: 145500000 })).toBe(true);
    const before = s.state.log.length;
    expect(s.deleteChannels('home', [0])).toBe(false);
    expect(s.state.error).toMatch(/cannot be removed/);
    expect(s.setChannel('home', 3, { freq_hz: 1 })).toBe(false); // an index that does not exist is not created
    expect(s.state.log).toHaveLength(before);
    expect(s.undo()).toBe(true);
    expect(opened().lists().map((l) => l.list)).toContain('band_stack.vfo_a');
    expect(createSession().lists()).toEqual([]);
  });

  it('refuses every edit when nothing is open', () => {
    const s = createSession();
    expect(s.setChannel('channels', 1, {})).toBe(false);
    expect(s.state.error).toMatch(/no file is open/);
    expect(s.deleteChannels('pms', [1])).toBe(false);
    expect(s.setSetting('x', 1)).toBe(false);
    expect(s.importText('radio: FTX-1')).toBe(false);
    expect(s.revert()).toBe(false);
    expect(s.build().ok).toBe(false);
    expect(s.convert().ok).toBe(false);
    expect(s.setSecond('a', ftx1Image())).toBe(false);
    expect(s.diffWithBuilt()).toBe(false);
    expect(s.documentText('json').ok).toBe(false);
    expect(s.adoptConversion()).toBe(false);
  });
});

describe('export and import', () => {
  it('exports JSON and YAML that read back as the same document', () => {
    const s = opened();
    s.setChannel('channels', 2, { name: 'ROUND' });
    const json = s.documentText('json');
    const yaml = s.documentText('yaml');
    expect(json.ok && yaml.ok).toBe(true);
    if (!json.ok || !yaml.ok) return;
    expect(documentFromYaml(json.value)).toEqual(s.state.document);
    expect(documentFromYaml(yaml.value)).toEqual(s.state.document);
  });

  it('leaves out unknown_hex on request', () => {
    const s = opened();
    const withHex = s.documentText('json', true);
    const without = s.documentText('json', false);
    if (!withHex.ok || !without.ok) throw new Error('export failed');
    expect(withHex.value).toContain('unknown_hex');
    expect(without.value).not.toContain('unknown_hex');
  });

  it('saves through the platform under a suggested name', async () => {
    const p = fakePlatform();
    const s = opened(ftx1Image(), 'my radio.bin');
    expect(await s.saveDocument(p, 'json')).toBe(true);
    expect(await s.saveDocument(p, 'yaml', false)).toBe(true);
    expect(p.saved.map((x) => [x.name, x.mime])).toEqual([
      ['my radio.json', 'application/json'],
      ['my radio.yaml', 'application/yaml'],
    ]);
  });

  it('imports an edited document, undoably, and refuses a broken one', () => {
    const s = opened();
    const text = s.documentText('yaml');
    if (!text.ok) throw new Error('export failed');
    const edited = text.value.replace('channels: []', 'channels:\n- slot: 3\n  name: VIA\n  freq_hz: 145500000');
    expect(edited).not.toBe(text.value);
    expect(s.importText(edited, 'edited.yaml')).toBe(true);
    expect(s.state.log.at(-1)).toBe('imported edited.yaml');
    expect(s.state.dirty).toBe(true);
    expect(s.undo()).toBe(true);
    expect(s.importText('radio: [unterminated')).toBe(false);
    expect(s.state.error).toMatch(/imported document/);
  });

  it('imports through the platform', async () => {
    const p = fakePlatform();
    const s = opened();
    expect(await s.importWith(p)).toBe(false);
    p.next.push({ name: 'x.json', bytes: enc(JSON.stringify(s.state.document)) });
    expect(await s.importWith(p)).toBe(true);
  });
});

describe('build', () => {
  it('builds the file from the edited document with the opened file as template', async () => {
    const p = fakePlatform();
    const s = opened(ft3185Image(), 'ft.bin');
    s.setSetting('apo', '5.0H');
    const r = s.build();
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.value.errors).toBe(0);
    expect(r.value.bytes).toBe(r.value.data.length);
    expect(s.state.built?.name).toBe('ft.edited.bin');
    expect(await s.saveBuilt(p)).toBe(true);
    expect(p.saved[0]?.name).toBe('ft.edited.bin');
    // an unchanged document builds the opened file back, byte for byte
    s.revert();
    const same = s.build();
    expect(same.ok && Buffer.from(same.value.data).equals(Buffer.from(ft3185Image()))).toBe(true);
  });

  it('says so when there is nothing to save or the core refuses', async () => {
    const s = opened();
    expect(await s.saveBuilt(fakePlatform())).toBe(false);
    expect(s.state.error).toMatch(/build the file first/);
    const doc = createSession();
    expect(doc.open('d.yaml', enc('radio: FTX-1\n'))).toBe(true);
    const r = doc.build(); // no template, no format: the core says what is missing
    expect(r.ok).toBe(false);
    expect(doc.state.error).not.toBeNull();
  });
});

describe('diff', () => {
  it('compares the opened file with a second one and with the built edits', () => {
    const s = opened(ft3185Image(), 'a.bin');
    const other = createSession();
    other.open('b.bin', ft3185Image());
    other.setSetting('apo', '8.0H');
    const built = other.build();
    if (!built.ok) throw new Error('build failed');
    expect(s.setSecond('b.bin', built.value.data)).toBe(true);
    expect(s.state.diff?.differs).toBe(true);
    expect(s.state.diff?.named.some((d) => d.path.includes('apo'))).toBe(true);
    expect(s.state.diffLabel).toBe('a.bin ↔ b.bin');

    s.setSetting('apo', '8.0H');
    expect(s.diffWithBuilt()).toBe(true);
    expect(s.state.second).toBeNull();
    expect(s.state.diff?.differs).toBe(true);
  });

  it('refuses a second file that is no codeplug, and a document as the first', async () => {
    const s = opened();
    expect(s.setSecond('x', new Uint8Array(4))).toBe(false);
    const d = createSession();
    d.open('d.yaml', enc('radio: FTX-1\n'));
    expect(d.setSecond('x', ftx1Image())).toBe(false);
    const p = fakePlatform();
    expect(await s.openSecondWith(p)).toBe(false);
    p.next.push({ name: 'same.bin', bytes: ftx1Image() });
    expect(await s.openSecondWith(p)).toBe(true);
    expect(s.state.diff?.differs).toBe(false);
  });
});

describe('convert', () => {
  it('converts to the other radio with its notes, saves, and continues with the result', async () => {
    const p = fakePlatform();
    const s = opened(ftx1Image(), 'ftx.bin');
    const r = s.convert({ region: 'USA' });
    expect(r.ok).toBe(true);
    expect(s.state.conversion?.to).toBe('FT-3185');
    expect(asRec(s.state.conversion!.result.document)['radio']).toBe('FT-3185');
    expect(await s.saveConverted(p, 'json')).toBe(true);
    expect(await s.saveConverted(p, 'yaml')).toBe(true);
    expect(p.saved.map((x) => x.name)).toEqual(['ftx.ft-3185.json', 'ftx.ft-3185.yaml']);
    expect(await s.saveConverted(p, 'file')).toBe(false);
    expect(s.state.error).toMatch(/no converted file/);
    expect(s.adoptConversion()).toBe(true);
    expect(s.radio).toBe('FT-3185');
    expect(s.state.conversion).toBeNull();
    expect(s.undo()).toBe(true);
    expect(s.radio).toBe('FTX-1');
  });

  it('builds the converted file when a format and region are given, and merges a template of the target radio', async () => {
    const p = fakePlatform();
    const s = opened(ftx1Image(), 'ftx.bin');
    const r = s.convert({ region: 'USA', to: 'ft3185_image' });
    expect(r.ok).toBe(true);
    expect(s.state.conversion?.result.file?.bytes).toBeGreaterThan(0);
    expect(await s.saveConverted(p, 'file')).toBe(true);
    expect(p.saved[0]?.name).toBe('ftx.ft-3185');

    expect(s.setTemplate('junk', new Uint8Array(3))).toBe(false);
    expect(s.setTemplate('ft.bin', ft3185Image())).toBe(true);
    expect(s.state.template?.name).toBe('ft.bin');
    expect(s.convert().ok).toBe(true); // the template supplies the FT-3185 side: no region needed
    s.clearTemplate();
    expect(s.state.template).toBeNull();
    expect(s.convert({ region: 'Nowhere' }).ok).toBe(false);
  });

  it('refuses to save a conversion before there is one', async () => {
    const s = opened();
    expect(await s.saveConverted(fakePlatform(), 'json')).toBe(false);
  });
});

describe('byte map', () => {
  it('is computed once for the opened file and is not changed by edits', () => {
    const s = opened();
    const a = s.byteMap();
    expect(a.ok).toBe(true);
    s.setChannel('channels', 1, { name: 'X' });
    const b = s.byteMap();
    if (!a.ok || !b.ok) throw new Error('no map');
    expect(b.value).toBe(a.value);
    expect(b.value[0]?.coverage.total).toBe(ftx1Image().length);
    expect(b.value[0]?.bytes).toBe(s.state.source?.bytes);
  });
});

describe('radio side', () => {
  const noRadio: Platform = fakePlatform();

  it('has nothing to offer on a host without a radio', async () => {
    expect((await offeredPorts(noRadio)).ok).toBe(false);
    expect((await readFromRadio(noRadio, 'p', 'ftx1')).ok).toBe(false);
  });

  it('offers only the ports worth offering and opens what a read returns', async () => {
    const p: Platform = {
      ...fakePlatform(),
      radio: {
        async listPorts() {
          return [
            { name: '/dev/cu.example', kind: 'usb', vid: 4292, pid: 60016, interface: 0 },
            { name: '/dev/cu.other', kind: 'unknown' },
          ];
        },
        async identify() {
          return {};
        },
        async read(request, onProgress) {
          onProgress({ type: 'progress', phase: 'image', unit: 'blocks', done: 1, total: 4 });
          if (request.port === 'bad') throw new Error('port went away');
          return { image: ftx1Image(), details: {} };
        },
      },
    };
    const ports = await offeredPorts(p);
    expect(ports.ok).toBe(true);
    if (ports.ok) expect(ports.value.every((x: ClassifiedPort) => x.offered)).toBe(true);
    const seen: string[] = [];
    const r = await readFromRadio(p, 'good', 'ftx1', (t) => seen.push(t));
    expect(r.ok).toBe(true);
    expect(seen).toEqual(['image: 1 of 4 blocks 25 %']);
    const s = createSession();
    if (r.ok) expect(s.open(r.value.name, r.value.bytes)).toBe(true);
    const bad = await readFromRadio(p, 'bad', 'ftx1');
    expect(bad).toEqual({ ok: false, error: 'port went away' });
    expect(progressText({ type: 'progress', phase: 'x', unit: 'u', done: 0, total: 0 })).toBe('x: 0 of 0 u');
  });

  it('lets the user choose a port in a host dialog, passes the read options on and refuses a read without an image', async () => {
    const requests: unknown[] = [];
    let image: Uint8Array | null = ftx1Image();
    const dialog: Platform = {
      ...fakePlatform(),
      radio: {
        async choosePort() {
          return { name: 'web-serial-1', kind: 'usb', vid: 0x10c4, pid: 0xea70 };
        },
        async listPorts() {
          return [];
        },
        async identify() {
          return {};
        },
        async read(request) {
          requests.push(request);
          return { image, details: {} };
        },
      },
    };
    const chosen = await chosenPort(dialog);
    expect(chosen.ok && chosen.value?.radio).toBe('ftx1');
    expect((await readFromRadio(dialog, 'web-serial-1', 'ftx1', undefined, { baud: 'auto' })).ok).toBe(true);
    expect(requests).toEqual([{ port: 'web-serial-1', radio: 'ftx1', baud: 'auto' }]);
    image = null;
    expect(await readFromRadio(dialog, 'web-serial-1', 'ftx1')).toEqual({ ok: false, error: 'this read produced no image' });
    // cancel, no dialog, a failing dialog
    const cancelled: Platform = { ...dialog, radio: { ...dialog.radio!, async choosePort() { return null; } } };
    expect(await chosenPort(cancelled)).toEqual({ ok: true, value: null });
    expect((await chosenPort(fakePlatform())).ok).toBe(false);
    const failing: Platform = { ...dialog, radio: { ...dialog.radio!, async choosePort() { throw new Error('denied'); } } };
    expect(await chosenPort(failing)).toEqual({ ok: false, error: 'denied' });
  });

  it('reports a failing port listing', async () => {
    const p: Platform = {
      ...fakePlatform(),
      radio: {
        async listPorts() {
          throw new Error('no permission');
        },
        async identify() {
          return {};
        },
        async read() {
          throw new Error('unused');
        },
      },
    };
    expect(await offeredPorts(p)).toEqual({ ok: false, error: 'no permission' });
  });

  it('cannot express a write: the interfaces have no such member', () => {
    const p = fakePlatform();
    expect(Object.keys(p).filter((k) => /write|send|flash/i.test(k))).toEqual([]);
  });
});
