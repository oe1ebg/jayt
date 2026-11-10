// The radio side of the web tool (SPEC R18, phase 2: READ ONLY): `Platform.radio` over WebSerial.
//
// What it does: the user picks a port in the browser's own dialog (`navigator.serial.requestPort`, a user gesture; nothing
// is opened or enumerated at page load), the FTX-1 identity or an image of either radio is read with the read machines of
// the `jayt` package, driven by its WebSerial transport. What it cannot do: write. There is no write member here, the
// package has no write machine, and its driver refuses a write-path machine on a transport that reaches a radio; this module
// also refuses to start anything whose `path` is not `read`.
//
// The USB ids the dialog is filtered by are read from the protocol dictionaries (the spec), not copied.
import { Ft3185Read, Ftx1Identify, Ftx1Read, JaytError, Recorder, linkSettings, runMachine } from 'jayt';
import type { Action, CaptureMeta, End, Machine, PortDescription, RadioKey } from 'jayt';
import { WebSerialTransport } from 'jayt/webserial';
import type { WebSerialPortLike } from 'jayt/webserial';
import type { RadioPlatform, ReadCapture, ReadRequest, ReadResult } from '@jayt/ui';
import ft3185Protocol from '../../../spec/dictionary/protocol_ft3185.json';
import ftx1Protocol from '../../../spec/dictionary/protocol_ftx1.json';

/** The part of a WebSerial `SerialPort` that is used: the transport's view plus `getInfo`. */
export interface BrowserSerialPort extends WebSerialPortLike {
  getInfo(): { usbVendorId?: number; usbProductId?: number };
}

/** The part of `navigator.serial` that is used. */
export interface BrowserSerial {
  requestPort(options?: { filters?: { usbVendorId?: number; usbProductId?: number }[] }): Promise<BrowserSerialPort>;
}

/** What of the page's global scope the web radio looks at, and only when asked. */
export interface WebEnvironment {
  navigator?: { serial?: BrowserSerial } | undefined;
  isSecureContext?: boolean | undefined;
  location?: { protocol?: string } | undefined;
}

export type Support = { available: true; serial: BrowserSerial } | { available: false; reason: string };

/** Whether WebSerial can be used here, and if not, why (the text is shown to the user). */
export function detectWebSerial(env: WebEnvironment): Support {
  const serial = env.navigator?.serial;
  if (serial) return { available: true, serial };
  if (env.location?.protocol === 'file:') {
    return {
      available: false,
      reason:
        'Reading from a radio needs WebSerial, which a page opened from a file (file://) does not get. Serve this tool over ' +
        'https or from http://localhost (see the README of the web tool) and open it in Chrome, Edge or another Chromium-based browser.',
    };
  }
  if (env.isSecureContext === false) {
    return {
      available: false,
      reason:
        'Reading from a radio needs WebSerial, which is only offered to pages in a secure context (https, or http://localhost). ' +
        'Serve this tool that way.',
    };
  }
  return {
    available: false,
    reason:
      'This browser has no WebSerial. Reading from a radio works in Chromium-based browsers (Chrome, Edge, Opera, Brave), not in ' +
      'Firefox or Safari. You can still read the radio with the jayt command-line tool or the desktop app and open the file here.',
  };
}

interface UsbFilter {
  usbVendorId: number;
  usbProductId: number;
}

/** The USB ids of both radios, from the `link.transport` of their protocol dictionaries. */
export function radioUsbFilters(): UsbFilter[] {
  const out: UsbFilter[] = [];
  for (const dictionary of [ftx1Protocol, ft3185Protocol]) {
    const t = dictionary.link.transport;
    out.push({ usbVendorId: Number.parseInt(t.vid, 16), usbProductId: Number.parseInt(t.pid, 16) });
  }
  return out;
}

/** A sequence that ended `failed` (aborted, refused by the gate): the machine's own ending is kept. */
export class RadioEndError extends JaytError {
  readonly end: FailedEnd;
  constructor(end: FailedEnd) {
    super(end.status === 'refused' ? 'refused' : 'driver', end.message);
    this.name = 'RadioEndError';
    this.end = end;
  }
}

const hex4 = (n: number): string => n.toString(16).padStart(4, '0');

function isCancel(e: unknown): boolean {
  return typeof e === 'object' && e !== null && (e as { name?: unknown }).name === 'NotFoundError';
}

/**
 * The web radio. `env` is read when a method needs it, never at construction: creating it touches nothing of the browser.
 * `unavailable` says why there is no radio when WebSerial is missing.
 */
export function createWebRadio(env: () => WebEnvironment = defaultEnvironment): RadioPlatform {
  const chosen = new Map<string, BrowserSerialPort>();
  const info = new Map<string, PortDescription>();
  let busy = false;

  const support = (): Support => detectWebSerial(env());
  const serialOrThrow = (): BrowserSerial => {
    const s = support();
    if (!s.available) throw new JaytError('transport', s.reason);
    return s.serial;
  };

  /**
   * Run `machine` on the chosen port; the transport is closed by the driver. With `capture` the exchange is recorded through
   * the driver's hooks and handed to `capture.deliver` when the run has ended or failed (a recording of a read that stopped
   * is the useful one); the recorder listens only, it sends nothing.
   */
  async function run(
    port: string,
    radio: RadioKey,
    machine: Machine,
    onProgress?: (p: ProgressAction) => void,
    capture?: { meta: CaptureMeta; deliver: (c: ReadCapture) => void },
  ): Promise<End> {
    try {
      // read path only, whatever the machine's constructor was
      if (machine.path !== 'read') throw new JaytError('refused', 'the web tool runs read-path machines only');
      if (machine.radio !== radio) throw new JaytError('request', 'the machine is for another radio');
      const handle = chosen.get(port);
      if (!handle) throw new JaytError('request', `no port ${port}: choose the port first`);
      if (busy) throw new JaytError('request', 'another radio operation is running');
      busy = true;
      try {
        const transport = await WebSerialTransport.open(handle, linkSettings(radio), machine.openBaud);
        const recorder = capture ? new Recorder(() => transport.now()) : null;
        let end: End | null = null;
        let failure: unknown;
        try {
          end = await runMachine(machine, transport, { ...(onProgress ? { onProgress } : {}), ...(recorder ? recorder.hooks : {}) });
          return end;
        } catch (e) {
          failure = e;
          throw e;
        } finally {
          if (recorder && capture) {
            const document = await recorder.document(capture.meta, end, failure === undefined ? undefined : errorText(failure));
            capture.deliver({ kind: 'document', name: `${radio}-read-capture.json`, text: JSON.stringify(document, null, 2) + '\n' });
          }
        }
      } finally {
        busy = false;
      }
    } finally {
      machine.free();
    }
  }

  const radioPlatform: RadioPlatform = {
    get unavailable(): string | undefined {
      const s = support();
      return s.available ? undefined : s.reason;
    },

    async choosePort(): Promise<PortDescription | null> {
      const serial = serialOrThrow();
      let handle: BrowserSerialPort;
      try {
        handle = await serial.requestPort({ filters: radioUsbFilters() });
      } catch (e) {
        if (isCancel(e)) return null;
        throw e;
      }
      for (const [name, known] of chosen) if (known === handle) return info.get(name) ?? null;
      const ids = handle.getInfo();
      const name = `web-serial-${chosen.size + 1}${ids.usbVendorId !== undefined ? ` (${hex4(ids.usbVendorId)}:${hex4(ids.usbProductId ?? 0)})` : ''}`;
      const description: PortDescription =
        ids.usbVendorId !== undefined
          ? { name, kind: 'usb', vid: ids.usbVendorId, ...(ids.usbProductId !== undefined ? { pid: ids.usbProductId } : {}) }
          : { name, kind: 'unknown' };
      chosen.set(name, handle);
      info.set(name, description);
      return description;
    },

    async listPorts(): Promise<PortDescription[]> {
      // only what the user chose in this page; nothing is enumerated behind their back
      return [...info.values()];
    },

    async identify(port: string, radio: RadioKey): Promise<Record<string, unknown>> {
      if (radio !== 'ftx1') throw new JaytError('unsupported', 'only the FTX-1 has an identity read');
      const end = await run(port, radio, new Ftx1Identify());
      if (end.type === 'failed') throw new RadioEndError(end);
      return end.details;
    },

    async read(request: ReadRequest, onProgress: (p: ProgressAction) => void, onCapture?: (c: ReadCapture) => void): Promise<ReadResult> {
      const plan = request.plan ?? 'rt';
      const machine =
        request.radio === 'ftx1'
          ? new Ftx1Read({
              plan,
              ...(request.baud !== undefined ? { baud: request.baud } : {}),
              ...(request.optIns !== undefined ? { optIns: request.optIns } : {}),
              ...(request.exKeys !== undefined ? { exKeys: request.exKeys } : {}),
              ...(request.cat !== undefined ? { cat: request.cat } : {}),
              ...(request.p105 !== undefined ? { p105: request.p105 } : {}),
            })
          : new Ft3185Read();
      const capture =
        request.capture && onCapture ? { meta: captureMeta(request), deliver: onCapture } : undefined;
      const end = await run(request.port, request.radio, machine, onProgress, capture);
      if (end.type === 'failed') throw new RadioEndError(end);
      return { image: end.image, details: end.details };
    },
  };
  return radioPlatform;
}

const errorText = (e: unknown): string => (e instanceof Error ? e.message : String(e));

/** What a capture of this read says it is a capture of: the arguments as the command-line tool records them. */
function captureMeta(request: ReadRequest): CaptureMeta {
  if (request.radio === 'ft3185') return { radio: 'ft3185', optIns: [], args: {} };
  const optIns = [...new Set(request.optIns ?? [])].sort();
  return {
    radio: 'ftx1',
    optIns,
    args: {
      baud: request.baud ?? 'default',
      plan: request.plan ?? 'rt',
      ex_keys: request.exKeys ?? [],
      cat: request.cat ?? optIns.includes('cat_settings'),
      p105: request.p105 ?? optIns.includes('p105'),
    },
  };
}

type FailedEnd = Extract<End, { type: 'failed' }>;
type ProgressAction = Extract<Action, { type: 'progress' }>;

function defaultEnvironment(): WebEnvironment {
  const g = globalThis as { navigator?: { serial?: BrowserSerial }; isSecureContext?: boolean; location?: { protocol?: string } };
  return { navigator: g.navigator, isSecureContext: g.isSecureContext, location: g.location };
}
