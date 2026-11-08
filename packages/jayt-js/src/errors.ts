import { ERROR_KINDS, type JaytErrorKind } from './generated/contract.js';

export { ERROR_KINDS };
export type { JaytErrorKind };

export interface JaytErrorDetails {
  /** Byte offset of a parse error. */
  offset?: number | undefined;
  /** Region key of a parse error. */
  region?: string | undefined;
}

/**
 * The one error type of the package (ADR 0015). `kind` says what went wrong, as the core names it; check findings are
 * data, not errors. The kinds are the ones of
 * `error_kinds` in `spec/dictionary/binding_api.json` (the Python package has the same list):
 *
 * - `parse`: the bytes are not (or not completely) a file of the format; `offset` and `region` say where.
 * - `unknown_format`: content detection found no known format.
 * - `document`: an invalid radio document.
 * - `request`: a call that cannot be served as asked (a wrong argument, an unknown name or option).
 * - `template_required`, `missing_country`: a build or conversion that needs one more input.
 * - `refused`: a gate said no: a build whose own check found errors (or could not run) and was not forced.
 * - `unsupported`: the operation exists but not for this format.
 * - `spec`, `json`: the embedded spec or a value could not be used; a bug of the spec or the core.
 * - `transport`: the port failed or went away (transports only).
 * - `driver`: the driver could not run a machine to one of its endings (stalled, runaway, write path on a real port).
 * - `internal`: the WebAssembly module failed in a way that is not an error of the core (a bug).
 */
export class JaytError extends Error {
  readonly kind: JaytErrorKind;
  readonly offset: number | undefined;
  readonly region: string | undefined;

  constructor(kind: JaytErrorKind, message: string, details: JaytErrorDetails = {}) {
    super(message);
    this.name = 'JaytError';
    this.kind = kind;
    this.offset = details.offset;
    this.region = details.region;
  }
}

const KINDS: ReadonlySet<string> = new Set<string>(ERROR_KINDS);

/** Turn whatever the WebAssembly module threw into a [[JaytError]]. */
export function toJaytError(thrown: unknown): JaytError {
  if (thrown instanceof JaytError) return thrown;
  if (typeof thrown === 'object' && thrown !== null) {
    const t = thrown as { kind?: unknown; message?: unknown; offset?: unknown; region?: unknown };
    if (typeof t.kind === 'string' && KINDS.has(t.kind) && typeof t.message === 'string') {
      return new JaytError(t.kind as JaytErrorKind, t.message, {
        offset: typeof t.offset === 'number' ? t.offset : undefined,
        region: typeof t.region === 'string' ? t.region : undefined,
      });
    }
  }
  // a trap of the module (unreachable, out of memory) or a JavaScript error: not an error of the core
  const message = thrown instanceof Error ? thrown.message : String(thrown);
  return new JaytError('internal', message);
}

/** Run `f`, mapping what it throws to [[JaytError]]. */
export function guard<T>(f: () => T): T {
  try {
    return f();
  } catch (e) {
    throw toJaytError(e);
  }
}
