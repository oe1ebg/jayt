// The session: the state of the open file and the operations of the UI on it. Everything that changes the radio document
// goes through jayt's functions (channelsSet, channelsDelete, settingsSet, documentFromYaml, convert); the session keeps the
// results, the undo history and the findings, and nothing here talks to a radio.
import {
  build,
  channelLists,
  channelsDelete,
  channelsSet,
  check,
  convert,
  detect,
  diff,
  documentFromYaml,
  documentToYaml,
  exportDocument,
  settingsSet,
} from 'jayt';
import type { BuildOptions, BuildResult, ChannelList, CheckReport, ConvertOptions, ConvertResult, Detected, DiffReport, RadioDocument } from 'jayt';
import { hasUnknownHex, otherRadio, radioOf, sourceFormat, withoutUnknownHex } from './doc.js';
import type { RadioName } from './doc.js';
import { attempt } from './errors.js';
import type { Outcome } from './errors.js';
import { bytesLookLikeText, convertedName, documentName, editedName, extensionOf, stemOf } from './fileNames.js';
import { loadRegions, mapSpaces } from './bytemap.js';
import type { MapSpace } from './bytemap.js';
import { writable } from './store.js';
import type { Readable } from './store.js';
import type { OpenedFile, Platform, ReadCapture } from './platform.js';

export interface SourceFile {
  name: string;
  bytes: Uint8Array;
  /** The detection of a binary file; `null` for a document (JSON or YAML text). */
  detected: Detected | null;
  kind: 'file' | 'document';
}

/** The byte maps of the opened file: the file first, then the derived byte strings it carries. */
export type ByteMap = MapSpace[];

export interface BuiltFile {
  name: string;
  result: BuildResult;
}

export interface Conversion {
  from: RadioName;
  to: RadioName;
  result: ConvertResult;
  /** The name to suggest for the converted document and file. */
  baseName: string;
}

/** The outcome of the last read from a radio, kept so that it survives a switch of the tab that showed it. */
export interface LastRead {
  /** The image; `null` while the read runs or when it produced none. */
  image: OpenedFile | null;
  capture: ReadCapture | null;
  /** What to tell the user about the recording (where it went, or that it was not saved). */
  captureNote: string;
}

export interface SessionState {
  source: SourceFile | null;
  /** The RadioCountry the file was opened with (names the ARS tables of RT Systems and ADMS-19 files); empty when not given. */
  country: string;
  /** The working document: what the views show and the edits change. */
  document: RadioDocument | null;
  /** The check of the opened input (file or document), shown first. */
  inputReport: CheckReport | null;
  /** The check of the working document; the same as `inputReport` until the first edit. */
  report: CheckReport | null;
  dirty: boolean;
  canUndo: boolean;
  canRedo: boolean;
  /** What the edits did, newest last. */
  log: string[];
  error: string | null;
  /** The second file of the diff view. */
  second: SourceFile | null;
  diff: DiffReport | null;
  /** What the diff compares: a short text for its header. */
  diffLabel: string;
  /** A template file for conversion and builds, when the user opened one. */
  template: SourceFile | null;
  built: BuiltFile | null;
  conversion: Conversion | null;
}

const EMPTY: SessionState = {
  source: null,
  country: '',
  document: null,
  inputReport: null,
  report: null,
  dirty: false,
  canUndo: false,
  canRedo: false,
  log: [],
  error: null,
  second: null,
  diff: null,
  diffLabel: '',
  template: null,
  built: null,
  conversion: null,
};

const encoder = new TextEncoder();
const decoder = new TextDecoder('utf-8');

/** Detect by content: a binary file of a known format, or else text that is a radio document. */
export function loadSource(
  name: string,
  bytes: Uint8Array,
  country?: string,
): Outcome<{ source: SourceFile; document: RadioDocument; report: CheckReport }> {
  const detected = attempt(() => detect(bytes));
  if (detected.ok) {
    const report = attempt(() => check(bytes));
    if (!report.ok) return report;
    const doc = attempt(() => exportDocument(bytes, country ? { lossless: true, country } : { lossless: true }));
    if (!doc.ok) return doc;
    return { ok: true, value: { source: { name, bytes, detected: detected.value, kind: 'file' }, document: doc.value, report: report.value } };
  }
  if (bytesLookLikeText(bytes)) {
    const doc = attempt(() => {
      const d = documentFromYaml(decoder.decode(bytes));
      radioOf(d); // a text that parses but is no radio document (a bare word, a list) is not one
      return d;
    });
    if (doc.ok) {
      const report = attempt(() => check(bytes));
      if (!report.ok) return report;
      return { ok: true, value: { source: { name, bytes, detected: null, kind: 'document' }, document: doc.value, report: report.value } };
    }
    return { ok: false, error: `not a known file (${detected.error}) and not a radio document (${doc.error})` };
  }
  return detected;
}

export function documentBytes(doc: RadioDocument): Uint8Array {
  // copy into this realm's Uint8Array: under jsdom the encoder answers an array of another realm, which the binding refuses
  return new Uint8Array(encoder.encode(JSON.stringify(doc)));
}

export class Session implements Readable<SessionState> {
  private readonly store = writable<SessionState>(EMPTY);
  private undoStack: RadioDocument[] = [];
  private redoStack: RadioDocument[] = [];
  private regionCache: { bytes: Uint8Array; spaces: MapSpace[] } | null = null;

  /** The last read from a radio (image and recording); the Radio tab shows it again when the user returns to it. */
  readonly lastRead = writable<LastRead | null>(null);

  subscribe = this.store.subscribe.bind(this.store);

  get state(): SessionState {
    return this.store.get();
  }

  private patch(p: Partial<SessionState>): void {
    this.store.set({ ...this.store.get(), ...p });
  }

  private fail(error: string): false {
    this.patch({ error });
    return false;
  }

  clearError(): void {
    this.patch({ error: null });
  }

  /** The working document; throws when nothing is open (a programming error of the caller). */
  private doc(): RadioDocument {
    const d = this.state.document;
    if (!d) throw new Error('no file is open');
    return d;
  }

  // --- open -------------------------------------------------------------------------------------------------------

  /** Open bytes: the format is found by content; `check` runs first and its findings are state. */
  open(name: string, bytes: Uint8Array, options: { country?: string } = {}): boolean {
    const country = options.country?.trim() ?? '';
    const loaded = loadSource(name, bytes, country || undefined);
    if (!loaded.ok) return this.fail(`${name}: ${loaded.error}`);
    this.undoStack = [];
    this.redoStack = [];
    this.regionCache = null;
    this.store.set({
      ...EMPTY,
      country,
      source: loaded.value.source,
      document: loaded.value.document,
      inputReport: loaded.value.report,
      report: loaded.value.report,
    });
    return true;
  }

  async openWith(platform: Platform): Promise<boolean> {
    const file = await platform.openFile({ title: 'Open a codeplug file or a radio document' });
    if (!file) return false;
    return this.open(file.name, file.bytes);
  }

  close(): void {
    this.undoStack = [];
    this.redoStack = [];
    this.regionCache = null;
    this.store.set(EMPTY);
  }

  /** Throw away the edits: the document is exported again from the opened file. */
  revert(): boolean {
    const s = this.state.source;
    if (!s) return false;
    return this.open(s.name, s.bytes, { country: this.state.country });
  }

  // --- edits (always through the radio document) -------------------------------------------------------------------

  private commit(next: RadioDocument, line: string): void {
    const previous = this.doc();
    this.undoStack.push(previous);
    this.redoStack = [];
    const report = attempt(() => check(documentBytes(next)));
    this.patch({
      document: next,
      report: report.ok ? report.value : this.state.report,
      dirty: true,
      canUndo: true,
      canRedo: false,
      log: [...this.state.log, line],
      error: report.ok ? null : report.error,
      built: null,
      conversion: null,
    });
  }

  /**
   * The lists of the working document that can be edited (jayt's `channelLists` for its radio: how an entry is addressed, whether
   * it can be created or removed). Empty when nothing is open.
   */
  lists(): ChannelList[] {
    const radio = this.radio;
    if (!radio) return [];
    const r = attempt(() => channelLists(radio === 'FTX-1' ? 'ftx1' : 'ft3185'));
    return r.ok ? r.value.lists : [];
  }

  /** Set fields of the entry at `address` (the slot, index or position, as `lists()` says) of one of the editable lists. */
  setChannel(list: string, slot: number, fields: Record<string, unknown>): boolean {
    const r = attempt(() => channelsSet(this.doc(), slot, fields, { list }));
    if (!r.ok) return this.fail(r.error);
    const what = r.value.created ? `created ${list} slot ${slot}` : `${list} slot ${slot}: ${r.value.changed.join(', ') || 'nothing changed'}`;
    if (!r.value.created && r.value.changed.length === 0) {
      this.patch({ error: null });
      return true;
    }
    this.commit(r.value.document, what);
    return true;
  }

  deleteChannels(list: string, slots: number[]): boolean {
    const r = attempt(() => channelsDelete(this.doc(), slots, { list }));
    if (!r.ok) return this.fail(r.error);
    if (r.value.removed === 0) return this.fail(`no entry in ${list} slot ${slots.join(', ')}`);
    this.commit(r.value.document, `removed ${r.value.removed} from ${list}: slot ${r.value.slots.join(', ')}`);
    return true;
  }

  setSetting(path: string, value: unknown): boolean {
    const r = attempt(() => settingsSet(this.doc(), path, value));
    if (!r.ok) return this.fail(r.error);
    if (JSON.stringify(r.value.old) === JSON.stringify(r.value.new)) {
      this.patch({ error: null });
      return true;
    }
    this.commit(r.value.document, `setting ${path}: ${JSON.stringify(r.value.old)} → ${JSON.stringify(r.value.new)}`);
    return true;
  }

  undo(): boolean {
    const prev = this.undoStack.pop();
    if (!prev) return false;
    this.redoStack.push(this.doc());
    this.restore(prev, 'undone');
    return true;
  }

  redo(): boolean {
    const next = this.redoStack.pop();
    if (!next) return false;
    this.undoStack.push(this.doc());
    this.restore(next, 'redone');
    return true;
  }

  private restore(doc: RadioDocument, verb: string): void {
    const report = attempt(() => check(documentBytes(doc)));
    this.patch({
      document: doc,
      report: report.ok ? report.value : this.state.report,
      dirty: this.undoStack.length > 0,
      canUndo: this.undoStack.length > 0,
      canRedo: this.redoStack.length > 0,
      log: [...this.state.log, `edit ${verb}`],
      error: null,
      built: null,
      conversion: null,
    });
  }

  // --- export / import ----------------------------------------------------------------------------------------------

  /** The text of the working document as JSON or YAML. `unknownHex` keeps the section of unknown byte ranges (lossless). */
  documentText(format: 'json' | 'yaml', unknownHex = true): Outcome<string> {
    const doc = this.state.document;
    if (!doc) return { ok: false, error: 'no file is open' };
    const d = unknownHex ? doc : withoutUnknownHex(doc);
    if (format === 'json') return { ok: true, value: `${JSON.stringify(d, null, 2)}\n` };
    return attempt(() => documentToYaml(d));
  }

  async saveDocument(platform: Platform, format: 'json' | 'yaml', unknownHex = true): Promise<boolean> {
    const text = this.documentText(format, unknownHex);
    if (!text.ok) return this.fail(text.error);
    const base = this.state.source?.name ?? 'radio';
    return platform.saveText(documentName(base, format), text.value, format === 'json' ? 'application/json' : 'application/yaml');
  }

  /** Replace the working document by the one in a JSON or YAML text. The edit is undoable. */
  importText(text: string, label = 'imported document'): boolean {
    if (!this.state.source) return this.fail('open a file first: the import replaces the document of the open file');
    const doc = attempt(() => documentFromYaml(text));
    if (!doc.ok) return this.fail(`${label}: ${doc.error}`);
    this.commit(doc.value, `imported ${label}`);
    return true;
  }

  async importWith(platform: Platform): Promise<boolean> {
    const file = await platform.openFile({ title: 'Import a radio document (JSON or YAML)', accept: ['.json', '.yaml', '.yml'] });
    if (!file) return false;
    return this.importFile(file);
  }

  importFile(file: OpenedFile): boolean {
    return this.importText(decoder.decode(file.bytes), file.name);
  }

  // --- build --------------------------------------------------------------------------------------------------------

  /**
   * Build a file from the working document. The file the document came from is the template (it supplies what a document
   * lacks) when it is of the same radio. The core checks the built file and refuses one with errors unless `force`.
   */
  build(options: { to?: string; country?: string; region?: string; force?: boolean } = {}): Outcome<BuildResult> {
    const doc = this.state.document;
    const source = this.state.source;
    if (!doc || !source) return this.failOutcome('no file is open');
    const opts: BuildOptions = {};
    const template = this.templateFor(doc);
    if (template) opts.template = template;
    if (options.to) opts.to = options.to;
    const country = options.country || this.state.country;
    if (country) opts.country = country;
    if (options.region) opts.region = options.region;
    if (options.force) opts.force = true;
    const r = attempt(() => build(doc, opts));
    if (!r.ok) return this.failOutcome(r.error);
    const ext = source.kind === 'file' ? extensionOf(source.name) : '';
    this.patch({ built: { name: editedName(`${stemOf(source.name)}${ext}`), result: r.value }, error: null });
    return r;
  }

  private failOutcome(error: string): Outcome<never> {
    this.patch({ error });
    return { ok: false, error };
  }

  /** The file or document that supplies what the working document lacks, for the same radio only. */
  private templateFor(doc: RadioDocument): Uint8Array | undefined {
    const t = this.state.template;
    const s = this.state.source;
    const pick = t ?? s;
    if (!pick || pick.kind !== 'file') return undefined;
    if (pick.detected && pick.detected.radio !== radioOf(doc)) return undefined;
    return pick.bytes;
  }

  async saveBuilt(platform: Platform): Promise<boolean> {
    const b = this.state.built;
    if (!b) return this.fail('build the file first');
    return platform.saveBytes(b.name, b.result.data, 'application/octet-stream');
  }

  // --- diff ---------------------------------------------------------------------------------------------------------

  /** Compare the opened file with a second file (opened by content like any other). */
  setSecond(name: string, bytes: Uint8Array): boolean {
    const source = this.state.source;
    if (!source || source.kind !== 'file') return this.fail('open a codeplug file first: the diff compares files');
    const detected = attempt(() => detect(bytes));
    if (!detected.ok) return this.fail(`${name}: ${detected.error}`);
    const second: SourceFile = { name, bytes, detected: detected.value, kind: 'file' };
    const d = attempt(() => diff(source.bytes, bytes));
    if (!d.ok) return this.fail(d.error);
    this.patch({ second, diff: d.value, diffLabel: `${source.name} ↔ ${name}`, error: null });
    return true;
  }

  async openSecondWith(platform: Platform): Promise<boolean> {
    const file = await platform.openFile({ title: 'Open the file to compare with' });
    if (!file) return false;
    return this.setSecond(file.name, file.bytes);
  }

  /**
   * Compare the opened file with the file built from the edits. `force` builds it although its check finds errors, which
   * is what a comparison of a file that already has errors needs; nothing is saved.
   */
  diffWithBuilt(force = false): boolean {
    const source = this.state.source;
    if (!source || source.kind !== 'file') return this.fail('open a codeplug file first: the diff compares files');
    const built = this.build(force ? { force } : {});
    if (!built.ok) return false;
    const d = attempt(() => diff(source.bytes, built.value.data));
    if (!d.ok) return this.fail(d.error);
    this.patch({ second: null, diff: d.value, diffLabel: `${source.name} ↔ built from the edited document`, error: null });
    return true;
  }

  // --- template + conversion ----------------------------------------------------------------------------------------

  /** A file of the target radio that conversion and builds merge into (its settings and slots stay). */
  setTemplate(name: string, bytes: Uint8Array): boolean {
    const detected = attempt(() => detect(bytes));
    if (!detected.ok) return this.fail(`${name}: ${detected.error}`);
    this.patch({ template: { name, bytes, detected: detected.value, kind: 'file' }, error: null });
    return true;
  }

  clearTemplate(): void {
    this.patch({ template: null });
  }

  /** Convert the working document to the other radio. With `to` the converted document is also built as a file. */
  convert(options: { region?: string; to?: string; force?: boolean } = {}): Outcome<ConvertResult> {
    const doc = this.state.document;
    const source = this.state.source;
    if (!doc || !source) return this.failOutcome('no file is open');
    const from = radioOf(doc);
    const target = otherRadio(from);
    const opts: ConvertOptions = {};
    const t = this.state.template;
    if (t && t.detected && t.detected.radio === target) opts.template = t.bytes;
    if (options.region) opts.region = options.region;
    if (options.to) opts.to = options.to;
    if (options.force) opts.force = true;
    const r = attempt(() => convert(doc, target, opts));
    if (!r.ok) return this.failOutcome(r.error);
    this.patch({ conversion: { from, to: target, result: r.value, baseName: source.name }, error: null });
    return r;
  }

  /** Make the converted document the working document (an undoable edit). The original file stays the diff base. */
  adoptConversion(): boolean {
    const c = this.state.conversion;
    if (!c) return this.fail('convert first');
    this.commit(c.result.document, `converted from ${c.from} to ${c.to}`);
    return true;
  }

  async saveConverted(platform: Platform, what: 'json' | 'yaml' | 'file'): Promise<boolean> {
    const c = this.state.conversion;
    if (!c) return this.fail('convert first');
    if (what === 'file') {
      const file = c.result.file;
      if (!file) return this.fail('no converted file was built: choose a target format before converting');
      return platform.saveBytes(convertedName(c.baseName, c.to, ''), file.data, 'application/octet-stream');
    }
    const doc = c.result.document;
    if (what === 'json') return platform.saveText(convertedName(c.baseName, c.to, '.json'), `${JSON.stringify(doc, null, 2)}\n`, 'application/json');
    const yaml = attempt(() => documentToYaml(doc));
    if (!yaml.ok) return this.fail(yaml.error);
    return platform.saveText(convertedName(c.baseName, c.to, '.yaml'), yaml.value, 'application/yaml');
  }

  // --- bytes --------------------------------------------------------------------------------------------------------

  /** The regions of the opened file (lazily; cached), or `null` for a document, which has no bytes. */
  byteMap(): Outcome<ByteMap> {
    const s = this.state.source;
    // no state is changed here: a view calls this while it renders
    if (!s || s.kind !== 'file') return { ok: false, error: 'a radio document has no bytes' };
    if (!this.regionCache || this.regionCache.bytes !== s.bytes) {
      const regions = attempt(() => loadRegions(s.bytes));
      if (!regions.ok) return regions;
      this.regionCache = { bytes: s.bytes, spaces: mapSpaces(s.bytes, regions.value) };
    }
    return { ok: true, value: this.regionCache.spaces };
  }

  // --- facts for the views ------------------------------------------------------------------------------------------

  get radio(): RadioName | null {
    const d = this.state.document;
    return d ? radioOf(d) : null;
  }

  get format(): string | undefined {
    const d = this.state.document;
    return d ? sourceFormat(d) : undefined;
  }

  hasUnknownHex(): boolean {
    const d = this.state.document;
    return d ? hasUnknownHex(d) : false;
  }
}

export function createSession(): Session {
  return new Session();
}
