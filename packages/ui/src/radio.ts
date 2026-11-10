// The read-from-radio side of the UI, over the optional `Platform.radio`. The web viewer has none; the desktop host provides
// one. Only the read side exists here: list the ports, identify, read an image. There is no write (R15).
import { classifyPorts } from 'jayt';
import type { ClassifiedPort, RadioKey } from 'jayt';
import { attempt, describeError } from './errors.js';
import type { Outcome } from './errors.js';
import facts from './generated/radio-facts.json';
import type { OpenedFile, Platform, ProgressAction, ReadCapture, ReadRequest } from './platform.js';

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
