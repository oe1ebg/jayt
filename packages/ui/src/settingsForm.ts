// The settings form model, generated from the menu dictionaries (spec/dictionary/menu_*.json) by scripts/gen-menu.mjs:
// every item with a document key becomes a field with its type, range, step, unit or list of values. The form shows the
// fields the document has; a change goes through jayt's `settingsSet` (which validates the value against the spec again).
import type { RadioDocument } from 'jayt';
import { getPath, isRecord } from './doc.js';
import type { RadioName } from './doc.js';
import model from './generated/settings-model.json';

export type FieldType = 'int' | 'code' | 'enum' | 'text' | 'readonly';

export interface FieldDef {
  /** The dictionary key of the item (a numbered menu key, `apo`, ...). */
  key: string;
  name: string;
  /** `menu`, `function` or `other`: which list of the dictionary the item is from. */
  section: string;
  group: string;
  subgroup: string;
  /** The dotted path under `settings` of the document; what `settingsSet` takes. */
  path: string;
  type: FieldType;
  evidence: string;
  description?: string;
  min?: number;
  max?: number;
  step?: number;
  unit?: string;
  unit_scale?: number;
  chars?: number;
  /** For `code` items: a code's meaning (`OFF` at zero, then `first` + n * `step` in `unit`). */
  scale?: { zero?: string; first?: number; step?: number; unit?: string };
  values?: Array<string | number>;
  shape?: string;
}

interface SettingsModel {
  spec_version: string;
  radios: Record<string, { fields: FieldDef[]; regions?: string[] }>;
}

const MODEL = model as unknown as SettingsModel;

export function specVersionOfModel(): string {
  return MODEL.spec_version;
}

export function fieldsFor(radio: RadioName): FieldDef[] {
  return MODEL.radios[radio]?.fields ?? [];
}

/** The FT-3185 regions whose factory defaults a template-free build or conversion can use (from the menu dictionary). */
export function regionsFor(radio: RadioName): string[] {
  return MODEL.radios[radio]?.regions ?? [];
}

export interface FieldState {
  def: FieldDef;
  present: boolean;
  value: unknown;
}

export interface SubGroup {
  name: string;
  fields: FieldState[];
}

export interface Group {
  name: string;
  subgroups: SubGroup[];
}

export interface FormModel {
  groups: Group[];
  /** Dictionary items that have no value in the document (so are not shown). */
  absent: number;
  /** Fields shown. */
  shown: number;
}

/** The settings of a document, or `null` when it has none (memory-channel images and files have no settings). */
export function settingsOf(doc: RadioDocument): Record<string, unknown> | null {
  const s = (doc as unknown as Record<string, unknown>)['settings'];
  return isRecord(s) ? s : null;
}

export function fieldState(doc: RadioDocument, def: FieldDef): FieldState {
  const value = getPath(settingsOf(doc), def.path);
  return { def, present: value !== undefined, value };
}

function matches(def: FieldDef, query: string): boolean {
  if (!query) return true;
  const hay = `${def.key} ${def.name} ${def.group} ${def.subgroup} ${def.description ?? ''}`.toLowerCase();
  return query
    .toLowerCase()
    .split(/\s+/)
    .filter(Boolean)
    .every((w) => hay.includes(w));
}

/** The form of a document: the fields it has, grouped as the dictionary groups them and filtered by a query. */
export function buildForm(doc: RadioDocument, radio: RadioName, query = ''): FormModel {
  const groups: Group[] = [];
  let absent = 0;
  let shown = 0;
  if (settingsOf(doc) === null) return { groups, absent: fieldsFor(radio).length, shown };
  for (const def of fieldsFor(radio)) {
    const state = fieldState(doc, def);
    if (!state.present) {
      absent += 1;
      continue;
    }
    if (!matches(def, query)) continue;
    let group = groups.find((g) => g.name === def.group);
    if (!group) groups.push((group = { name: def.group, subgroups: [] }));
    let sub = group.subgroups.find((s) => s.name === def.subgroup);
    if (!sub) group.subgroups.push((sub = { name: def.subgroup, fields: [] }));
    sub.fields.push(state);
    shown += 1;
  }
  return { groups, absent, shown };
}

export type Coerced = { ok: true; value: string | number } | { ok: false; error: string };

/**
 * Turn what the user typed or picked into the value of a field, checking what the dictionary says (range, step, one of the
 * values, length). `settingsSet` checks again; this gives the message before the call and keeps number inputs numbers.
 */
export function coerceInput(def: FieldDef, input: string): Coerced {
  switch (def.type) {
    case 'readonly':
      return { ok: false, error: 'this setting is not edited in the form' };
    case 'enum': {
      const values = def.values ?? [];
      const hit = values.find((v) => String(v) === input);
      if (hit !== undefined) return { ok: true, value: hit };
      // a number is taken too: the core stores the name of the item for a number that is one of its codes, and keeps
      // any other whole number as it is (a code the spec has no name for)
      const text = input.trim();
      if (/^\d+$/.test(text)) return { ok: true, value: Number(text) };
      return { ok: false, error: `"${input}" is not one of ${values.map(String).join(', ')}, or a whole number` };
    }
    case 'text': {
      if (def.chars !== undefined && input.length > def.chars) return { ok: false, error: `at most ${def.chars} characters` };
      return { ok: true, value: input };
    }
    case 'int':
    case 'code': {
      const text = input.trim();
      const n = Number(text);
      if (text === '' || !Number.isFinite(n) || !Number.isInteger(n)) return { ok: false, error: `"${text}" is not a whole number` };
      if (def.min !== undefined && n < def.min) return { ok: false, error: `at least ${def.min}` };
      if (def.max !== undefined && n > def.max) return { ok: false, error: `at most ${def.max}` };
      if (def.step !== undefined && def.min !== undefined && (n - def.min) % def.step !== 0)
        return { ok: false, error: `in steps of ${def.step} from ${def.min}` };
      return { ok: true, value: n };
    }
  }
}

/**
 * An enum setting that holds a raw number instead of one of the dictionary's names (a value the spec has no name for yet, or
 * a file written by other software). The form edits it like any enum (a name replaces the number) and marks that the stored
 * value has no name.
 */
export function isRawEnum(def: FieldDef, value: unknown): boolean {
  return def.type === 'enum' && typeof value === 'number';
}

/** The meaning of a `code` value: "OFF", "100 Hz" ... */
export function codeMeaning(def: FieldDef, value: unknown): string | undefined {
  const scale = def.scale;
  if (!scale || typeof value !== 'number') return undefined;
  if (value === 0 && scale.zero !== undefined) return scale.zero;
  if (scale.first === undefined || scale.step === undefined) return undefined;
  return `${scale.first + (value - 1) * scale.step} ${scale.unit ?? ''}`.trim();
}

/** A hint for the input: the range, step and unit. */
export function rangeHint(def: FieldDef): string {
  const parts: string[] = [];
  if (def.min !== undefined && def.max !== undefined) parts.push(`${def.min} to ${def.max}`);
  if (def.step !== undefined) parts.push(`step ${def.step}`);
  if (def.unit) parts.push(def.unit);
  if (def.chars !== undefined) parts.push(`up to ${def.chars} characters`);
  return parts.join(', ');
}
