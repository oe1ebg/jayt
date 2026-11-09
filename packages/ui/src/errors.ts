import { JaytError } from 'jayt';

/** A result that carries its error as text instead of throwing: the UI shows errors, it does not crash on them. */
export type Outcome<T> = { ok: true; value: T } | { ok: false; error: string; kind?: string };

/** A short, human text for anything thrown by a jayt call. A parse error says where. */
export function describeError(e: unknown): string {
  if (e instanceof JaytError) {
    const where = e.offset !== undefined && e.offset !== null ? ` (at offset ${e.offset}${e.region ? `, ${e.region}` : ''})` : '';
    return `${e.message}${where}`;
  }
  if (e instanceof Error) return e.message;
  return String(e);
}

/** Run a jayt call and turn a throw into an {@link Outcome}. */
export function attempt<T>(fn: () => T): Outcome<T> {
  try {
    return { ok: true, value: fn() };
  } catch (e) {
    const kind = e instanceof JaytError ? e.kind : undefined;
    return kind === undefined ? { ok: false, error: describeError(e) } : { ok: false, error: describeError(e), kind };
  }
}
