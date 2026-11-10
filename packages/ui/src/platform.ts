// The Platform: what a host (the web viewer, the Tauri desktop app) provides to the shared front end. The UI never touches
// the file system, a dialog or a serial port itself.
//
// There is deliberately no write to a radio here (R15: "write nothing to a radio"). The write flow of the desktop app (R17)
// and the web tool (R18) come with their own, gated interface in a later milestone; this one cannot express a write.
import type { Action, PortDescription, RadioKey } from 'jayt';

export interface OpenedFile {
  /** The file name without its directory. */
  name: string;
  bytes: Uint8Array;
}

export interface OpenOptions {
  title?: string;
  /** File extensions to offer first (with the dot); the format is always found by content, never by extension. */
  accept?: string[];
}

export type ProgressAction = Extract<Action, { type: 'progress' }>;

export interface ReadRequest {
  /** The port name as `listPorts` returned it. */
  port: string;
  radio: RadioKey;
  /** FTX-1 read plan: `rt` (whole image, default), `adms` or `none`. */
  plan?: 'rt' | 'adms' | 'none';
  /** FTX-1 only: EX keys (`PP-QQ-RR`) to read after the image. */
  exKeys?: string[];
  /** FTX-1 only: do the CAT settings / P1 05 reads (they need their opt-in, otherwise the gate refuses them). */
  cat?: boolean;
  p105?: boolean;
  /** FTX-1 only: `auto` searches the baud rate; a number opens at that rate; absent: the link's default. */
  baud?: 'auto' | number;
  /**
   * Opt-ins of the read path by key (`cat_settings`, `p105`: the keys of `opt_ins` in the protocol dictionary). The host hands
   * the keys to the core unchanged and the core refuses any key the read path does not know (a write-path key included); no
   * host or UI code builds a frame for one.
   */
  optIns?: string[];
  /** Also record the exchange (every frame both ways, with time stamps) and hand it over through `onCapture`. */
  capture?: boolean;
}

/**
 * The recording of one read, in the transcript format the `jayt` command-line tool writes (spec/schema/protocol_transcript.schema.json).
 * `document`: the host made the text, the UI offers it for saving. `saved`: the host already asked the user where to put it
 * (`path` is that place, `null` when they cancelled).
 */
export type ReadCapture = { kind: 'document'; name: string; text: string } | { kind: 'saved'; path: string | null };

export interface ReadResult {
  /** The image the read machine produced; `null` for a plan that reads none. */
  image: Uint8Array | null;
  /** The machine's `details` record. */
  details: Record<string, unknown>;
}

/**
 * Optional: reading from a radio. The web viewer leaves it undefined; the desktop host provides it from the jayt-js
 * machines (or Tauri commands). Read only: the hosts' implementations use the read machines and nothing else.
 */
export interface RadioPlatform {
  /**
   * Set when the host cannot offer a radio right now (for example a browser without WebSerial, or a page that is not in a
   * secure context): the text says why and what to do. The other members then throw.
   */
  readonly unavailable?: string | undefined;
  /**
   * Hosts whose ports are chosen by the user in a browser dialog (WebSerial) provide this: it must be called from a user
   * gesture and returns the port the user chose, or `null` when they cancel. The port is listed by `listPorts` afterwards.
   */
  choosePort?(): Promise<PortDescription | null>;
  listPorts(): Promise<PortDescription[]>;
  identify(port: string, radio: RadioKey): Promise<Record<string, unknown>>;
  /**
   * Run a read. With `request.capture` the host calls `onCapture` once when the exchange has ended, for a read that failed or
   * was refused as well as for one that completed (and before this call rejects): that is when a recording is most useful.
   */
  read(request: ReadRequest, onProgress: (p: ProgressAction) => void, onCapture?: (capture: ReadCapture) => void): Promise<ReadResult>;
}

export interface Platform {
  /** `web`, `desktop`, or `test`. */
  readonly name: string;
  /** Ask the user for a file; `null` when they cancel. */
  openFile(options?: OpenOptions): Promise<OpenedFile | null>;
  /** Offer bytes for saving under a suggested name; `false` when the user cancels. */
  saveBytes(suggestedName: string, bytes: Uint8Array, mime?: string): Promise<boolean>;
  saveText(suggestedName: string, text: string, mime?: string): Promise<boolean>;
  readonly radio?: RadioPlatform;
}
