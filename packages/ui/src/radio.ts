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
): Promise<Outcome<OpenedFile>> {
  if (!platform.radio) return { ok: false, error: 'this host cannot talk to a radio' };
  try {
    const result = await platform.radio.read({ port, radio }, (p) => onProgress(progressText(p)));
    return { ok: true, value: { name: `${radio}-read.bin`, bytes: result.image } };
  } catch (e) {
    return { ok: false, error: describeError(e) };
  }
}
