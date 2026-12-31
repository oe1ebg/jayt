// Integration tier: the R15 flow driven through the logic layer for every fixture of conformance/files.
// open -> check findings first -> the document the core gives -> edit one channel and one setting (through jayt) -> export ->
// the core reports the expected document (re-import equals; the file built from the edit reads back as the edited document)
// -> diff -> convert. The same session the components use, without a DOM.
import { channelLists, check, documentFromYaml, exportDocument } from 'jayt';
import type { RadioDocument } from 'jayt';
import { describe, expect, it } from 'vitest';
import { addressOf, categories } from '../../src/channels.js';
import { asRec, getPath, radioOf } from '../../src/doc.js';
import type { Rec } from '../../src/doc.js';
import { createSession } from '../../src/session.js';
import { buildForm, coerceInput, isRawEnum, regionsFor } from '../../src/settingsForm.js';
import type { FieldDef } from '../../src/settingsForm.js';
import { buildCountry, byteFixtures, exportCountry, readBytes, readJson, stem } from '../support/conformance.js';
import { fakePlatform } from '../support/samples.js';

const fixtures = byteFixtures('files');
/** The categories (by radio and id) that some fixture's edit exercised: every editable list is covered by the end. */
const edited_categories = new Set<string>();

/**
 * What an edit is expected to keep: the document without `source` (size and checksum change with an edit), `vendor`
 * (the vendor programs' own bookkeeping, never edited here) and `unknown_hex`.
 */
function edited(doc: RadioDocument): Rec {
  const copy: Rec = JSON.parse(JSON.stringify(doc));
  for (const k of ['source', 'vendor', 'unknown_hex']) delete copy[k];
  return copy;
}

/** The fixtures with check errors are the ones that show the findings; building them needs `force`. */
function hasErrors(report: { findings: Array<{ severity: string }> } | null): boolean {
  return report?.findings.some((f) => f.severity === 'error') ?? false;
}

/** A value for the first setting of the form that can be changed: another one of an enum, or a neighbour inside the range. */
function pickSetting(doc: RadioDocument): { path: string; value: string | number } | null {
  const form = buildForm(doc, radioOf(doc));
  for (const g of form.groups)
    for (const sg of g.subgroups)
      for (const f of sg.fields) {
        const def: FieldDef = f.def;
        const candidates: string[] =
          def.type === 'enum'
            ? (def.values ?? []).map(String)
            : def.type === 'int' || def.type === 'code'
              ? [String((def.min ?? 0) + (def.step ?? 1)), String(def.min ?? 0)]
              : [];
        for (const c of candidates) {
          const coerced = coerceInput(def, c);
          if (coerced.ok && coerced.value !== f.value) return { path: def.path, value: coerced.value };
        }
      }
  return null;
}

describe('R15 flow over conformance/files', () => {
  it('has the corpus', () => {
    expect(fixtures.length).toBe(49);
  });

  describe.each(fixtures)('%s', (name) => {
    const bytes = readBytes('files', name);
    const country = exportCountry(name);
    const info = readJson<{ format: string; radio: string }>('files', `${stem(name)}.info.json`);
    const expected = readJson<RadioDocument>('files', `${stem(name)}.lossless.json`);

    it('opens by content, with the findings of check first, and shows the document the core reports', () => {
      const s = createSession();
      expect(s.open(name, bytes, country ? { country } : {})).toBe(true);
      expect(s.state.source?.detected?.format).toBe(info.format);
      expect(s.radio).toBe(info.radio);
      expect(s.state.inputReport).toEqual(check(bytes));
      expect(s.state.document).toEqual(expected);
      expect(s.state.dirty).toBe(false);
    });

    it('draws a gap-free byte map with coverage', () => {
      const s = createSession();
      s.open(name, bytes, country ? { country } : {});
      const map = s.byteMap();
      expect(map.ok).toBe(true);
      if (!map.ok) return;
      expect(map.value[0]?.id).toBe('file');
      expect(map.value[0]?.coverage.total).toBe(bytes.length);
      for (const space of map.value) {
        // every byte of every map is in a region of the tiling, and the legend adds up to the size of the map
        expect(space.segments.filter((x) => x.gap), space.id).toEqual([]);
        expect(space.coverage.total, space.id).toBe(space.size);
        expect(space.coverage.understood, space.id).toBeGreaterThan(0);
        expect(space.bytes.length).toBe(space.size);
      }
    });

    it('edits a channel and a setting, exports, and the core reports the edited document', () => {
      const s = createSession();
      s.open(name, bytes, country ? { country } : {});
      const before = asRec(s.state.document!);
      const edits: string[] = [];

      // one channel: change the name of the first memory channel, or create one when the list is empty
      const channels = categories(s.state.document!, s.lists()).find((c) => c.id === 'channels');
      if (channels) {
        const first = channels.entries[0];
        if (first) {
          const slot = first['slot'] as number;
          expect(s.setChannel('channels', slot, { name: 'EDIT' })).toBe(true);
          const after = getPath(s.state.document, 'channels') as Rec[];
          expect(after.find((e) => e['slot'] === slot)?.['name']).toBe('EDIT');
        } else {
          expect(s.setChannel('channels', 7, { name: 'NEW', freq_hz: 145500000 })).toBe(true);
          const after = getPath(s.state.document, 'channels') as Rec[];
          expect(after.find((e) => e['slot'] === 7)?.['name']).toBe('NEW');
        }
        edited_categories.add('channels');
        edits.push('channel');
      }

      // one entry of every other editable category the file has (PMS, special channels, HOME, VFO, PMG, QMB, band stack):
      // the address and what may be done come from channelLists, the change is a name, or a frequency where an entry has no
      // name (with the standard offset of 2 m next to it where the entry has an offset: an RT Systems FT-3185 file stores no
      // offset of 0, see openspec/notes.md)
      for (const cat of categories(s.state.document!, s.lists())) {
        if (cat.id === 'channels' || !cat.list || cat.entries.length === 0) continue;
        const first = cat.entries[0]!;
        const address = addressOf(cat.list, first, 0)!;
        const change: Rec =
          'name' in first
            ? { name: 'ED' }
            : 'freq_hz' in first
              ? { freq_hz: 145500000, ...('offset_hz' in first ? { offset_hz: 600000 } : {}) }
              : { step: first['step'] === '25k' ? '5k' : '25k' };
        expect(s.setChannel(cat.id, address, change), `${cat.id} ${address}: ${s.state.error}`).toBe(true);
        const after = getPath(s.state.document, cat.id) as Rec[];
        expect(after[0]).toMatchObject(change);
        if (!cat.list.delete) {
          expect(s.deleteChannels(cat.id, [address]), cat.id).toBe(false); // fixed lists are never emptied
          s.clearError();
        }
        edited_categories.add(cat.id);
        edits.push(cat.id);
      }

      // one setting: through the form model, validated by the dictionary and then by the core
      const pick = pickSetting(s.state.document!);
      if (pick) {
        expect(s.setSetting(pick.path, pick.value), `${pick.path} ${pick.value}: ${s.state.error}`).toBe(true);
        expect(getPath(asRec(s.state.document!)['settings'], pick.path)).toBe(pick.value);
        edits.push('setting');
      }

      if (edits.length === 0) {
        expect(s.state.dirty).toBe(false); // nothing editable in this file (a document without channels or settings)
        return;
      }
      expect(s.state.dirty).toBe(true);
      expect(s.state.log).toHaveLength(edits.length);
      expect(asRec(s.state.document!)).not.toEqual(before);

      // export as JSON and YAML: reading either text gives the working document back
      for (const format of ['json', 'yaml'] as const) {
        const text = s.documentText(format);
        expect(text.ok).toBe(true);
        if (text.ok) expect(documentFromYaml(text.value)).toEqual(s.state.document);
      }

      // the checks of the edited document are those of the same document checked on its own
      expect(s.state.report?.findings).toEqual(check(new TextEncoder().encode(JSON.stringify(s.state.document))).findings);

      // build the file from the edit: the core reads the built file as the edited document
      const country2 = buildCountry(name);
      const built = s.build({ ...(country2 ? { country: country2 } : {}), force: hasErrors(s.state.inputReport) });
      expect(built.ok, built.ok ? '' : built.error).toBe(true);
      if (!built.ok) return;
      const reread = exportDocument(built.value.data, country ? { lossless: true, country } : { lossless: true });
      // (the core may add what it derives when it reads a file, e.g. a channel's TX frequency: the edit is a subset)
      expect(edited(reread)).toMatchObject(edited(s.state.document!));

      // the diff of the opened file against the built one names a value we changed
      expect(s.diffWithBuilt(hasErrors(s.state.inputReport))).toBe(true);
      expect(s.state.diff?.differs).toBe(true);
      expect(s.state.diff!.named.length + s.state.diff!.ranges.length).toBeGreaterThan(0);
    });

    it('builds the unedited document back to the very bytes', () => {
      const s = createSession();
      s.open(name, bytes, country ? { country } : {});
      const country2 = buildCountry(name);
      const built = s.build({ ...(country2 ? { country: country2 } : {}), force: hasErrors(s.state.inputReport) });
      expect(built.ok, built.ok ? '' : built.error).toBe(true);
      if (built.ok) expect(Buffer.from(built.value.data).equals(Buffer.from(bytes))).toBe(true);
    });

    it('converts to the other radio with notes, and exports the converted document', async () => {
      const s = createSession();
      s.open(name, bytes, country ? { country } : {});
      const target = radioOf(s.state.document!) === 'FTX-1' ? 'FT-3185' : 'FTX-1';
      const region = regionsFor('FT-3185')[0];
      const r = s.convert(target === 'FT-3185' && region ? { region } : {});
      expect(r.ok, r.ok ? '' : r.error).toBe(true);
      if (!r.ok) return;
      expect(asRec(r.value.document)['radio']).toBe(target);
      expect(Array.isArray(r.value.notes)).toBe(true);
      const p = fakePlatform();
      expect(await s.saveConverted(p, 'json')).toBe(true);
      expect(documentFromYaml(p.saved[0]?.data as string)).toEqual(r.value.document);
    });
  });

  it('edits the raw-number enum settings of settings_raw by name, rebuilds (force) and reads the names back', () => {
    const name = 'synthetic_ft3185_image_settings_raw.bin';
    const s = createSession();
    expect(s.open(name, readBytes('files', name), {})).toBe(true);
    const doc0 = s.state.document!;
    const form = buildForm(doc0, 'FT-3185');
    const fields = form.groups.flatMap((g) => g.subgroups.flatMap((sg) => sg.fields));
    const keys = ['apo', 'beep', 'prg_p1', 'tot'];
    for (const key of keys) {
      const f = fields.find((x) => x.def.key === key)!;
      expect(isRawEnum(f.def, f.value), key).toBe(true);
      // the first name of the item that is not the number
      const coerced = coerceInput(f.def, String(f.def.values![1]));
      expect(coerced.ok, key).toBe(true);
      if (!coerced.ok) return;
      expect(s.setSetting(f.def.path, coerced.value), `${key}: ${s.state.error}`).toBe(true);
      expect(getPath(asRec(s.state.document!)['settings'], f.def.path)).toBe(coerced.value);
    }
    const built = s.build({ force: true });
    expect(built.ok, built.ok ? '' : built.error).toBe(true);
    if (!built.ok) return;
    const reread = exportDocument(built.value.data, { lossless: true });
    for (const key of keys) {
      const def = fields.find((x) => x.def.key === key)!.def;
      expect(getPath(asRec(reread)['settings'], def.path), key).toBe(def.values![1]);
    }
  });

  it('(after the fixtures) has edited, rebuilt and re-read an entry of every list jayt names for either radio', () => {
    // the fixtures above ran first (tests run in the order they are written); the lists are the ones the core names
    const all = new Set([...channelLists('ftx1').lists, ...channelLists('ft3185').lists].map((l) => l.list));
    expect([...all].filter((l) => !edited_categories.has(l)).sort()).toEqual([]);
  });
});
