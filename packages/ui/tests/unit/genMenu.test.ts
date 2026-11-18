// Unit tier: the radio facts that scripts/gen-menu.mjs generates (`pnpm test` runs the generator first) against the two
// dictionary files they come from: the EX keys of the picker are the keys of the `ex_read` entry R5 of the read allowlist that
// the FTX-1 menu has, in menu order, with the menu item's name; the members that were there before keep their shape.
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

const here = path.dirname(fileURLToPath(import.meta.url));
const readJson = (file: string): unknown => JSON.parse(readFileSync(file, 'utf-8'));
const dict = (name: string) => path.join(here, '../../../../spec/dictionary', name);

interface MenuItem {
  key: string;
  name: string;
}

const facts = readJson(path.join(here, '../../src/generated/radio-facts.json')) as {
  ftx1: {
    radio: string;
    read_opt_ins: { key: string; label: string; doc: string }[];
    ex_keys: { key: string; name: string }[];
    identity: { variants: { key: string; name: string }[]; version: Record<string, unknown> };
  };
  ft3185: { radio: string; operator_hints: { read: string[]; write: string[] } };
};
const protocol = readJson(dict('protocol_ftx1.json')) as {
  read_allowlist: { id: string; match: { kind: string; keys?: string[] } }[];
};
const menu = readJson(dict('menu_ftx1.json')) as { items: MenuItem[]; function_items: MenuItem[] };

describe('the EX keys of the radio facts', () => {
  const r5 = protocol.read_allowlist.find((e) => e.id === 'R5');
  const menuItems = [...menu.items, ...menu.function_items];

  it('come from the ex_read entry R5, which lists its keys explicitly', () => {
    expect(r5?.match.kind).toBe('ex_read');
    expect(r5?.match.keys?.length).toBeGreaterThan(0);
  });

  it('are the keys of R5 that the menu has, in menu order', () => {
    const allowed = new Set(r5?.match.keys);
    const want = menuItems.filter((i) => allowed.has(i.key)).map((i) => i.key);
    expect(want.length).toBeGreaterThan(0);
    expect(facts.ftx1.ex_keys.map((k) => k.key)).toEqual(want);
  });

  it('carry the menu item name, and no entry is empty', () => {
    const names = new Map(menuItems.map((i) => [i.key, i.name]));
    for (const k of facts.ftx1.ex_keys) {
      expect(k.key).not.toBe('');
      expect(k.name).not.toBe('');
      expect(k.name).toBe(names.get(k.key));
    }
    expect(new Set(facts.ftx1.ex_keys.map((k) => k.key)).size).toBe(facts.ftx1.ex_keys.length);
  });

  it('leave the shape of the other members as it was', () => {
    expect(Object.keys(facts.ftx1).sort()).toEqual(['ex_keys', 'identity', 'radio', 'read_opt_ins']);
    expect(typeof facts.ftx1.radio).toBe('string');
    for (const o of facts.ftx1.read_opt_ins) expect(Object.keys(o).sort()).toEqual(['doc', 'key', 'label']);
    expect(Object.keys(facts.ftx1.identity).sort()).toEqual(['variants', 'version']);
    for (const v of facts.ftx1.identity.variants) expect(Object.keys(v).sort()).toEqual(['key', 'name']);
    expect(Object.keys(facts.ft3185).sort()).toEqual(['operator_hints', 'radio']);
  });
});
