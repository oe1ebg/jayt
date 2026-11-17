// Shared helpers of the component tests (unit tier): sessions opened on synthetic files, nothing from conformance/.
import { expect } from 'vitest';
import { createSession } from '../../src/session.js';
import type { Session } from '../../src/session.js';
import { buildForm } from '../../src/settingsForm.js';
import type { FieldState } from '../../src/settingsForm.js';
import { ft3185Image, ftx1Image } from '../support/samples.js';

/** A session with the all-zero FTX-1 image open. */
export function ftx1Session(name = 'made-up.bin'): Session {
  const s = createSession();
  expect(s.open(name, ftx1Image())).toBe(true);
  return s;
}

/** A session with a small FT-3185 image open (it has settings). */
export function ft3185Session(name = 'made-up-3185.bin'): Session {
  const s = createSession();
  expect(s.open(name, ft3185Image())).toBe(true);
  return s;
}

/** A session with the radio document of an FT-3185 image open (a document has no bytes). */
export function documentSession(name = 'made-up.json'): Session {
  const text = ft3185Session().documentText('json');
  if (!text.ok) throw new Error(text.error);
  const s = createSession();
  expect(s.open(name, new TextEncoder().encode(text.value))).toBe(true);
  return s;
}

/** The first enum setting of the open FT-3185 document that holds a name, with another name it can be set to. */
export function firstEnum(session: Session): { field: FieldState; other: string } {
  const doc = session.state.document;
  if (!doc) throw new Error('no document');
  for (const g of buildForm(doc, 'FT-3185').groups)
    for (const sg of g.subgroups)
      for (const f of sg.fields) {
        if (f.def.type !== 'enum' || typeof f.value !== 'string') continue;
        const other = (f.def.values ?? []).map(String).find((v) => v !== f.value);
        if (other !== undefined) return { field: f, other };
      }
  throw new Error('the sample has no enum setting');
}

/** A RegExp that matches `text` literally. */
export const literal = (text: string): RegExp => new RegExp(text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&'));
