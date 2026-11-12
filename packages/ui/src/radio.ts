// The radio side of the UI, over the optional `Platform.radio`. The web viewer has none; the desktop host provides one. List
// the ports, identify, read an image; and, where the host has them, the steps of a write (plan, backup folder, typed
// confirmation, write), which the host refuses on every real port in this build. No frame is built here.
import { classifyPorts } from 'jayt';
import type { ClassifiedPort, RadioKey } from 'jayt';
import { attempt, describeError } from './errors.js';
import type { Outcome } from './errors.js';
import facts from './generated/radio-facts.json';
import type { OpenedFile, Platform, ProgressAction, ReadCapture, ReadRequest, WritePlan, WriteResult } from './platform.js';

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

export interface ReadOptions {
  baud?: 'auto' | number;
  plan?: 'rt' | 'adms';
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
  onProgress: (text: string) => void = () => undefined,
  options: ReadOptions = {},
): Promise<Outcome<OpenedFile>> {
  if (!platform.radio) return { ok: false, error: 'this host cannot talk to a radio' };
  const request: ReadRequest = { port, radio };
  if (options.baud !== undefined) request.baud = options.baud;
  if (options.plan !== undefined) request.plan = options.plan;
  // the keys go to the host as given, never filtered or turned into frames here: the core refuses a key the read path lacks
  if (options.optIns !== undefined && options.optIns.length > 0) request.optIns = [...options.optIns];
  if (options.capture) request.capture = true;
  try {
    const result = await platform.radio.read(request, (p) => onProgress(progressText(p)), options.onCapture);
    if (result.image === null) return { ok: false, error: 'this read produced no image' };
    return { ok: true, value: { name: `${radio}-read.bin`, bytes: result.image } };
  } catch (e) {
    return { ok: false, error: describeError(e) };
  }
}

// ---- the write flow (desktop) ----------------------------------------------------------------------------------------

/** Does the host offer the write flow (the three members)? The web platform does not. */
export function hasWriteFlow(platform: Platform): boolean {
  const r = platform.radio;
  return !!r && typeof r.planWrite === 'function' && typeof r.chooseBackupDir === 'function' && typeof r.write === 'function';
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
  onProgress: (text: string) => void = () => undefined,
): Promise<Outcome<WriteResult>> {
  const write = platform.radio?.write;
  if (!platform.radio || !write) return { ok: false, error: 'this host cannot write to a radio' };
  if (!isWritablePlan(plan)) return { ok: false, error: 'the plan was refused; there is nothing to write' };
  if (!confirmationMatches(plan, typed)) return { ok: false, error: `the confirmation does not match ${plan.confirmation}: nothing was sent` };
  try {
    const request = { planId: plan.planId, confirmation: typed };
    return { ok: true, value: await write.call(platform.radio, request, (p) => onProgress(progressText(p))) };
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
