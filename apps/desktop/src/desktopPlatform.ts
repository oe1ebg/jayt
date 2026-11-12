// The Platform of the desktop application: native open and save dialogs, and reading from a radio, all through the Tauri
// commands of src-tauri (list_ports, identify, read, open_file, save_file, choose_backup_dir, write_plan, write).
//
// The write flow is `write_plan` (Rust asks the user for the image and plans it), `choose_backup_dir` (Rust asks for the
// folder) and `write` (a plan id and the typed confirmation); Rust refuses `write` on every real port in this build. The web
// view never names a file path: the dialogs are opened by Rust and the bytes travel as base64 (the invoke channel carries
// JSON).
//
// The bridge to Tauri is a small interface so that the whole module is tested with a fake (tests/unit); `tauriBridge.ts`
// is the one file that imports @tauri-apps/api.
import type { PortDescription, RadioKey } from 'jayt';
import type {
  OpenedFile,
  OpenOptions,
  Platform,
  ProgressAction,
  RadioPlatform,
  ReadCapture,
  WritePlan,
  WritePlanRequest,
  WriteResult,
} from '@jayt/ui/logic';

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

/** The answer of the Rust `write_plan` command. */
export interface WritePlanOutcome {
  status: string;
  reason: string | null;
  details: Record<string, unknown>;
  radio: 'ftx1' | 'ft3185';
  model: string;
  port: string;
  file_name: string;
  target_format: string;
  target_bytes: number;
  target_sha256: string;
  ranges: string[];
  all_blocks: boolean;
  opt_ins: string[];
  frames: number;
  steps: string[];
  plan_id: string | null;
  valid_seconds: number;
  confirmation: string;
  live_writes_enabled: boolean;
  note: string;
}

/** The answer of the Rust `write` command. */
export interface WriteOutcome {
  status: string;
  reason: string | null;
  details: Record<string, unknown>;
  frames: number;
  backup_path: string | null;
  message: string | null;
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
    async planWrite(request: WritePlanRequest): Promise<WritePlan | null> {
      // the image is chosen by Rust in the native dialog; only the port and the options travel, by key
      const args: Record<string, unknown> = { port: request.port };
      if (request.allBlocks) args['all_blocks'] = true;
      if (request.optIns !== undefined && request.optIns.length > 0) args['opt_ins'] = [...request.optIns];
      const plan = await bridge.invoke<WritePlanOutcome | null>('write_plan', { request: args });
      if (plan === null) return null;
      return {
        status: plan.status,
        reason: plan.reason,
        details: plan.details,
        radio: plan.radio,
        model: plan.model,
        port: plan.port,
        fileName: plan.file_name,
        targetFormat: plan.target_format,
        targetBytes: plan.target_bytes,
        targetSha256: plan.target_sha256,
        ranges: plan.ranges,
        allBlocks: plan.all_blocks,
        optIns: plan.opt_ins,
        frames: plan.frames,
        steps: plan.steps,
        planId: plan.plan_id,
        validSeconds: plan.valid_seconds,
        confirmation: plan.confirmation,
        liveWritesEnabled: plan.live_writes_enabled,
        note: plan.note,
      };
    },
    async chooseBackupDir(): Promise<string | null> {
      return bridge.invoke<string | null>('choose_backup_dir');
    },
    async write(request, onProgress): Promise<WriteResult> {
      // the plan id and the typed text, nothing else: no port, no path, no bytes
      const outcome = await bridge.invoke<WriteOutcome>('write', {
        request: { plan_id: request.planId, confirmation: request.confirmation },
        onProgress: bridge.channel<ProgressAction>(onProgress),
      });
      return {
        status: outcome.status,
        reason: outcome.reason,
        details: outcome.details,
        frames: outcome.frames,
        backupPath: outcome.backup_path,
        message: outcome.message,
      };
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
