// The shapes of what the functions return. Documents, findings, the spec version and protocol transcripts are
// generated from spec/schema/ (scripts/gen-types.mjs); the envelopes around them (what `detect`, `check`, `build`, ... wrap
// them in) are the shapes of the CLI's `--json` output, which has no schema of its own yet.
import type { Finding } from './generated/findings.js';
import type { Ft3185Document, Ftx1Document } from './generated/radio.js';
import type { SpecVersion } from './generated/version.js';

export type { Finding, Ft3185Document, Ftx1Document, SpecVersion };

/** A radio document (`spec/schema/radio.schema.json`): the one a file exports to and a build starts from. */
export type RadioDocument = Ftx1Document | Ft3185Document;

/** The two radios, as the protocol dictionaries name them. */
export type RadioKey = 'ftx1' | 'ft3185';

/** What `detect` found out about a file. */
export interface Detected {
  /** Format key of `spec/dictionary/fields.json` (`ftx1_rt`, `ft3185_image`, ...). */
  format: string;
  layout: string;
  /** `FTX-1` or `FT-3185`. */
  radio: string;
  size: number;
  /** RT documents: the image-state marker (`READIMAGE`, `NEWIMAGE-`, `OLDIMAGE-`). */
  image_state: string | null;
  /** microSD files: `MemList` or `Menu`. */
  sd_kind: string | null;
  /** Deviations that did not stop the identification (`check` reports them as findings). */
  notes: string[];
}

/** The result of `check`: findings are data, a file with errors is not an exception. */
export interface CheckReport {
  /** The format key the input was identified as; `null` for a radio document. */
  format: string | null;
  findings: Finding[];
  /** Rules that were not evaluated, with the reason. */
  notes: string[];
  /** No error finding; with `strict`, no finding at all. */
  ok: boolean;
}

/** The facts `info` reports (their keys depend on the format). */
export type InfoFacts = Record<string, unknown>;

/** The result of `build` (and of the file of `convert`). */
export interface BuildResult {
  bytes: Uint8Array;
  /** Error findings of the check of the built file (a check that could not run counts as one). */
  errors: number;
  warnings: number;
  /** What the builder changed or defaulted that the caller should tell the user. */
  notes: string[];
  findings: Finding[];
  /** Set when the check could not run on the built bytes (only with `force`). */
  check_failed?: string;
}

export interface ConvertResult {
  document: RadioDocument;
  notes: string[];
  /** The converted document built as a file; only when `to` was given. */
  file?: BuildResult;
}

export interface Difference {
  path: string;
  old: unknown;
  new: unknown;
}

export interface DiffReport {
  radio: string;
  named: Difference[];
  ranges: { offset: number; length: number; region: string }[];
  /** Why the byte comparison was not made (different formats or layouts). */
  bytes_skipped: string | null;
  differs: boolean;
}

/** `dump` of a region: its facts and the bytes as one hex string. */
export interface RegionDump {
  region: string;
  name: string;
  kind: string;
  format: string;
  offset: number;
  size: number;
  note: string | null;
  hex: string;
}

export interface ChannelsGetResult {
  radio: string;
  list: string;
  count: number;
  entries: Record<string, unknown>[];
}

export interface ChannelsSetResult {
  /** The edited document; the input is not changed. */
  document: RadioDocument;
  list: string;
  slot: number;
  created: boolean;
  changed: string[];
}

export interface ChannelsDeleteResult {
  document: RadioDocument;
  list: string;
  removed: number;
  slots: number[];
}

export interface SettingsGetResult {
  radio: string;
  setting: string | null;
  value: unknown;
}

export interface SettingsSetResult {
  document: RadioDocument;
  setting: string;
  old: unknown;
  new: unknown;
}

export interface DictLookupResult {
  count: number;
  entries: { dictionary: string; section: string; entry: Record<string, unknown> }[];
}

export interface DictSearchResult {
  total: number;
  shown: number;
  hits: { dictionary: string; section: string; key: string | null; name: unknown }[];
}

/** The serial settings of a radio (`link.serial` of its protocol dictionary). */
export interface LinkSettings {
  radio: RadioKey;
  baud: number;
  allowed_bauds: number[];
  data_bits: number;
  parity: 'none' | 'even' | 'odd';
  stop_bits: number;
  flow_control: 'none' | 'software' | 'hardware';
  /** The spec says DTR and RTS are set high after open. */
  assert_dtr_rts: boolean;
}

// ---- protocol machines ----------------------------------------------------------------------------------------------

/** Write these bytes to the port. `entry` is the dictionary entry (`R4`, ...) that admitted the frame. */
export interface SendAction {
  type: 'send';
  frame: Uint8Array;
  entry: string;
}
/** From now on wait up to `seconds` for input; if nothing completes the wait, call `tick(seconds)`. */
export interface WaitAction {
  type: 'wait';
  seconds: number;
}
/** Change the serial rate before anything else is sent. */
export interface SetBaudAction {
  type: 'set_baud';
  baud: number;
}
/** Store this backup, then call `backupSaved()` (write machines only; the package has none). */
export interface SaveBackupAction {
  type: 'save_backup';
  image: Uint8Array;
  ex: Record<string, string | null>;
  cat: Record<string, string | null>;
  identity: Record<string, unknown>;
}
/** How far the sequence is; it changes nothing that is sent. */
export interface ProgressAction {
  type: 'progress';
  phase: string;
  unit: string;
  done: number;
  total: number;
}
/** The sequence ran to its end. */
export interface DoneAction {
  type: 'done';
  /** `completed`, `dry_run` or `written_different`. */
  status: string;
  /** The image a read assembled. */
  image: Uint8Array | null;
  details: Record<string, unknown>;
}
/** The sequence stopped: `aborted` (by the radio or the link) or `refused` (it would not start or continue). */
export interface FailedAction {
  type: 'failed';
  status: 'aborted' | 'refused';
  reason: string;
  /** Why the gate refused a frame, when it did. */
  gate: string | null;
  message: string;
  details: Record<string, unknown>;
}

export type Action =
  | SendAction
  | WaitAction
  | SetBaudAction
  | SaveBackupAction
  | ProgressAction
  | DoneAction
  | FailedAction;

/** The events a driver feeds a machine with, and the actions that come back. */
export interface MachineLike {
  /** The gate path of the machine; a driver refuses anything but `read` on a real port. */
  readonly path: string;
  start(): Action[];
  feed(bytes: Uint8Array): Action[];
  tick(seconds: number): Action[];
  disconnected(): Action[];
  backupSaved(): Action[];
}
