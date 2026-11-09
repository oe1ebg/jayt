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
}

export interface ReadResult {
  /** The image the read machine produced. */
  image: Uint8Array;
  /** The machine's `details` record. */
  details: Record<string, unknown>;
}

/**
 * Optional: reading from a radio. The web viewer leaves it undefined; the desktop host provides it from the jayt-js
 * machines (or Tauri commands). Read only: the hosts' implementations use the read machines and nothing else.
 */
export interface RadioPlatform {
  listPorts(): Promise<PortDescription[]>;
  identify(port: string, radio: RadioKey): Promise<Record<string, unknown>>;
  read(request: ReadRequest, onProgress: (p: ProgressAction) => void): Promise<ReadResult>;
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
