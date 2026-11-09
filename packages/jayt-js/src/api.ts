// The functions of ADR 0015: bytes in, plain data out. Each one hands its arguments to the WebAssembly module and
// returns what the core answers; the only logic here is turning the options object into the module's arguments and
// the thrown errors into `JaytError`. The functions, their arguments and results are those of the API contract
// (spec/dictionary/binding_api.json): required arguments are positional, optional ones are properties of the trailing
// options object, whose property names are checked against the contract's (an unknown one is a `request` error).
import { JaytError, guard } from './errors.js';
import { FUNCTION_OPTIONS } from './generated/contract.js';
import type {
  BuildOptions,
  BuildResult,
  CatDescribeOptions,
  ChannelListsResult,
  ChannelsDeleteOptions,
  ChannelsDeleteResult,
  ChannelsGetOptions,
  ChannelsGetResult,
  ChannelsSetOptions,
  ChannelsSetResult,
  CheckOptions,
  CheckReport,
  ClassifiedPort,
  ConvertOptions,
  ConvertResult,
  Detected,
  DictLookupOptions,
  DictLookupResult,
  DictSearchOptions,
  DictSearchResult,
  DiffReport,
  DumpOptions,
  ExportDocumentOptions,
  LinkSettings,
  PortDescription,
  RadioDocument,
  RegionDump,
  RegionInfo,
  SettingsGetOptions,
  SettingsGetResult,
  SettingsSetResult,
  SpecVersionResult,
  TonesOptions,
} from './generated/contract.js';
import type { RadioKey } from './types.js';
import { wasm } from './wasm.js';

export type {
  BuildOptions,
  CatDescribeOptions,
  ChannelsDeleteOptions,
  ChannelsGetOptions,
  ChannelsSetOptions,
  CheckOptions,
  ConvertOptions,
  DictLookupOptions,
  DictSearchOptions,
  DumpOptions,
  ExportDocumentOptions,
  ExportDocumentOptions as ExportOptions,
  SettingsGetOptions,
  TonesOptions,
};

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

/** The options object of `fn`: a plain object whose properties are among the optional arguments of the contract. */
function options<T extends object>(fn: string, given: T | undefined): T {
  if (given === undefined) return {} as T;
  if (typeof given !== 'object' || given === null || Array.isArray(given)) {
    throw new JaytError('request', `${fn}: the options must be an object`);
  }
  const known = FUNCTION_OPTIONS[fn] ?? [];
  const unknown = Object.keys(given).filter((k) => !known.includes(k));
  if (unknown.length > 0) {
    throw new JaytError('request', `${fn}: unknown option ${unknown.map((k) => JSON.stringify(k)).join(', ')} (${known.join(', ') || 'none'})`);
  }
  return given;
}

/** A built file: the module hands the facts of its check, the bytes come as `Uint8Array` under `data`. */
function built(value: unknown): BuildResult {
  return value as BuildResult;
}

// ---- files ---------------------------------------------------------------------------------------------------------------

/** Identify a file by its content (never by its name). */
export function detect(bytes: Uint8Array): Detected {
  return guard(() => wasm.detect(bytesArg(bytes, 'bytes')) as Detected);
}

/** Check a file, or a radio document (JSON or YAML as bytes), against the rules of the spec. */
export function check(bytes: Uint8Array, opts?: CheckOptions): CheckReport {
  return guard(() => wasm.check(bytesArg(bytes, 'bytes'), options('check', opts).strict ?? false) as CheckReport);
}

/** The facts of a file (their keys depend on the format). */
export function info(bytes: Uint8Array): Record<string, unknown> {
  return guard(() => wasm.info(bytesArg(bytes, 'bytes')) as Record<string, unknown>);
}

/** The radio document of a file. */
export function exportDocument(bytes: Uint8Array, opts?: ExportDocumentOptions): RadioDocument {
  return guard(() => {
    const o = options('exportDocument', opts);
    return wasm.exportDocument(bytesArg(bytes, 'bytes'), o.lossless ?? false, opt(o.country)) as RadioDocument;
  });
}

/** Build the bytes of a file from a radio document (the CLI's `import`). The result is checked before it is returned. */
export function build(document: RadioDocument, opts?: BuildOptions): BuildResult {
  return guard(() => {
    const o = options('build', opts);
    return built(
      wasm.build(document, opt(o.template), opt(o.to), opt(o.country), opt(o.region), o.force ?? false),
    );
  });
}

/** Convert a radio document to the other radio (`FTX-1` to `FT-3185` and back); with `to` also build the file. */
export function convert(document: RadioDocument, toRadio: string, opts?: ConvertOptions): ConvertResult {
  return guard(() => {
    const o = options('convert', opts);
    return wasm.convert(
      document,
      textArg(toRadio, 'toRadio'),
      opt(o.template),
      opt(o.region),
      opt(o.to),
      o.force ?? false,
    ) as ConvertResult;
  });
}

/** Compare two files: the named values that differ and the byte ranges no named value explains. */
export function diff(oldBytes: Uint8Array, newBytes: Uint8Array): DiffReport {
  return guard(() => wasm.diff(bytesArg(oldBytes, 'old'), bytesArg(newBytes, 'new')) as DiffReport);
}

/** One region of a file: its bytes as hex (`RegionDump`), or with `decoded` its decoded values. */
export function dump(bytes: Uint8Array, region: string, opts?: { decoded?: false }): RegionDump;
export function dump(bytes: Uint8Array, region: string, opts: { decoded: true }): unknown;
export function dump(bytes: Uint8Array, region: string, opts?: DumpOptions): RegionDump | unknown {
  return guard(
    () =>
      wasm.dump(bytesArg(bytes, 'bytes'), textArg(region, 'region'), options('dump', opts).decoded ?? false) as
        | RegionDump
        | unknown,
  );
}

// ---- documents -------------------------------------------------------------------------------------------------------------

/** The regions of a file in the spec's tiling: kind, place, parent (from the spec) and offset space of each. */
export function regions(bytes: Uint8Array): RegionInfo[] {
  return guard(() => wasm.regions(bytesArg(bytes, 'bytes')) as RegionInfo[]);
}

/** The YAML text of a radio document (stable layout). */
export function documentToYaml(document: RadioDocument): string {
  return guard(() => wasm.documentToYaml(document));
}

/** A radio document from its YAML text. */
export function documentFromYaml(text: string): RadioDocument {
  return guard(() => wasm.documentFromYaml(textArg(text, 'text')) as RadioDocument);
}

/** The lists of a radio's document that `channelsGet` / `channelsSet` / `channelsDelete` address, from the document schema. */
export function channelLists(radio: RadioKey): ChannelListsResult {
  return guard(() => wasm.channelLists(textArg(radio, 'radio')) as ChannelListsResult);
}

/** Entries of a list (`channels`, `pms`, `home`, `special.wx`, ...; see `channelLists`); `slots` selects some by address, default all. */
export function channelsGet(document: RadioDocument, opts?: ChannelsGetOptions): ChannelsGetResult {
  return guard(() => {
    const o = options('channelsGet', opts);
    return wasm.channelsGet(document, opt(o.list), opt(o.slots)) as ChannelsGetResult;
  });
}

/** Set fields of the entry at an address of a list (a `channels` slot without an entry gets a new one). Returns the edited document. */
export function channelsSet(
  document: RadioDocument,
  slot: number,
  fields: Record<string, unknown>,
  opts?: ChannelsSetOptions,
): ChannelsSetResult {
  return guard(() => wasm.channelsSet(document, slot, fields, opt(options('channelsSet', opts).list)) as ChannelsSetResult);
}

/** Remove the entries in `slots` of a list that allows it (`channelLists`: `delete`). Returns the edited document. */
export function channelsDelete(document: RadioDocument, slots: number[], opts?: ChannelsDeleteOptions): ChannelsDeleteResult {
  return guard(() => wasm.channelsDelete(document, slots, opt(options('channelsDelete', opts).list)) as ChannelsDeleteResult);
}

/** One setting of the document by path, or all of them. */
export function settingsGet(document: RadioDocument, opts?: SettingsGetOptions): SettingsGetResult {
  return guard(() => wasm.settingsGet(document, opt(options('settingsGet', opts).setting)) as SettingsGetResult);
}

/** Set one setting by path. Returns the edited document. */
export function settingsSet(document: RadioDocument, setting: string, value: unknown): SettingsSetResult {
  return guard(() => wasm.settingsSet(document, textArg(setting, 'setting'), value) as SettingsSetResult);
}

// ---- the spec -----------------------------------------------------------------------------------------------------------------

/** The version of the embedded spec. */
export function specVersion(): SpecVersionResult {
  return guard(() => wasm.specVersion() as SpecVersionResult);
}

/** Dictionary entries whose key, code or id is `key`. */
export function dictLookup(key: string, opts?: DictLookupOptions): DictLookupResult {
  return guard(() => wasm.dictLookup(textArg(key, 'key'), opt(options('dictLookup', opts).limit)) as DictLookupResult);
}

/** Dictionary entries whose key, name or documentation contains every word of `query`. */
export function dictSearch(query: string, opts?: DictSearchOptions): DictSearchResult {
  return guard(() => wasm.dictSearch(textArg(query, 'query'), opt(options('dictSearch', opts).limit)) as DictSearchResult);
}

/** Describe a CAT command (or a whole frame) of a radio's protocol dictionary, and what the gates say about a frame. */
export function catDescribe(command: string, opts?: CatDescribeOptions): Record<string, unknown> {
  return guard(
    () =>
      wasm.catDescribe(textArg(command, 'command'), opt(options('catDescribe', opts).radio)) as Record<string, unknown>,
  );
}

/** The CTCSS tones, DCS codes and tone modes of the spec, for one radio (`FTX-1`, `FT-3185`) or both. */
export function tones(opts?: TonesOptions): Record<string, unknown> {
  return guard(() => wasm.tones(opt(options('tones', opts).radio)) as Record<string, unknown>);
}

// ---- links and ports ------------------------------------------------------------------------------------------------------------

/** The serial settings of a radio, which a transport needs to open a port. */
export function linkSettings(radio: RadioKey): LinkSettings {
  return guard(() => wasm.linkSettings(textArg(radio, 'radio')) as LinkSettings);
}

/** Which of the described serial ports can be a radio's programming port. Pure: opens nothing. */
export function classifyPorts(ports: PortDescription[]): ClassifiedPort[] {
  return guard(() => wasm.classifyPorts(ports) as ClassifiedPort[]);
}
