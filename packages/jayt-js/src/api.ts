// The functions of ADR 0015: bytes in, plain data out. Each one hands its arguments to the WebAssembly module and
// returns what the core answers; the only logic here is turning the options object into the module's arguments and
// the thrown errors into `JaytError`.
import { JaytError, guard } from './errors.js';
import type {
  BuildResult,
  ChannelsDeleteResult,
  ChannelsGetResult,
  ChannelsSetResult,
  CheckReport,
  ConvertResult,
  Detected,
  DictLookupResult,
  DictSearchResult,
  DiffReport,
  InfoFacts,
  LinkSettings,
  RadioDocument,
  RadioKey,
  RegionDump,
  SettingsGetResult,
  SettingsSetResult,
  SpecVersion,
} from './types.js';
import { wasm } from './wasm.js';

function bytesArg(value: unknown, what: string): Uint8Array {
  if (!(value instanceof Uint8Array)) {
    throw new JaytError('request', `${what} must be a Uint8Array (a Buffer is one)`);
  }
  return value;
}

function textArg(value: unknown, what: string): string {
  if (typeof value !== 'string') throw new JaytError('request', `${what} must be a string`);
  return value;
}

function opt<T>(value: T | undefined): T | null {
  return value ?? null;
}

// ---- files ---------------------------------------------------------------------------------------------------------------

/** Identify a file by its content (never by its name). */
export function detect(bytes: Uint8Array): Detected {
  return guard(() => wasm.detect(bytesArg(bytes, 'bytes')) as Detected);
}

export interface CheckOptions {
  /** Any finding, not only an error, makes `ok` false. */
  strict?: boolean;
}

/** Check a file, or a radio document (JSON or YAML as bytes), against the rules of the spec. */
export function check(bytes: Uint8Array, options: CheckOptions = {}): CheckReport {
  return guard(() => wasm.check(bytesArg(bytes, 'bytes'), options.strict ?? false) as CheckReport);
}

/** The facts of a file. */
export function info(bytes: Uint8Array): InfoFacts {
  return guard(() => wasm.info(bytesArg(bytes, 'bytes')) as InfoFacts);
}

export interface ExportOptions {
  /** Keep every byte the document can express (unknown ranges as `unknown_hex`). */
  lossless?: boolean;
  /** RadioCountry (a name such as `US` or `UK`, or its number) whose ARS table derives `tx_hz` of an ADMS-19 file. */
  country?: string;
}

/** The radio document of a file. */
export function exportDocument(bytes: Uint8Array, options: ExportOptions = {}): RadioDocument {
  return guard(
    () =>
      wasm.exportDocument(bytesArg(bytes, 'bytes'), options.lossless ?? false, opt(options.country)) as RadioDocument,
  );
}

export interface BuildOptions {
  /** The bytes of a file whose content the document is merged into (supplies what the document lacks). */
  template?: Uint8Array;
  /** Format key to build (`ftx1_rt`, `ft3185_image`, ...); default: `source.format` of the document. */
  to?: string;
  /** RadioCountry of an RT Systems import (the file does not store it). */
  country?: string;
  /** Region of an FT-3185 (`USA`, `Asia`, `Europe`) whose defaults a build without a template needs. */
  region?: string;
  /** Return the file although its check found errors. */
  force?: boolean;
}

/** Build the bytes of a file from a radio document (the CLI's `import`). The result is checked before it is returned. */
export function build(document: RadioDocument, options: BuildOptions = {}): BuildResult {
  return guard(
    () =>
      wasm.build(
        document,
        options.template === undefined ? null : bytesArg(options.template, 'template'),
        opt(options.to),
        opt(options.country),
        opt(options.region),
        options.force ?? false,
      ) as BuildResult,
  );
}

export interface ConvertOptions {
  /** An FT-3185 radio document, or the bytes of a file (or serialised document) jayt can read. */
  template?: RadioDocument | Uint8Array;
  /** Region of an FT-3185 whose defaults the built file needs (only with `to`). */
  region?: string;
  /** Also build the converted document as a file of this format. */
  to?: string;
  /** Return the file although its check found errors (only with `to`). */
  force?: boolean;
}

/** Convert a radio document to the other radio (`FTX-1` to `FT-3185` and back). */
export function convert(document: RadioDocument, toRadio: string, options: ConvertOptions = {}): ConvertResult {
  return guard(
    () =>
      wasm.convert(
        document,
        textArg(toRadio, 'toRadio'),
        options.template ?? null,
        opt(options.region),
        opt(options.to),
        options.force ?? false,
      ) as ConvertResult,
  );
}

/** Compare two files: the named values that differ and the byte ranges no named value explains. */
export function diff(oldBytes: Uint8Array, newBytes: Uint8Array): DiffReport {
  return guard(() => wasm.diff(bytesArg(oldBytes, 'old'), bytesArg(newBytes, 'new')) as DiffReport);
}

export interface DumpOptions {
  /** The decoded values of the region instead of its bytes. */
  decoded?: boolean;
}

/** One region of a file: its bytes as hex (`RegionDump`), or with `decoded` its decoded values. */
export function dump(bytes: Uint8Array, region: string, options?: { decoded?: false }): RegionDump;
export function dump(bytes: Uint8Array, region: string, options: { decoded: true }): Record<string, unknown>;
export function dump(bytes: Uint8Array, region: string, options: DumpOptions = {}): RegionDump | Record<string, unknown> {
  return guard(
    () =>
      wasm.dump(bytesArg(bytes, 'bytes'), textArg(region, 'region'), options.decoded ?? false) as
        | RegionDump
        | Record<string, unknown>,
  );
}

// ---- documents -------------------------------------------------------------------------------------------------------------

/** The YAML text of a radio document (stable layout). */
export function documentToYaml(document: RadioDocument): string {
  return guard(() => wasm.documentToYaml(document));
}

/** A radio document from its YAML text. */
export function documentFromYaml(text: string): RadioDocument {
  return guard(() => wasm.documentFromYaml(textArg(text, 'text')) as RadioDocument);
}

export interface ListOption {
  /** `channels` (default) or `pms`. */
  list?: string;
}

/** Entries of `channels` or `pms`; `slots` selects some, default all. */
export function channelsGet(
  document: RadioDocument,
  options: ListOption & { slots?: number[] } = {},
): ChannelsGetResult {
  return guard(() => wasm.channelsGet(document, opt(options.list), options.slots ?? null) as ChannelsGetResult);
}

/** Set fields of the entry in `slot` (a `channels` slot without an entry gets a new one). Returns the edited document. */
export function channelsSet(
  document: RadioDocument,
  slot: number,
  fields: Record<string, unknown>,
  options: ListOption = {},
): ChannelsSetResult {
  return guard(() => wasm.channelsSet(document, slot, fields, opt(options.list)) as ChannelsSetResult);
}

/** Remove the entries in `slots`. Returns the edited document. */
export function channelsDelete(document: RadioDocument, slots: number[], options: ListOption = {}): ChannelsDeleteResult {
  return guard(() => wasm.channelsDelete(document, slots, opt(options.list)) as ChannelsDeleteResult);
}

/** One setting of the document by path, or all of them. */
export function settingsGet(document: RadioDocument, setting?: string): SettingsGetResult {
  return guard(() => wasm.settingsGet(document, opt(setting)) as SettingsGetResult);
}

/** Set one setting by path. Returns the edited document. */
export function settingsSet(document: RadioDocument, setting: string, value: unknown): SettingsSetResult {
  return guard(() => wasm.settingsSet(document, textArg(setting, 'setting'), value) as SettingsSetResult);
}

// ---- the spec -----------------------------------------------------------------------------------------------------------------

/** The version of the embedded spec. */
export function specVersion(): SpecVersion {
  return guard(() => wasm.specVersion() as SpecVersion);
}

/** Dictionary entries whose key, code or id is `key`. */
export function dictLookup(key: string, options: { limit?: number } = {}): DictLookupResult {
  return guard(() => wasm.dictLookup(textArg(key, 'key'), opt(options.limit)) as DictLookupResult);
}

/** Dictionary entries whose key, name or documentation contains every word of `query`. */
export function dictSearch(query: string, options: { limit?: number } = {}): DictSearchResult {
  return guard(() => wasm.dictSearch(textArg(query, 'query'), opt(options.limit)) as DictSearchResult);
}

/** Describe a CAT command (or a whole frame) of a radio's protocol dictionary, and what the gates say about a frame. */
export function catDescribe(command: string, options: { radio?: string } = {}): Record<string, unknown> {
  return guard(() => wasm.catDescribe(textArg(command, 'command'), opt(options.radio)) as Record<string, unknown>);
}

/** The CTCSS tones, DCS codes and tone modes of the spec, for one radio (`FTX-1`, `FT-3185`) or both. */
export function tones(options: { radio?: string } = {}): Record<string, unknown> {
  return guard(() => wasm.tones(opt(options.radio)) as Record<string, unknown>);
}

/** The serial settings of a radio, which a transport needs to open a port. */
export function linkSettings(radio: RadioKey): LinkSettings {
  return guard(() => wasm.linkSettings(textArg(radio, 'radio')) as LinkSettings);
}
