// The shapes of what the functions return. Documents, findings, the spec version and protocol transcripts are generated
// from spec/schema/ (scripts/gen-types.mjs); the envelopes around them (what `detect`, `check`, `build`, ... wrap them in),
// the action records of the machines and the option objects are generated from the API contract of the bindings,
// spec/dictionary/binding_api.json (scripts/contract-ts.mjs), which the Python package is tested against as well.
import type { Action } from './generated/contract.js';
import type { Finding } from './generated/findings.js';
import type { Ft3185Document, Ftx1Document } from './generated/radio.js';
import type { SpecVersion } from './generated/version.js';

export type { Finding, Ft3185Document, Ftx1Document, SpecVersion };
export type * from './generated/contract.js';

/** The two radios, as the protocol dictionaries name them. */
export type RadioKey = 'ftx1' | 'ft3185';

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
