// The Platform: what a host (the web viewer, the Tauri desktop app) provides to the shared front end. The UI never touches
// the file system, a dialog or a serial port itself.
//
// A write to a radio is expressed only as the desktop app's write flow (R17): plan an image (the host asks the user for the
// file), choose a backup folder, then `write` with the plan and the typed confirmation. The members are optional and the web
// platform has none; the host refuses the write on every real port in this build, and the UI never builds a frame or names a
// file path.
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

/** What the user may ask for in a write plan; the front end of this build sends the port only. */
export interface WritePlanRequest {
  /** The port name as `listPorts` returned it. */
  port: string;
  /** FTX-1: write every planned block, not only those that differ from the backup. */
  allBlocks?: boolean;
  /** Opt-ins of the write path by key; the host and the core refuse any key the write path does not have. */
  optIns?: string[];
}

/** The dry run of a write: what would be sent, and the single-use plan the write needs. Nothing has been sent. */
export interface WritePlan {
  /** `dry_run` (planned, gated), or `refused` (the machine or the gate refused it: no plan id). */
  status: string;
  reason: string | null;
  details: Record<string, unknown>;
  radio: RadioKey;
  /** The model name the user types to confirm (`FTX-1`, `FT-3185`). */
  model: string;
  port: string;
  fileName: string;
  targetFormat: string;
  targetBytes: number;
  targetSha256: string;
  /** Address ranges of the plan, `0x1000-0x1fff`. */
  ranges: string[];
  allBlocks: boolean;
  optIns: string[];
  frames: number;
  /** What a live write would do, in order. */
  steps: string[];
  planId: string | null;
  validSeconds: number;
  /** The text to type before the write. */
  confirmation: string;
  /** Whether this build can write to this radio at all. `false` on every real port. */
  liveWritesEnabled: boolean;
  note: string;
}

/** How a write ended (the machine's ending, not a failure of the call). */
export interface WriteResult {
  status: string;
  reason: string | null;
  details: Record<string, unknown>;
  frames: number;
  /** The backup stored before the write, when one was. */
  backupPath: string | null;
  /** What to tell the user after a write that stopped or read back different. */
  message: string | null;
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
  /**
   * Optional, desktop only: the dry run of a write. The host asks the user for the image file (the UI never names a path),
   * checks and plans it, opens no port and sends nothing; `null` when the user cancels the file dialog.
   */
  planWrite?(request: WritePlanRequest): Promise<WritePlan | null>;
  /** Optional, desktop only: let the user choose the folder for the backup read before a write; `null` on cancel. */
  chooseBackupDir?(): Promise<string | null>;
  /**
   * Optional, desktop only: write with a plan and the typed confirmation. The host refuses it, before any port is opened,
   * unless it can write (never on a real port in this build), and it rejects with the reason.
   */
  write?(request: { planId: string; confirmation: string }, onProgress: (p: ProgressAction) => void): Promise<WriteResult>;
  /**
   * Optional, for a host that cannot choose a backup folder: provide the backup read before a write as a download. The host
   * reads, offers the file to the user and answers with the name it offered, or `null` when the user cancels. The UI writes
   * no file and names no path. Hosts with `chooseBackupDir` keep the folder step.
   */
  downloadBackup?(request: { planId: string }): Promise<string | null>;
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
