// A recorder for the exchange of one driver run: every frame, both ways, with time stamps, as a document of the transcript
// format of `conformance/protocol/` (spec/schema/protocol_transcript.schema.json) that the `jayt` command-line tool writes
// as well (`jayt read --capture`). It only listens: it is handed to the driver as its `onSent` / `onReceived` hooks and
// sends nothing and gates nothing.
//
//     const recorder = new Recorder(() => transport.now());
//     const end = await runMachine(machine, transport, { ...recorder.hooks });
//     const document = await recorder.document({ radio: 'ftx1', optIns: [], args: {...} }, end);
//
// Limits against the Rust recorder: a host write that failed (the radio had gone) reaches no hook of the driver, so that
// frame is not listed (the `disconnect` event that follows it is); the disconnect is stamped with the time the sequence
// ended. The digests use the Web Crypto API of the runtime (a browser, Node), so `document` is asynchronous.
import type { End, RunOptions } from './driver.js';
import type { ProtocolTranscript } from './generated/transcript.js';
import type { RadioKey } from './types.js';

export type { ProtocolTranscript };

/** What the capture is a capture of (the `Meta` of the Rust recorder). */
export interface CaptureMeta {
  radio: RadioKey;
  /** The opt-ins in force, each a key of `opt_ins` of the protocol dictionary. */
  optIns: string[];
  /** The arguments of the read call (`baud`, `plan`, `ex_keys`, `cat`, `p105`). */
  args: Record<string, unknown>;
}

type Event = ProtocolTranscript['events'][number];

const HEX = Array.from({ length: 256 }, (_, i) => i.toString(16).padStart(2, '0'));

function toHex(bytes: Uint8Array): string {
  let out = '';
  for (const b of bytes) out += HEX[b];
  return out;
}

/** sha256 of `bytes` as lower-case hex, by the Web Crypto API of the runtime. */
export async function sha256Hex(bytes: Uint8Array): Promise<string> {
  const subtle = globalThis.crypto?.subtle;
  if (!subtle) throw new Error('this runtime has no Web Crypto (crypto.subtle), which the capture digests need');
  return toHex(new Uint8Array(await subtle.digest('SHA-256', bytes as Uint8Array<ArrayBuffer>)));
}

/** Milliseconds with three decimals, as the Rust recorder writes them. */
const ms = (seconds: number): number => Math.round(seconds * 1_000_000) / 1000;

export class Recorder {
  readonly #now: () => number;
  readonly #events: Event[] = [];
  readonly #bytes: { host: boolean; data: Uint8Array }[] = [];

  /** `now` is the transport's clock in seconds since it was opened (`transport.now()`). */
  constructor(now: () => number) {
    this.#now = now;
  }

  /** The hooks to merge into the options of `runMachine`. */
  get hooks(): Required<Pick<RunOptions, 'onSent' | 'onReceived'>> {
    return {
      onSent: (sent) => {
        this.#events.push({ dir: 'h2r', label: sent.entry, entry: sent.entry, hex: toHex(sent.frame), t_ms: ms(this.#now()) });
        this.#bytes.push({ host: true, data: sent.frame });
      },
      onReceived: (bytes) => {
        this.#events.push({ dir: 'r2h', label: 'rx', hex: toHex(bytes), t_ms: ms(this.#now()) });
        this.#bytes.push({ host: false, data: bytes });
      },
    };
  }

  /** The number of events recorded so far. */
  get length(): number {
    return this.#events.length;
  }

  async #digest(host: boolean): Promise<string> {
    const parts = this.#bytes.filter((b) => b.host === host).map((b) => b.data);
    const all = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
    let at = 0;
    for (const p of parts) {
      all.set(p, at);
      at += p.length;
    }
    return sha256Hex(all);
  }

  /**
   * The capture as a transcript document. `end` is how the sequence ended; `null` when the run stopped with an error before
   * it could end (the outcome then says `aborted` / `incomplete`, with the error text in `details.error`).
   */
  async document(meta: CaptureMeta, end: End | null, error?: string): Promise<ProtocolTranscript> {
    const events = [...this.#events];
    let outcome: ProtocolTranscript['outcome'];
    if (end === null) {
      outcome = { status: 'aborted', reason: 'incomplete', image_sha256: null, radio_image_sha256: null, details: { error: error ?? 'stopped' } };
    } else if (end.type === 'done') {
      const image = end.image ? await sha256Hex(end.image) : null;
      outcome = {
        status: end.status as ProtocolTranscript['outcome']['status'],
        reason: null,
        image_sha256: image,
        radio_image_sha256: image,
        details: end.details,
      };
    } else {
      outcome = {
        status: end.status,
        reason: end.reason as ProtocolTranscript['outcome']['reason'],
        image_sha256: null,
        radio_image_sha256: null,
        details: end.gate ? { ...end.details, gate: end.gate } : end.details,
      };
    }
    if (end?.type === 'failed' && end.reason === 'disconnect') {
      events.push({ dir: 'r2h', label: 'disconnect', event: 'disconnect', t_ms: ms(this.#now()) });
    }
    return {
      scenario: 'capture',
      radio: meta.radio,
      sequence: 'jayt_read',
      path: 'read',
      opt_ins: [...meta.optIns],
      doc: 'Recorded by the jayt JavaScript package: every frame both ways; t_ms is the time since the port was opened.',
      images: {},
      host: { call: 'read', args: meta.args },
      radio_config: {},
      events,
      outcome,
      frames_sha256: { h2r: await this.#digest(true), r2h: await this.#digest(false) },
    };
  }
}
