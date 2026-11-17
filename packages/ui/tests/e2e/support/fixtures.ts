// Fixtures of the browser tier: bytes and companions from conformance/files only, and the document the core gives for an edit.
import { channelsSet, exportDocument, settingsSet } from 'jayt';
import type { RadioDocument } from 'jayt';
import { exportCountry, readBytes, readJson, stem } from '../../support/conformance.js';

type Rec = Record<string, unknown>;

export interface Fixture {
  name: string;
  bytes: Uint8Array;
  info: { format: string; radio: string };
}

export function loadFixture(name: string): Fixture {
  return { name, bytes: readBytes('files', name), info: readJson<{ format: string; radio: string }>('files', `${stem(name)}.info.json`) };
}

/**
 * What an edit is expected to keep, as in packages/ui/tests/integration/flow.test.ts: the document without `source` (size and
 * checksum change with an edit), `vendor` (the vendor programs' own bookkeeping, never edited here) and `unknown_hex`.
 * Both the downloaded document and the core's document go through this.
 */
export function edited(doc: unknown): Rec {
  const copy = JSON.parse(JSON.stringify(doc)) as Rec;
  for (const k of ['source', 'vendor', 'unknown_hex']) delete copy[k];
  return copy;
}

/** The first entry of the `channels` list of the fixture: the slot the page lists first, and its name. */
export function firstChannel(f: Fixture): { slot: number; name: string } {
  const doc = exportDocument(f.bytes, { lossless: true }) as unknown as { channels?: Array<{ slot: number; name?: string }> };
  const first = doc.channels?.[0];
  if (!first) throw new Error(`${f.name} has no channel list`);
  return { slot: first.slot, name: first.name ?? '' };
}

/**
 * The document the core reports for the fixture with the edit applied: the channel `slot` gets the name, one setting gets its
 * value. The page opens a file without a country, so the fixtures chosen are ones for which exportCountry() is undefined and
 * the same options are used here.
 */
export function expectedDocument(f: Fixture, edit: { slot: number; name: string; setting: { path: string; value: string } }): Rec {
  const country = exportCountry(f.name);
  const doc: RadioDocument = exportDocument(f.bytes, country ? { lossless: true, country } : { lossless: true });
  const withChannel = channelsSet(doc, edit.slot, { name: edit.name }, { list: 'channels' }).document;
  const withSetting = settingsSet(withChannel, edit.setting.path, edit.setting.value).document;
  return edited(withSetting);
}
