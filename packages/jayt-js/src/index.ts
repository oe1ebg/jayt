// `jayt` for JavaScript (SPEC R14, ADR 0015): the Rust core compiled to WebAssembly behind plain functions and the
// protocol machines as objects. Documents are plain objects typed by the generated types of `spec/schema/`; files are
// `Uint8Array`; errors are `JaytError`.
//
// Transports are separate entry points so that this one needs no browser or Node serial API:
// `jayt/webserial` and `jayt/node-serial`.
export {
  build,
  catDescribe,
  channelLists,
  channelsDelete,
  channelsGet,
  channelsSet,
  check,
  classifyPorts,
  convert,
  detect,
  dictLookup,
  dictSearch,
  diff,
  documentFromYaml,
  documentToYaml,
  dump,
  exportDocument,
  exportDocument as export,
  info,
  linkSettings,
  regions,
  settingsGet,
  settingsSet,
  specVersion,
  tones,
} from './api.js';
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
  ExportOptions,
  SettingsGetOptions,
  TonesOptions,
} from './api.js';
export { ERROR_KINDS, JaytError } from './errors.js';
export type { JaytErrorDetails, JaytErrorKind } from './errors.js';
export { Ft3185Read, Ft3185Write, Ftx1Identify, Ftx1Read, Ftx1Write, Machine } from './machines.js';
export type {
  Baud,
  Ft3185WriteOptions,
  Ftx1IdentifyOptions,
  Ftx1ReadOptions,
  Ftx1WriteOptions,
} from './machines.js';
export { Recorder, sha256Hex } from './capture.js';
export type { CaptureMeta, ProtocolTranscript } from './capture.js';
export { MAX_STEPS, runMachine } from './driver.js';
export type { End, RunOptions, Transport } from './driver.js';
export type * from './types.js';
