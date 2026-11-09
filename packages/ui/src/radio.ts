// The read-from-radio side of the UI, over the optional `Platform.radio`. The web viewer has none; the desktop host provides
// one. Only the read side exists here: list the ports, identify, read an image. There is no write (R15).
import { classifyPorts } from 'jayt';
import type { ClassifiedPort, RadioKey } from 'jayt';
import { attempt, describeError } from './errors.js';
import type { Outcome } from './errors.js';
import type { OpenedFile, Platform, ProgressAction } from './platform.js';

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

/** Read an image from a radio and return it as a file the session can open. Needs the owner's go in the host (docs/SAFETY.md). */
export async function readFromRadio(
  platform: Platform,
  port: string,
  radio: RadioKey,
  onProgress: (text: string) => void = () => undefined,
  options: { baud?: 'auto' | number; plan?: 'rt' | 'adms' } = {},
): Promise<Outcome<OpenedFile>> {
  if (!platform.radio) return { ok: false, error: 'this host cannot talk to a radio' };
  try {
    const result = await platform.radio.read({ port, radio, ...options }, (p) => onProgress(progressText(p)));
    if (result.image === null) return { ok: false, error: 'this read produced no image' };
    return { ok: true, value: { name: `${radio}-read.bin`, bytes: result.image } };
  } catch (e) {
    return { ok: false, error: describeError(e) };
  }
}
