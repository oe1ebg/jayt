// The Platform of the desktop application: native open and save dialogs, and reading from a radio, all through the Tauri
// commands of src-tauri (list_ports, identify, read, open_file, save_file).
//
// There is no write here, and no command to write: `write_plan` and `write` of SPEC R17 come with M5 and are not
// registered by the Rust side (src-tauri/src/lib.rs). The web view never names a file path: the dialogs are opened by Rust
// and the bytes travel as base64 (the invoke channel carries JSON).
//
// The bridge to Tauri is a small interface so that the whole module is tested with a fake (tests/unit); `tauriBridge.ts`
// is the one file that imports @tauri-apps/api.
import type { PortDescription, RadioKey } from 'jayt';
import type { OpenedFile, OpenOptions, Platform, ProgressAction, RadioPlatform, ReadCapture } from '@jayt/ui/logic';

/** What the module needs from Tauri. */
export interface Bridge {
  /** Invoke a command of the Rust side; a rejection carries the command's error text. */
  invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
  /** A channel the Rust side can send messages to during one invoke call; pass it as an argument. */
  channel<T>(onMessage: (message: T) => void): unknown;
}

/** The answer of the Rust `identify` command. */
export interface IdentifyOutcome {
  status: string;
  reason: string | null;
  details: Record<string, unknown>;
  display: string | null;
  frames: number;
}

/** The answer of the Rust `read` command. */
export interface ReadOutcome {
  status: string;
  reason: string | null;
  details: Record<string, unknown>;
  frames: number;
  image_base64: string | null;
  image_bytes: number | null;
  image_sha256: string | null;
  format: string | null;
  layout: string | null;
  /** Where the user saved the capture, when one was asked for. */
  capture_path: string | null;
}

export type DesktopRadio = RadioPlatform;

interface RawOpened {
  name: string;
  data_base64: string;
}

const CHUNK = 0x8000;

export function toBase64(bytes: Uint8Array): string {
  let binary = '';
  for (let i = 0; i < bytes.length; i += CHUNK) binary += String.fromCharCode(...bytes.subarray(i, i + CHUNK));
  return btoa(binary);
}

export function fromBase64(text: string): Uint8Array {
  const binary = atob(text);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

function failure(what: string, outcome: { status: string; reason: string | null }): Error {
  return new Error(`${what} ${outcome.status}${outcome.reason ? ` (${outcome.reason})` : ''}`);
}

export function createDesktopRadio(bridge: Bridge): DesktopRadio {
  return {
    async listPorts(): Promise<PortDescription[]> {
      return bridge.invoke<PortDescription[]>('list_ports');
    },
    async identify(port: string, radio: RadioKey): Promise<Record<string, unknown>> {
      if (radio !== 'ftx1') throw new Error('only the FTX-1 can be identified; the FT-3185 starts its clone transfer itself');
      const outcome = await bridge.invoke<IdentifyOutcome>('identify', {
        request: { port },
        onProgress: bridge.channel<ProgressAction>(() => undefined),
      });
      if (outcome.status !== 'completed') throw failure('identify', outcome);
      return { ...outcome.details, display: outcome.display };
    },
    async read(request, onProgress, onCapture?: (capture: ReadCapture) => void) {
      // The read opt-ins travel by key and nothing else: Rust hands them to the core, which refuses a key the read path does
      // not have. `cat` and `p105` are not separate switches there, they are what the opt-ins `cat_settings` and `p105` open,
      // so a request that disagrees with its keys cannot be said and is refused here, never turned into an opt-in.
      const optIns = request.optIns ?? [];
      for (const [flag, key] of [
        [request.cat, 'cat_settings'],
        [request.p105, 'p105'],
      ] as const) {
        if (flag !== undefined && flag !== optIns.includes(key)) {
          throw new Error(`the read of ${key} is opened by the opt-in ${key} and by nothing else: name the opt-in, not a flag`);
        }
      }
      const args: Record<string, unknown> = { port: request.port, radio: request.radio };
      if (request.plan !== undefined) args['plan'] = request.plan;
      if (request.baud !== undefined) args['baud'] = request.baud;
      if (request.exKeys !== undefined && request.exKeys.length > 0) args['ex_keys'] = request.exKeys;
      if (optIns.length > 0) args['opt_ins'] = [...optIns];
      if (request.capture) args['capture'] = true;
      const outcome = await bridge.invoke<ReadOutcome>('read', {
        request: args,
        onProgress: bridge.channel<ProgressAction>(onProgress),
      });
      // Rust asked the user where to save the recording, also for a read that failed: say where (or that they cancelled)
      if (request.capture) onCapture?.({ kind: 'saved', path: outcome.capture_path });
      if (outcome.status !== 'completed') throw failure('read', outcome);
      // plan "none" reads no image: the machine's details are the result
      const image = outcome.image_base64 === null ? null : fromBase64(outcome.image_base64);
      return { image, details: outcome.details };
    },
  };
}

export type DesktopPlatform = Omit<Platform, 'radio'> & { readonly radio: DesktopRadio };

export function createDesktopPlatform(bridge: Bridge): DesktopPlatform {
  return {
    name: 'desktop',
    radio: createDesktopRadio(bridge),
    async openFile(options?: OpenOptions): Promise<OpenedFile | null> {
      // the format is found by content: the extensions the UI would like first are not passed on, so nothing is hidden
      const request = options?.title === undefined ? {} : { title: options.title };
      const opened = await bridge.invoke<RawOpened | null>('open_file', { request });
      return opened === null ? null : { name: opened.name, bytes: fromBase64(opened.data_base64) };
    },
    async saveBytes(suggestedName, bytes) {
      return bridge.invoke<boolean>('save_file', {
        request: { suggested_name: suggestedName, data_base64: toBase64(bytes) },
      });
    },
    async saveText(suggestedName, text) {
      return bridge.invoke<boolean>('save_file', {
        request: { suggested_name: suggestedName, data_base64: toBase64(new TextEncoder().encode(text)) },
      });
    },
  };
}
