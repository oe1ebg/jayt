// The byte map: the regions of a file as a gap-free tiling coloured by kind, with the coverage legend, and the hex rows of a
// region. Coloured like the byte maps of the format documentation (tools/spec_docs.py): the same five kinds, the same
// colours, `unknown` hatched.
import { dump } from 'jayt';
import type { RegionDump } from 'jayt';
import { JaytError } from 'jayt';
import { hexByte } from './format.js';

export const KINDS = ['structure', 'decoded', 'unused', 'zero', 'unknown'] as const;
export type Kind = (typeof KINDS)[number];

/** The colours of the documentation's byte map (`--c-*` of tools/spec_docs.py), for light and dark themes. */
export const KIND_COLOURS: Record<'light' | 'dark', Record<Kind, string> & { hatch: string }> = {
  light: { structure: '#a8c4f5', decoded: '#9bd8c6', unused: '#c4c9d2', zero: '#eceef2', unknown: '#e6ddcc', hatch: '#b3a78f' },
  dark: { structure: '#2f4f86', decoded: '#1f6f5c', unused: '#4a505b', zero: '#2c3038', unknown: '#40392d', hatch: '#7a6e58' },
};

export const KIND_LABELS: Record<Kind, string> = {
  structure: 'structure (container, headers, checksums)',
  decoded: 'decoded (values the spec names)',
  unused: 'unused (padding, reserved)',
  zero: 'zero (always zero)',
  unknown: 'unknown (listed in undecoded.json)',
};

/** The CSS that defines the colours as custom properties; the components and the SVG strip use `var(--c-<kind>)`. */
export function kindCss(): string {
  const vars = (c: Record<Kind, string> & { hatch: string }) => `${KINDS.map((k) => `--c-${k}:${c[k]};`).join('')}--hatch:${c.hatch};`;
  return (
    `:root{${vars(KIND_COLOURS.light)}}` +
    `@media (prefers-color-scheme: dark){:root:not([data-theme="light"]){${vars(KIND_COLOURS.dark)}}}` +
    `:root[data-theme="dark"]{${vars(KIND_COLOURS.dark)}}`
  );
}

export interface RegionInfo {
  /** The region key of fields.json, e.g. `ftx1_image.home`. */
  key: string;
  name: string;
  kind: Kind;
  format: string;
  offset: number;
  size: number;
  note?: string;
  /** The coordinate space of `offset`: `file` (the bytes of the file) or the format key of a derived byte string (a de-obfuscated body). */
  space: string;
  /** The bytes of the region as hex, as `dump` returns them (for a derived space these are the only bytes there are). */
  hex: string;
  /** The key of the region that contains this one, when it is a sub-region (`ftx1_image.mem_ch_new.normal`). */
  parent?: string;
}

const KEY_LIST = /the regions of this file are: (.+)$/s;

/**
 * The region keys of a file. The API has no function that lists them: `dump` of an unknown region answers with the list of
 * the file's regions, which is read here. (Open point: a `regions` function in the binding contract would replace this.)
 */
export function regionKeys(bytes: Uint8Array): string[] {
  try {
    dump(bytes, '');
  } catch (e) {
    if (e instanceof JaytError) {
      const m = KEY_LIST.exec(e.message);
      if (m?.[1]) return m[1].split(',').map((s) => s.trim()).filter(Boolean);
    }
    throw e;
  }
  return [];
}

function asKind(k: string): Kind {
  return (KINDS as readonly string[]).includes(k) ? (k as Kind) : 'unknown';
}

/** All regions of a file with their offsets, sizes and kinds, in the order the file lists them. */
export function loadRegions(bytes: Uint8Array): RegionInfo[] {
  const regions = regionKeys(bytes).map((key) => {
    const d: RegionDump = dump(bytes, key);
    const info: RegionInfo = { key, name: d.name, kind: asKind(d.kind), format: d.format, offset: d.offset, size: d.size, space: spaceOf(d), hex: d.hex };
    if (d.note) info.note = d.note;
    return info;
  });
  return assignParents(regions);
}

/**
 * Which coordinate space a region's offset is in. Almost every region is in the file. The regions of a derived byte string
 * (the de-obfuscated body of a microSD file) say in their note that their offsets are "within the body, not the file"; they
 * are laid out as a map of their own. (Open point: a `space` field in the dump result would make this a fact, not a phrase.)
 */
function spaceOf(d: RegionDump): string {
  return d.note && /not the file/i.test(d.note) ? d.format : 'file';
}

/** Does `outer` contain `inner`? Equal ranges count only when the key says `inner` is a sub-region (`outer.key.`). */
function contains(outer: RegionInfo, inner: RegionInfo): boolean {
  if (inner.size === 0 || outer.space !== inner.space || outer.key === inner.key || inner.offset < outer.offset || inner.offset + inner.size > outer.offset + outer.size) return false;
  return outer.size > inner.size || inner.key.startsWith(`${outer.key}.`);
}

/**
 * Set `parent` on every region that lies inside another: by the offsets and sizes the core reports (a record's header
 * region is inside the region of the whole structure although their keys are siblings), the smallest container wins.
 */
export function assignParents(regions: RegionInfo[]): RegionInfo[] {
  return regions.map((r) => {
    let parent: RegionInfo | undefined;
    for (const c of regions) if (contains(c, r) && (!parent || c.size < parent.size)) parent = c;
    if (!parent) return r;
    return { ...r, parent: parent.key };
  });
}

/** A piece of the map: a leaf region (one that has no sub-regions), or a gap between regions. */
export interface Segment {
  key: string;
  name: string;
  kind: Kind;
  offset: number;
  size: number;
  /** True for a stretch of the file that no region covers (a hole in the tiling). */
  gap: boolean;
}

/**
 * The tiling of a map: the leaf regions in offset order. A stretch of a region that its sub-regions do not cover is a
 * segment of that region's own kind (named "(rest)"); a stretch that no region covers at all is a `gap`.
 */
export function segments(regions: RegionInfo[], fileSize: number): Segment[] {
  const kids = new Map<string | undefined, RegionInfo[]>();
  for (const r of regions) {
    if (r.size <= 0) continue;
    const list = kids.get(r.parent) ?? [];
    list.push(r);
    kids.set(r.parent, list);
  }
  for (const list of kids.values()) list.sort((a, b) => a.offset - b.offset || a.key.localeCompare(b.key));
  const out: Segment[] = [];
  const fill = (start: number, end: number, owner: RegionInfo | undefined) => {
    if (end <= start) return;
    if (owner) out.push({ key: owner.key, name: `${owner.name} (rest)`, kind: owner.kind, offset: start, size: end - start, gap: false });
    else out.push({ key: '', name: '(not in a region)', kind: 'unknown', offset: start, size: end - start, gap: true });
  };
  const walk = (list: RegionInfo[], start: number, end: number, owner: RegionInfo | undefined) => {
    let at = start;
    for (const r of list) {
      fill(at, r.offset, owner);
      const sub = kids.get(r.key);
      if (sub) walk(sub, r.offset, r.offset + r.size, r);
      else out.push({ key: r.key, name: r.name, kind: r.kind, offset: r.offset, size: r.size, gap: false });
      at = Math.max(at, r.offset + r.size);
    }
    fill(at, end, owner);
  };
  walk(kids.get(undefined) ?? [], 0, fileSize, undefined);
  return out;
}

export interface CoverageRow {
  kind: Kind;
  bytes: number;
  /** Share of the file, in percent. */
  share: number;
}

export interface Coverage {
  total: number;
  rows: CoverageRow[];
  /** Percent of bytes that are not `unknown`: what the spec understands. */
  understood: number;
}

/** The coverage legend: bytes and share per kind, counted on the segments (gaps count as unknown). */
export function coverage(segs: Segment[]): Coverage {
  const by: Record<Kind, number> = { structure: 0, decoded: 0, unused: 0, zero: 0, unknown: 0 };
  for (const s of segs) by[s.kind] += s.size;
  const total = KINDS.reduce((n, k) => n + by[k], 0);
  const rows = KINDS.filter((k) => by[k] > 0).map((kind) => ({ kind, bytes: by[kind], share: total ? (100 * by[kind]) / total : 0 }));
  return { total, rows, understood: total ? (100 * (total - by.unknown)) / total : 0 };
}

/** One byte map: the file, or a derived byte string that some formats carry (the de-obfuscated body of a microSD file). */
export interface MapSpace {
  id: string;
  label: string;
  size: number;
  regions: RegionInfo[];
  segments: Segment[];
  coverage: Coverage;
  /** The bytes the map describes: the file itself, or the bytes assembled from the regions' hex. */
  bytes: Uint8Array;
}

function fromHex(hexText: string, into: Uint8Array, at: number): void {
  for (let i = 0; i + 1 < hexText.length && at + i / 2 < into.length; i += 2) into[at + i / 2] = parseInt(hexText.slice(i, i + 2), 16);
}

/** The byte maps of a file: first the file, then each derived byte string its regions describe. */
export function mapSpaces(bytes: Uint8Array, regions: RegionInfo[]): MapSpace[] {
  const ids = ['file', ...new Set(regions.map((r) => r.space).filter((id) => id !== 'file'))];
  return ids.map((id) => {
    const mine = regions.filter((r) => r.space === id);
    const size = id === 'file' ? bytes.length : mine.reduce((n, r) => Math.max(n, r.offset + r.size), 0);
    let data = bytes;
    if (id !== 'file') {
      data = new Uint8Array(size);
      for (const r of [...mine].sort((a, b) => b.size - a.size)) fromHex(r.hex, data, r.offset);
    }
    const segs = segments(mine, size);
    const note = mine.find((r) => r.note)?.note;
    const label = id === 'file' ? 'The file' : (note?.split(';')[0] ?? id);
    return { id, label, size, regions: mine, segments: segs, coverage: coverage(segs), bytes: data };
  });
}

/** The strictly proportional strip of the map: each segment's share of the width, in percent, with a minimum so that none vanishes. */
export function strip(segs: Segment[], minPercent = 0.4): Array<{ segment: Segment; left: number; width: number }> {
  const total = segs.reduce((n, s) => n + s.size, 0) || 1;
  let left = 0;
  return segs.map((segment) => {
    const width = Math.max((100 * segment.size) / total, minPercent);
    const cell = { segment, left, width };
    left += width;
    return cell;
  });
}

/** The segment that contains a byte offset (binary search), or `undefined` past the end. */
export function segmentAt(segs: Segment[], offset: number): Segment | undefined {
  let lo = 0;
  let hi = segs.length - 1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    const s = segs[mid];
    if (!s) return undefined;
    if (offset < s.offset) hi = mid - 1;
    else if (offset >= s.offset + s.size) lo = mid + 1;
    else return s;
  }
  return undefined;
}

export interface HexByte {
  offset: number;
  hex: string;
  char: string;
  kind: Kind;
}

export interface HexRow {
  offset: number;
  bytes: HexByte[];
}

export const BYTES_PER_ROW = 16;
export const PAGE_BYTES = 4096;

function printable(b: number): string {
  return b >= 0x20 && b < 0x7f ? String.fromCharCode(b) : '.';
}

/** Rows of hex for `[start, start + length)` of a file, each byte tagged with the kind of the segment it lies in. */
export function hexRows(bytes: Uint8Array, segs: Segment[], start: number, length: number): HexRow[] {
  const end = Math.min(bytes.length, start + length);
  const rows: HexRow[] = [];
  for (let rowStart = start - (start % BYTES_PER_ROW); rowStart < end; rowStart += BYTES_PER_ROW) {
    const row: HexByte[] = [];
    for (let o = Math.max(rowStart, start); o < Math.min(rowStart + BYTES_PER_ROW, end); o++) {
      const b = bytes[o] ?? 0;
      row.push({ offset: o, hex: hexByte(b), char: printable(b), kind: segmentAt(segs, o)?.kind ?? 'unknown' });
    }
    rows.push({ offset: rowStart, bytes: row });
  }
  return rows;
}

export function pageCount(size: number, pageBytes = PAGE_BYTES): number {
  return Math.max(1, Math.ceil(size / pageBytes));
}
