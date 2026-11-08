// The protocol machines of the core (ADR 0004, 0015) as objects. A machine is driven by events in and answers with
// lists of plain action records; it never opens a port, waits or sleeps: a transport does (see driver.ts).
//
// Only the read path exists in this package. Every constructor loads a read-path gate from the embedded spec; there is
// no constructor for a write machine, no way to build a `send` action from JavaScript and no option that opens an opt-in
// the read path does not know (the core refuses it). Write machines come in M5.
import { JaytError, guard } from './errors.js';
import type { Action, MachineLike, RadioKey } from './types.js';
import { wasm } from './wasm.js';

/** The serial rate a sequence starts with: the radio's default, the baud search of the sequence, or one rate it offers. */
export type Baud = 'default' | 'auto' | number;

/** The methods every wasm machine class has. */
interface WasmMachine {
  readonly radio: string;
  readonly openBaud: number;
  readonly path: string;
  start(): unknown;
  feed(bytes: Uint8Array): unknown;
  tick(seconds: number): unknown;
  disconnected(): unknown;
  backupSaved(): unknown;
  free(): void;
}

/** Common surface of the machines. */
export class Machine implements MachineLike {
  readonly #inner: WasmMachine;
  #freed = false;

  /** @internal use the constructors of the subclasses */
  protected constructor(inner: WasmMachine) {
    this.#inner = inner;
  }

  /** `ftx1` or `ft3185`. */
  get radio(): RadioKey {
    return this.#live().radio as RadioKey;
  }

  /** The serial rate to open the port at (the machine may change it later with a `set_baud` action). */
  get openBaud(): number {
    return this.#live().openBaud;
  }

  /** The gate path: `read` for every machine of this package. */
  get path(): string {
    return this.#live().path;
  }

  /** Begin the sequence. */
  start(): Action[] {
    const m = this.#live();
    return guard(() => m.start() as Action[]);
  }

  /** Bytes arrived from the port. */
  feed(bytes: Uint8Array): Action[] {
    const m = this.#live();
    if (!(bytes instanceof Uint8Array)) throw new JaytError('request', 'bytes must be a Uint8Array');
    return guard(() => m.feed(bytes) as Action[]);
  }

  /** `seconds` have passed since the previous call into the machine (the wait in force ran out). */
  tick(seconds: number): Action[] {
    const m = this.#live();
    return guard(() => m.tick(seconds) as Action[]);
  }

  /** The radio has gone. */
  disconnected(): Action[] {
    const m = this.#live();
    return guard(() => m.disconnected() as Action[]);
  }

  /** The caller stored the backup of a `save_backup` action. Read machines never ask for one. */
  backupSaved(): Action[] {
    const m = this.#live();
    return guard(() => m.backupSaved() as Action[]);
  }

  /** Release the WebAssembly memory of the machine now (otherwise the garbage collector does). */
  free(): void {
    if (!this.#freed) {
      this.#freed = true;
      this.#inner.free();
    }
  }

  #live(): WasmMachine {
    if (this.#freed) throw new JaytError('request', 'the machine was freed');
    return this.#inner;
  }
}

export interface Ftx1IdentifyOptions {
  baud?: Baud;
}

/** FTX-1 identity: the optional baud search, `ID;`, `VE0;`..`VE5;`, A2 and A1. */
export class Ftx1Identify extends Machine {
  constructor(options: Ftx1IdentifyOptions = {}) {
    super(guard(() => new wasm.Ftx1Identify(options) as WasmMachine));
  }
}

export interface Ftx1ReadOptions {
  baud?: Baud;
  /** Which blocks to read: the whole image (`rt`, default), the regions the ADMS-19 reads (`adms`), or none. */
  plan?: 'rt' | 'adms' | 'none';
  /** EX keys (`PP-QQ-RR`) to read after the image. */
  exKeys?: string[];
  /** Opt-ins of the read path, by key: `cat_settings` (the CAT settings reads) and `p105` (the P1 05 reads). */
  optIns?: string[];
}

/** FTX-1 read: identity, the image blocks of the plan, EX reads and the optional reads the opt-ins open. */
export class Ftx1Read extends Machine {
  constructor(options: Ftx1ReadOptions = {}) {
    super(guard(() => new wasm.Ftx1Read(options) as WasmMachine));
  }
}

/** FT-3185 clone receive. It takes no options. */
export class Ft3185Read extends Machine {
  constructor() {
    super(guard(() => new wasm.Ft3185Read(undefined) as WasmMachine));
  }
}
