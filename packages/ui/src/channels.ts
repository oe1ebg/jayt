// View model of the channel grid: every slot category of a document (memory channels, PMS, special channels, HOME, VFO,
// PMG, quick memory banks, band stack) as a table of entries. Which lists can be edited, how an entry is addressed and
// whether entries can be created or removed is not decided here: it comes from jayt's `channelLists(radio)` (derived from the
// radio document schema), and the edits go through `channelsSet` / `channelsDelete` (their `list` argument).
import type { ChannelList, RadioDocument } from 'jayt';
import { asRec, getPath, isRecord } from './doc.js';
import type { Rec } from './doc.js';
import { formatHz, shortValue } from './format.js';

export interface Category {
  /** The path in the document: `channels`, `special.wx`, ... (the `list` of channelsSet / channelsDelete). */
  id: string;
  label: string;
  /** What jayt says about the list (address, fixed size, create, delete), or `null` when jayt cannot edit it. */
  list: ChannelList | null;
  entries: Rec[];
}

const LABELS: Record<string, string> = {
  channels: 'Memory channels',
  pms: 'PMS (programmable memory scan)',
  home: 'HOME',
  vfo: 'VFO',
  pmg: 'PMG',
  qmb: 'Quick memory bank',
  'special.five_mhz': '5 MHz channels',
  'special.emg': 'Emergency channel',
  'special.wx': 'Weather channels',
  'band_stack.vfo_a': 'Band stack, VFO A',
  'band_stack.vfo_b': 'Band stack, VFO B',
  'pmg.channels': 'PMG channels',
};

/** The top-level keys that hold lists of entries, in the order the categories are shown. */
const ORDER = ['channels', 'pms', 'special', 'home', 'vfo', 'pmg', 'qmb', 'band_stack'];

function isEntryList(v: unknown): v is Rec[] {
  return Array.isArray(v) && v.every(isRecord);
}

export function categoryLabel(id: string): string {
  return LABELS[id] ?? id;
}

/**
 * The categories a document has, in a fixed order; a list may be empty (an empty `channels` is still a category). `lists` is
 * what `channelLists` answers for the document's radio: a category whose id is one of them can be edited as it says.
 */
export function categories(doc: RadioDocument, lists: readonly ChannelList[] = []): Category[] {
  const root = asRec(doc);
  const out: Category[] = [];
  const add = (id: string, entries: Rec[]) => {
    out.push({ id, label: categoryLabel(id), list: lists.find((l) => l.list === id) ?? null, entries });
  };
  for (const key of ORDER) {
    const value = root[key];
    if (isEntryList(value)) {
      add(key, value);
    } else if (isRecord(value)) {
      for (const [sub, inner] of Object.entries(value)) if (isEntryList(inner) && inner.length > 0) add(`${key}.${sub}`, inner);
    }
  }
  return out;
}

/** The address of the entry at `position` of a category, as `channelsSet` / `channelsDelete` take it (or `undefined`). */
export function addressOf(list: ChannelList, entry: Rec, position: number): number | undefined {
  if (list.address === 'position') return position;
  const v = entry[list.address];
  return typeof v === 'number' ? v : undefined;
}

/** The keys of an entry that address it and cannot be changed (jayt refuses to set them). */
export const ADDRESS_KEYS: readonly string[] = ['slot', 'number', 'index'];

/** The entries of one category by its id, from a document. */
export function entriesOf(doc: RadioDocument, id: string): Rec[] {
  const v = getPath(doc, id);
  return isEntryList(v) ? v : [];
}

/** How an entry is named in a row: its slot, else index, else band. */
export function entryKey(entry: Rec, position: number): string {
  for (const k of ['slot', 'index', 'band']) {
    const v = entry[k];
    if (typeof v === 'number' || typeof v === 'string') return String(v);
  }
  return String(position);
}

export interface Column {
  key: string;
  label: string;
}

const COLUMN_CANDIDATES: Column[] = [
  { key: 'slot', label: 'Slot' },
  { key: 'index', label: 'Index' },
  { key: 'band', label: 'Band' },
  { key: 'number', label: 'No.' },
  { key: 'name', label: 'Name' },
  { key: 'freq_hz', label: 'Frequency' },
  { key: 'tx_hz', label: 'TX' },
  { key: 'mode', label: 'Mode' },
  { key: 'tone', label: 'Tone' },
  { key: 'ctcss_hz', label: 'CTCSS' },
  { key: 'rpt', label: 'Rpt' },
  { key: 'used', label: 'Used' },
];

/** The columns of a grid: those of the candidate list that at least one entry has. */
export function columnsFor(entries: Rec[]): Column[] {
  return COLUMN_CANDIDATES.filter((c) => entries.some((e) => c.key in e));
}

export function cellText(entry: Rec, key: string): string {
  const v = entry[key];
  if (v === undefined) return '';
  if ((key === 'freq_hz' || key === 'tx_hz') && typeof v === 'number') return formatHz(v);
  if (typeof v === 'string') return v;
  if (typeof v === 'boolean') return v ? 'yes' : 'no';
  return shortValue(v);
}

export type FieldKind = 'text' | 'number' | 'boolean' | 'complex';

export interface EntryField {
  key: string;
  kind: FieldKind;
  value: unknown;
}

/** The fields of one entry for the detail panel: scalars are editable, nested values are shown as JSON. */
export function entryFields(entry: Rec): EntryField[] {
  return Object.entries(entry).map(([key, value]) => ({
    key,
    value,
    kind:
      typeof value === 'string' ? 'text' : typeof value === 'number' ? 'number' : typeof value === 'boolean' ? 'boolean' : 'complex',
  }));
}

/**
 * Turn the text of an input into the value of a field of the kind the entry already has. jayt validates the value again
 * (`channelsSet` refuses a wrong kind or an out-of-range value); this only parses.
 */
export function parseFieldInput(kind: FieldKind, input: string | boolean): { ok: true; value: string | number | boolean } | { ok: false; error: string } {
  if (kind === 'boolean') return { ok: true, value: Boolean(input) };
  if (kind === 'number') {
    const text = String(input).trim();
    const n = Number(text);
    if (text === '' || !Number.isFinite(n)) return { ok: false, error: `"${text}" is not a number` };
    return { ok: true, value: n };
  }
  if (kind === 'text') return { ok: true, value: String(input) };
  return { ok: false, error: 'this value is not edited here' };
}

/** The fields of an entry whose text/number/boolean value differs from the edited values: what to pass to channelsSet. */
export function changedFields(entry: Rec, edited: Record<string, string | number | boolean>): Record<string, string | number | boolean> {
  const out: Record<string, string | number | boolean> = {};
  for (const [k, v] of Object.entries(edited)) if (entry[k] !== v) out[k] = v;
  return out;
}
