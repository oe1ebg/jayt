// Integration tier: the cross-radio cases of conformance/normalisation through `convert`.
import { readdirSync } from 'node:fs';
import path from 'node:path';
import { describe, expect, it } from 'vitest';
import * as jayt from '../../src/index.js';
import type { RadioDocument } from '../../src/index.js';
import { conformanceDir, readJson } from '../support/conformance.js';

interface CrossCase {
  rule: string;
  document: Record<string, unknown>;
  expected: Record<string, unknown>;
  notes: string[];
  template?: boolean;
}

const names = readdirSync(path.join(conformanceDir, 'normalisation'))
  .filter((n) => n.startsWith('cross_') && n.endsWith('.json'))
  .sort();

describe('conformance/normalisation cross_*', () => {
  it('has the corpus', () => {
    expect(names.length).toBe(26);
  });

  describe.each(names)('%s', (name) => {
    const c = readJson<CrossCase>('normalisation', name);
    const [from, to] = c.rule === 'cross_ft3185_to_ftx1' ? ['FT-3185', 'FTX-1'] : ['FTX-1', 'FT-3185'];
    const document = { ...c.document, radio: from } as unknown as RadioDocument;

    it('gives the expected sections and notes', () => {
      const result = jayt.convert(document, to);
      for (const [section, want] of Object.entries(c.expected)) {
        expect((result.document as unknown as Record<string, unknown>)[section]).toEqual(want);
      }
      expect(result.notes).toEqual(c.notes);
      expect(result.document.radio).toBe(to);
    });

    if (to === 'FT-3185') {
      it('merges into a template and keeps what the template has', () => {
        const template = { radio: 'FT-3185', settings: { keep: true } } as unknown as RadioDocument;
        const result = jayt.convert(document, to, { template });
        expect((result.document as unknown as { settings: { keep: boolean } }).settings.keep).toBe(true);
      });
    }
  });
});
