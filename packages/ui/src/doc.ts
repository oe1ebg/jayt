// Helpers for radio documents: plain data (the types are generated from spec/schema/radio.schema.json by the jayt
// package). The UI reads documents with these helpers and changes them only through jayt's edit functions
// (channelsSet, channelsDelete, settingsSet, convert, documentFromYaml): it never writes into a document itself.
import type { RadioDocument } from 'jayt';

export type Rec = Record<string, unknown>;
export type RadioName = 'FTX-1' | 'FT-3185';

export const RADIOS: readonly RadioName[] = ['FTX-1', 'FT-3185'];

export function isRecord(v: unknown): v is Rec {
  return typeof v === 'object' && v !== null && !Array.isArray(v);
}

export function asRec(doc: RadioDocument): Rec {
  return doc as unknown as Rec;
}

/** The value at a dotted path (`a.b.c`), or `undefined` when a step is missing. Numeric steps index arrays. */
export function getPath(root: unknown, path: string): unknown {
  let cur: unknown = root;
  if (path === '') return cur;
  for (const step of path.split('.')) {
    if (Array.isArray(cur)) {
      const i = Number(step);
      if (!Number.isInteger(i)) return undefined;
      cur = cur[i];
    } else if (isRecord(cur)) {
      cur = cur[step];
    } else {
      return undefined;
    }
  }
  return cur;
}

export function radioOf(doc: RadioDocument): RadioName {
  const radio = isRecord(doc) ? doc['radio'] : undefined;
  if (radio === 'FTX-1' || radio === 'FT-3185') return radio;
  throw new Error(`document of unknown radio ${JSON.stringify(radio)}`);
}

export function otherRadio(radio: RadioName): RadioName {
  return radio === 'FTX-1' ? 'FT-3185' : 'FTX-1';
}

/** The format key a document was read from (`source.format`), when it has one. */
export function sourceFormat(doc: RadioDocument): string | undefined {
  const source = asRec(doc)['source'];
  if (isRecord(source) && typeof source['format'] === 'string') return source['format'];
  return undefined;
}

/** The document without its `unknown_hex` section: the same as an export that was not asked to be lossless. */
export function withoutUnknownHex(doc: RadioDocument): RadioDocument {
  const copy: Rec = { ...asRec(doc) };
  delete copy['unknown_hex'];
  return copy as unknown as RadioDocument;
}

export function hasUnknownHex(doc: RadioDocument): boolean {
  return 'unknown_hex' in asRec(doc);
}
