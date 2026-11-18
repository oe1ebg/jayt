// The radio side of the UI, over the optional `Platform.radio`. The web viewer has none; the desktop host provides one. List
// the ports, identify, read an image; and, where the host has them, the steps of a write (plan, backup folder, typed
// confirmation, write), which the host refuses on every real port in this build. No frame is built here.
import { classifyPorts } from 'jayt';
import type { ClassifiedPort, RadioKey } from 'jayt';
import { attempt, describeError } from './errors.js';
import type { Outcome } from './errors.js';
import facts from './generated/radio-facts.json';
import type { OpenedFile, Platform, ProgressAction, ReadCapture, ReadRequest, WritePlan, WriteResult } from './platform.js';
import type { Session } from './session.js';

/** The ports worth offering to the user as a programming port (jayt's classification, pure). */
export async function offeredPorts(platform: Platform): Promise<Outcome<ClassifiedPort[]>> {
  if (!platform.radio) return { ok: false, error: 'this host cannot talk to a radio' };
  try {
    const ports = await platform.radio.listPorts();
    const classified = attempt(() => classifyPorts(ports));
    if (!classified.ok) return classified;
    return { ok: true, value: classified.value.filter((p) => p.offered) };
  } catch (e) {
    return { ok: false, error: describeError(e) };
  }
}

/** Let the user choose a port (hosts with a port dialog, i.e. WebSerial) and say what jayt makes of it; `null` on cancel. */
export async function chosenPort(platform: Platform): Promise<Outcome<ClassifiedPort | null>> {
  const choose = platform.radio?.choosePort;
  if (!platform.radio || !choose) return { ok: false, error: 'this host has no port dialog' };
  try {
    const description = await choose.call(platform.radio);
    if (!description) return { ok: true, value: null };
    const classified = attempt(() => classifyPorts([description]));
    if (!classified.ok) return classified;
    return { ok: true, value: classified.value[0] ?? null };
  } catch (e) {
    return { ok: false, error: describeError(e) };
  }
}

export function progressText(p: ProgressAction): string {
  const pct = p.total > 0 ? ` ${Math.floor((100 * p.done) / p.total)} %` : '';
  return `${p.phase}: ${p.done} of ${p.total} ${p.unit}${pct}`;
}

/** What a progress bar needs: the phase and counts as text, and the position (`percent` is `null` while the total is unknown). */
export interface ProgressView {
  /** `read: 12 of 128 blocks`; the percentage is shown next to the bar, not in this text. */
  label: string;
  percent: number | null;
  value: number;
  max: number;
}

export function progressView(p: ProgressAction): ProgressView {
  const label = `${p.phase}: ${p.done} of ${p.total} ${p.unit}`;
  if (!(p.total > 0)) return { label, percent: null, value: 0, max: 1 };
  const done = Math.min(Math.max(p.done, 0), p.total);
  return { label, percent: Math.floor((100 * done) / p.total), value: done, max: p.total };
}

/** What a read or write reports while it runs: the line of text, and the action it was made from (for a progress bar). */
export type ProgressCallback = (text: string, action: ProgressAction) => void;

/** The radio a port's classification names (an FT-3185 clone port, an FTX-1 CAT-1 port); `null` when it names none. */
export function radioOfPort(ports: ClassifiedPort[], name: string): { radio: RadioKey; name: string } | null {
  const p = ports.find((x) => x.name === name);
  if (!p || (p.radio !== 'ftx1' && p.radio !== 'ft3185')) return null;
  return { radio: p.radio, name: p.radio_name ?? (p.radio === 'ft3185' ? facts.ft3185.radio : facts.ftx1.radio) };
}

/**
 * What the person at the radio does while a read or write waits for it, in the spec's words (`operator_hints` of the
 * sequences in the protocol dictionary, generated into the facts). The FTX-1 has none.
 */
export function operatorHints(radio: RadioKey, direction: 'read' | 'write'): string[] {
  return radio === 'ft3185' ? [...facts.ft3185.operator_hints[direction]] : [];
}

/** The hints for the write a plan describes (its model name tells the radio). */
export function planOperatorHints(plan: WritePlan | null): string[] {
  return plan !== null && plan.model === facts.ft3185.radio ? operatorHints('ft3185', 'write') : [];
}

/** A read opt-in the spec defines for the read path, as the Radio tab offers it. */
export interface ReadOptIn {
  /** The key of `opt_ins` in the protocol dictionary; this is what goes to the core. */
  key: string;
  /** The label of the allowlist entry the opt-in opens (from the spec). */
  label: string;
  /** What it opens, in the spec's words. */
  doc: string;
}

/**
 * The opt-ins of the FTX-1 read path (`cat_settings`, `p105`), with the label and text of the entries they open. They are
 * generated from `read_allowlist` of the protocol dictionary (scripts/gen-menu.mjs); the FT-3185 clone receive has none.
 */
export function readOptIns(radio: RadioKey): ReadOptIn[] {
  return radio === 'ftx1' ? facts.ftx1.read_opt_ins.map((o) => ({ ...o })) : [];
}

/** `V01-10` from `0110`, in the form the dictionary's `identity.version` gives; `null` without a usable answer. */
function firmwareText(details: Record<string, unknown>): string | null {
  const v = facts.ftx1.identity.version;
  const ve = details['ve'];
  const raw = typeof ve === 'object' && ve !== null ? (ve as Record<string, unknown>)[String(v.unit)] : undefined;
  if (typeof raw !== 'string' || raw.length <= v.major_digits) return null;
  return v.display.replace('{major}', raw.slice(0, v.major_digits)).replace('{minor}', raw.slice(v.major_digits));
}

function variantName(details: Record<string, unknown>): string {
  const key = typeof details['variant'] === 'string' ? details['variant'] : 'unknown';
  return facts.ftx1.identity.variants.find((x) => x.key === key)?.name ?? 'variant unknown';
}

/**
 * `FTX-1 (Optima) — firmware V01-10 — PORT` from the `details` of an identify, as the command-line tool and the desktop
 * commands word it (names and form from the spec); `null` unless the radio answered ID. A `display` the host already
 * made (the desktop's Rust side) is used as it is.
 */
export function identityLine(details: Record<string, unknown>, port?: string): string | null {
  if (typeof details['display'] === 'string' && details['display'] !== '') return details['display'];
  if (typeof details['id'] !== 'string') return null;
  const parts = [`${facts.ftx1.radio} (${variantName(details)})`];
  const firmware = firmwareText(details);
  if (firmware) parts.push(`firmware ${firmware}`);
  if (port) parts.push(port);
  return parts.join(' — ');
}

export interface Identity {
  /** The readable line, `FTX-1 (Optima) — firmware V01-10 — PORT`. */
  line: string;
  /** The key details, label and value, for a small table. */
  rows: [string, string][];
}

const show = (v: unknown): string => (typeof v === 'string' ? v : v === null || v === undefined ? '-' : JSON.stringify(v));

/** What an identify answered, as text: the line and the key details. `null` when the radio gave no ID answer. */
export function describeIdentity(details: Record<string, unknown>, port?: string): Identity | null {
  const line = identityLine(details, port);
  if (line === null) return null;
  const rows: [string, string][] = [];
  if (typeof details['id'] === 'string') rows.push(['ID answer', details['id']]);
  if (typeof details['model'] === 'string') rows.push(['Model code', details['model']]);
  rows.push(['Variant', variantName(details)]);
  const firmware = firmwareText(details);
  if (firmware) rows.push(['Firmware', firmware]);
  const ve = details['ve'];
  if (typeof ve === 'object' && ve !== null) {
    const units = Object.entries(ve as Record<string, unknown>)
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([unit, value]) => `VE${unit} ${show(value)}`);
    if (units.length > 0) rows.push(['Firmware units', units.join(', ')]);
  }
  return { line, rows };
}

/** Ask an FTX-1 who it is (the identity reads of the read allowlist and nothing else). Errors are shown like read errors. */
export async function identifyRadio(platform: Platform, port: string, radio: RadioKey): Promise<Outcome<Identity>> {
  if (!platform.radio) return { ok: false, error: 'this host cannot talk to a radio' };
  if (radio !== 'ftx1') return { ok: false, error: 'only the FTX-1 can be identified; the FT-3185 starts its clone transfer itself' };
  try {
    const details = await platform.radio.identify(port, radio);
    const identity = describeIdentity(details, port);
    if (!identity) return { ok: false, error: 'the radio did not answer the ID request; check the cable, the radio and the port' };
    return { ok: true, value: identity };
  } catch (e) {
    return { ok: false, error: describeError(e) };
  }
}

/** An EX key the FTX-1 read can take after the plan, as the picker lists it (generated from the spec, menu order). */
export interface ExKeyChoice {
  /** `PP-QQ-RR`, what goes to the core. */
  key: string;
  /** The menu item's name. */
  name: string;
}

/** The EX keys to offer: the `ex_read` entry R5 of the read allowlist that the menu has (generated); the FT-3185 has none. */
export function exKeyChoices(radio: 'ftx1' | 'ft3185' | string): ExKeyChoice[] {
  return radio === 'ftx1' ? facts.ftx1.ex_keys.map((k) => ({ ...k })) : [];
}

/** The choices whose key or name contains `filter`, ignoring case; an empty or blank filter keeps them all. */
export function filterExKeys(choices: ExKeyChoice[], filter: string): ExKeyChoice[] {
  const needle = filter.trim().toLowerCase();
  if (needle === '') return choices;
  return choices.filter((c) => c.key.toLowerCase().includes(needle) || c.name.toLowerCase().includes(needle));
}

/** What an FTX-1 read reads: the whole image, the channel memory areas, or no image at all. */
export type ReadPlan = 'rt' | 'adms' | 'none';

export interface ReadPlanInfo {
  id: ReadPlan;
  label: string;
  meaning: string;
}

export const READ_PLANS: ReadonlyArray<ReadPlanInfo> = [
  { id: 'rt', label: 'Whole image (RT)', meaning: 'whole image (126 blocks of 1024 bytes)' },
  { id: 'adms', label: 'ADMS channels', meaning: 'channel memory areas only (102 requests over MEM-CH, MEM-CH INFO and HOME)' },
  { id: 'none', label: 'No image', meaning: 'no image, only the chosen extras' },
];

export function readPlanInfo(plan: ReadPlan): ReadPlanInfo {
  return READ_PLANS.find((p) => p.id === plan) ?? (READ_PLANS[0] as ReadPlanInfo);
}

export interface ReadOptions {
  baud?: 'auto' | number;
  /** `rt` (or none given) is the default and adds nothing to the request. */
  plan?: ReadPlan;
  /** EX keys to read after the plan (`exKeyChoices` lists the ones to offer); passed on as given, the core checks them. */
  exKeys?: string[];
  /** Read opt-ins by key (`readOptIns(radio)` lists the ones to offer); passed on as given, the core checks them. */
  optIns?: string[];
  /** Record the exchange; `onCapture` receives the recording when the read has ended, whatever the outcome. */
  capture?: boolean;
  onCapture?: (capture: ReadCapture) => void;
}

/** Offer a recording for saving; `true` when it was saved (a host that saved it already says where in the capture). */
export async function saveCapture(platform: Platform, capture: ReadCapture): Promise<boolean> {
  if (capture.kind === 'saved') return capture.path !== null;
  return platform.saveText(capture.name, capture.text, 'application/json');
}

/** Read an image from a radio and return it as a file the session can open. Needs the owner's go in the host (docs/SAFETY.md). */
export async function readFromRadio(
  platform: Platform,
  port: string,
  radio: RadioKey,
  onProgress: ProgressCallback = () => undefined,
  options: ReadOptions = {},
): Promise<Outcome<OpenedFile>> {
  if (!platform.radio) return { ok: false, error: 'this host cannot talk to a radio' };
  const request: ReadRequest = { port, radio };
  if (options.baud !== undefined) request.baud = options.baud;
  if (options.plan !== undefined && options.plan !== 'rt') request.plan = options.plan;
  if (options.exKeys !== undefined && options.exKeys.length > 0) request.exKeys = [...options.exKeys];
  // the keys go to the host as given, never filtered or turned into frames here: the core refuses a key the read path lacks
  if (options.optIns !== undefined && options.optIns.length > 0) request.optIns = [...options.optIns];
  if (options.capture) request.capture = true;
  try {
    const result = await platform.radio.read(request, (p) => onProgress(progressText(p), p), options.onCapture);
    if (result.image === null) return { ok: false, error: 'this read produced no image' };
    return { ok: true, value: { name: `${radio}-read.bin`, bytes: result.image } };
  } catch (e) {
    return { ok: false, error: describeError(e) };
  }
}

/**
 * Read from a radio and open the image in the session. The result of the read (the image and the recording, if any) is kept
 * in `session.lastRead`, which outlives the Radio tab: the user can come back to it and save the image after the app has
 * switched to the Overview. `opened` tells whether the session took the image as a file.
 */
export async function readIntoSession(
  platform: Platform,
  session: Session,
  port: string,
  radio: RadioKey,
  onProgress: ProgressCallback = () => undefined,
  options: ReadOptions = {},
): Promise<Outcome<{ file: OpenedFile; opened: boolean }>> {
  session.lastRead.set({ image: null, capture: null, captureNote: '' });
  const r = await readFromRadio(platform, port, radio, onProgress, {
    ...options,
    onCapture: (c) => {
      const note = c.kind === 'saved' ? (c.path ? `The recording was saved to ${c.path}.` : 'The recording was not saved.') : '';
      session.lastRead.update((l) => ({ image: l?.image ?? null, capture: c, captureNote: note }));
      options.onCapture?.(c);
    },
  });
  if (!r.ok) return r;
  session.lastRead.update((l) => ({ image: r.value, capture: l?.capture ?? null, captureNote: l?.captureNote ?? '' }));
  return { ok: true, value: { file: r.value, opened: session.open(r.value.name, r.value.bytes) } };
}

/** Offer the image of the last read for saving; `false` when there is none or the user cancels. */
export async function saveLastImage(platform: Platform, session: Session): Promise<boolean> {
  const image = session.lastRead.get()?.image;
  return image ? platform.saveBytes(image.name, image.bytes) : false;
}

/** Offer the recording of the last read for saving, and keep the answer as the note shown beside it. */
export async function saveLastRecording(platform: Platform, session: Session): Promise<void> {
  const last = session.lastRead.get();
  if (!last?.capture) return;
  const saved = await saveCapture(platform, last.capture);
  session.lastRead.set({ ...last, captureNote: saved ? 'The recording was saved.' : 'The recording was not saved.' });
}

// ---- the write flow (desktop) ----------------------------------------------------------------------------------------

/** Does the host offer the write flow (plan, write, and a backup step: a folder or a download)? The web platform does not. */
export function hasWriteFlow(platform: Platform): boolean {
  const r = platform.radio;
  const backup = !!r && (typeof r.chooseBackupDir === 'function' || typeof r.downloadBackup === 'function');
  return !!r && typeof r.planWrite === 'function' && backup && typeof r.write === 'function';
}

/** Let the host provide the backup as a download; `null` value: cancelled. Else the name the host offered. */
export async function downloadBackupFile(platform: Platform, plan: WritePlan): Promise<Outcome<string | null>> {
  const download = platform.radio?.downloadBackup;
  if (!platform.radio || !download) return { ok: false, error: 'this host cannot provide a backup download' };
  if (!isWritablePlan(plan)) return { ok: false, error: 'the plan was refused; there is nothing to write' };
  try {
    return { ok: true, value: await download.call(platform.radio, { planId: plan.planId }) };
  } catch (e) {
    return { ok: false, error: describeError(e) };
  }
}

/** Ask the host to plan a write: the user picks the image in the host's dialog. `null` value: the user cancelled. */
export async function planImageWrite(platform: Platform, port: string): Promise<Outcome<WritePlan | null>> {
  const plan = platform.radio?.planWrite;
  if (!platform.radio || !plan) return { ok: false, error: 'this host cannot write to a radio' };
  if (!port) return { ok: false, error: 'choose the port of the radio first' };
  try {
    return { ok: true, value: await plan.call(platform.radio, { port }) };
  } catch (e) {
    return { ok: false, error: describeError(e) };
  }
}

/** Let the user choose the folder for the backups; `null` value: cancelled. */
export async function chooseBackupFolder(platform: Platform): Promise<Outcome<string | null>> {
  const choose = platform.radio?.chooseBackupDir;
  if (!platform.radio || !choose) return { ok: false, error: 'this host cannot write to a radio' };
  try {
    return { ok: true, value: await choose.call(platform.radio) };
  } catch (e) {
    return { ok: false, error: describeError(e) };
  }
}

/** The plan can be written: the machine accepted it (it has an id). A refused plan has none. */
export function isWritablePlan(plan: WritePlan | null): plan is WritePlan & { planId: string } {
  return plan !== null && plan.status === 'dry_run' && plan.planId !== null;
}

/** The typed text confirms the write: exactly the model name of the plan (no trimming, no case folding). */
export function confirmationMatches(plan: WritePlan | null, typed: string): boolean {
  return plan !== null && plan.confirmation !== '' && typed === plan.confirmation;
}

/** Everything the Write button needs, in the order the user does it. */
export interface WriteReadiness {
  ready: boolean;
  /** What is still missing, as a sentence; empty when `ready`. */
  missing: string;
}

export function writeReadiness(plan: WritePlan | null, backupDir: string | null, typed: string, busy: boolean): WriteReadiness {
  if (busy) return { ready: false, missing: 'a radio operation is running' };
  if (plan === null) return { ready: false, missing: 'choose the image to write and look at the plan' };
  if (!isWritablePlan(plan)) return { ready: false, missing: 'the plan was refused; there is nothing to write' };
  if (!backupDir) return { ready: false, missing: 'choose the folder for the backup' };
  if (!confirmationMatches(plan, typed)) return { ready: false, missing: `type ${plan.confirmation} to confirm` };
  return { ready: true, missing: '' };
}

/** The plan as lines of text for the user to read before anything is sent: label and value. */
export function describePlan(plan: WritePlan): [string, string][] {
  const rows: [string, string][] = [
    ['Image', `${plan.fileName} (${plan.targetFormat}, ${plan.targetBytes} bytes)`],
    ['SHA-256', plan.targetSha256],
    ['Radio', `${plan.model} on ${plan.port}`],
  ];
  const blocks = plan.details['planned_blocks'];
  if (typeof blocks === 'number') rows.push(['Planned blocks', String(blocks)]);
  if (plan.ranges.length > 0) {
    const shown = plan.ranges.length > 8 ? `${plan.ranges.slice(0, 8).join(', ')}, ... (${plan.ranges.length} in all)` : plan.ranges.join(', ');
    rows.push(['Address ranges', shown]);
  }
  rows.push(['Write', plan.allBlocks ? 'every planned block' : 'only the planned blocks that differ from the backup']);
  if (plan.optIns.length > 0) rows.push(['Opt-ins', plan.optIns.join(', ')]);
  rows.push(['Frames sent so far', String(plan.frames)]);
  return rows;
}

/** The sentence the Radio tab shows for a plan the machine refused. */
export function planRefusalText(plan: WritePlan): string {
  return `The plan was refused${plan.reason ? ` (${plan.reason})` : ''}: nothing was opened or sent and there is nothing to write.`;
}

/** Write with the plan. The typed text is checked here first, so a wrong text never reaches the host; the host checks it again. */
export async function writeToRadio(
  platform: Platform,
  plan: WritePlan,
  typed: string,
  onProgress: ProgressCallback = () => undefined,
): Promise<Outcome<WriteResult>> {
  const write = platform.radio?.write;
  if (!platform.radio || !write) return { ok: false, error: 'this host cannot write to a radio' };
  if (!isWritablePlan(plan)) return { ok: false, error: 'the plan was refused; there is nothing to write' };
  if (!confirmationMatches(plan, typed)) return { ok: false, error: `the confirmation does not match ${plan.confirmation}: nothing was sent` };
  try {
    const request = { planId: plan.planId, confirmation: typed };
    return { ok: true, value: await write.call(platform.radio, request, (p) => onProgress(progressText(p), p)) };
  } catch (e) {
    return { ok: false, error: describeError(e) };
  }
}

/** How a write that reached its ending is told to the user. */
export function describeWriteResult(r: WriteResult): string {
  const backup = r.backupPath ? ` Backup: ${r.backupPath}.` : '';
  switch (r.status) {
    case 'completed':
      return `The radio was written and the read-back matches the image.${backup}`;
    case 'written_different':
      return r.message ?? `The radio was written, but the read-back differs from the image.${backup}`;
    case 'aborted':
      return r.message ?? `The write stopped${r.reason ? ` (${r.reason})` : ''}; the radio may be half written.${backup}`;
    case 'refused':
      return `The write was refused${r.reason ? ` (${r.reason})` : ''}; nothing was written.${backup}`;
    default:
      return `The write ended as ${r.status}${r.reason ? ` (${r.reason})` : ''}.${backup}`;
  }
}

// ---- the states of the write flow ------------------------------------------------------------------------------------
//
// The write section of the Radio tab as a pure state machine. Seven states and no others; the panel only shows the state it is
// in and feeds the host's answers back as events. Nothing here talks to a host, builds a frame or names a path.

/** The write flow is in one of these seven states (before a plan there is none: `null`). */
export type WriteFlowState =
  /** A writable plan is shown; no text typed yet. `backup`: what the backup step gave (folder or download name), or `null`. */
  | { kind: 'plan-shown'; plan: WritePlan; backup: string | null }
  /** The user has typed some text (right or not yet right). */
  | { kind: 'typed-confirmation'; plan: WritePlan; backup: string | null; typed: string }
  /** The host is providing the backup (a download on the web, in this state). `backup` is an earlier answer, if any. */
  | { kind: 'backup-download'; plan: WritePlan; backup: string | null; typed: string }
  /** The write runs. `text` is the progress line, `progress` the percentage (`null` while unknown). */
  | { kind: 'writing'; plan: WritePlan; text: string; progress: number | null }
  /** Written and the read-back matches (`WriteResult.status` `completed`). */
  | { kind: 'verified'; result: WriteResult; message: string }
  /** Ended without a verified write: `written_different`, `aborted`, any other ending, or a rejected call (`result` `null`). */
  | { kind: 'failed'; result: WriteResult | null; message: string }
  /** Nothing was written: the plan or the write was refused, or the host has no write flow. `plan` is the refused plan, if any. */
  | { kind: 'refused'; message: string; plan: WritePlan | null };

export type WriteFlowKind = WriteFlowState['kind'];

export type WriteFlowEvent =
  | { type: 'planned'; plan: WritePlan }
  | { type: 'type'; text: string }
  | { type: 'backup-start' }
  | { type: 'backup-done'; backup: string }
  | { type: 'backup-failed' }
  | { type: 'start' }
  | { type: 'progress'; text: string; progress: number | null }
  | { type: 'result'; result: WriteResult }
  | { type: 'rejected'; message: string };

/** The plan the state holds, if it holds one. */
export function flowPlan(s: WriteFlowState | null): WritePlan | null {
  if (!s) return null;
  return s.kind === 'verified' || s.kind === 'failed' ? null : s.plan;
}

export function flowTyped(s: WriteFlowState | null): string {
  return s?.kind === 'typed-confirmation' || s?.kind === 'backup-download' ? s.typed : '';
}

export function flowBackup(s: WriteFlowState | null): string | null {
  return s?.kind === 'plan-shown' || s?.kind === 'typed-confirmation' || s?.kind === 'backup-download' ? s.backup : null;
}

/** How a write that reached its ending maps to a state: `completed` verified, `refused` refused, every other ending failed. */
export function writeResultState(result: WriteResult): WriteFlowState {
  const message = describeWriteResult(result);
  if (result.status === 'completed') return { kind: 'verified', result, message };
  if (result.status === 'refused') return { kind: 'refused', message, plan: null };
  return { kind: 'failed', result, message };
}

const idle = (plan: WritePlan, backup: string | null, typed: string): WriteFlowState =>
  typed === '' ? { kind: 'plan-shown', plan, backup } : { kind: 'typed-confirmation', plan, backup, typed };

type OpenState = Extract<WriteFlowState, { kind: 'plan-shown' | 'typed-confirmation' }>;
const isOpen = (s: WriteFlowState | null): s is OpenState => s?.kind === 'plan-shown' || s?.kind === 'typed-confirmation';

/** The next state, or `null` when the event is not legal in this state. */
function nextState(s: WriteFlowState | null, e: WriteFlowEvent): WriteFlowState | null {
  switch (e.type) {
    case 'planned':
      // a new plan is welcome everywhere but while a write runs (a plan is single use: the user plans again after an ending)
      if (s?.kind === 'writing') return null;
      return isWritablePlan(e.plan) ? { kind: 'plan-shown', plan: e.plan, backup: null } : { kind: 'refused', message: planRefusalText(e.plan), plan: e.plan };
    case 'type':
      if (s?.kind === 'plan-shown' || s?.kind === 'typed-confirmation') return idle(s.plan, s.backup, e.text);
      if (s?.kind === 'backup-download') return { ...s, typed: e.text };
      return null;
    case 'backup-start':
      return isOpen(s) ? { kind: 'backup-download', plan: s.plan, backup: s.backup, typed: flowTyped(s) } : null;
    case 'backup-done':
      // the folder step of the desktop (from an open state) and the end of a download (from backup-download)
      if (isOpen(s) || s?.kind === 'backup-download') return idle(s.plan, e.backup, flowTyped(s));
      return null;
    case 'backup-failed':
      return s?.kind === 'backup-download' ? idle(s.plan, s.backup, s.typed) : null;
    case 'start':
      // write stays disabled until the plan is writable, the backup step is done and the typed text is exactly the confirmation
      if (!isOpen(s) || !writeReadiness(s.plan, s.backup, flowTyped(s), false).ready) return null;
      return { kind: 'writing', plan: s.plan, text: '', progress: null };
    case 'progress':
      return s?.kind === 'writing' ? { ...s, text: e.text, progress: e.progress } : null;
    case 'result':
      return s?.kind === 'writing' ? writeResultState(e.result) : null;
    case 'rejected':
      return s?.kind === 'writing' ? { kind: 'failed', result: null, message: e.message } : null;
  }
}

/** Is the event legal in this state? */
export function isLegalWriteFlowEvent(s: WriteFlowState | null, e: WriteFlowEvent): boolean {
  return nextState(s, e) !== null;
}

/**
 * The transition function. An event that is not legal in the state (a write before the backup, a second plan while writing,
 * progress outside a write, ...) changes nothing: the same state object comes back and nothing reaches a host.
 */
export function writeFlowTransition(s: WriteFlowState | null, e: WriteFlowEvent): WriteFlowState | null {
  return nextState(s, e) ?? s;
}

/** The Write button for the state: ready only in an open state with a writable plan, a finished backup step and the exact text. */
export function flowReadiness(s: WriteFlowState | null, busy: boolean): WriteReadiness {
  if (s?.kind === 'backup-download') return { ready: false, missing: 'the backup is being provided' };
  if (s?.kind === 'writing') return { ready: false, missing: 'a radio operation is running' };
  return writeReadiness(isOpen(s) ? s.plan : null, flowBackup(s), flowTyped(s), busy);
}

/** The words shown when the host offers a radio but no write flow: the web tool reads only. */
export const WRITE_UNAVAILABLE_TEXT =
  'Writing to a radio is not available in the web tool. Nothing was opened or sent. Use the desktop app or the jayt command-line tool to write.';

/** A radio host without the write flow is a refused state of the panel, not a hidden button; `null` when the host has the flow. */
export function writeUnavailableState(platform: Platform): WriteFlowState | null {
  if (!platform.radio || hasWriteFlow(platform)) return null;
  return { kind: 'refused', message: WRITE_UNAVAILABLE_TEXT, plan: null };
}
