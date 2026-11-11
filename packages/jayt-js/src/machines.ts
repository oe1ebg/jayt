// The protocol machines of the core (ADR 0004, 0015) as objects. A machine is driven by events in and answers with
// lists of plain action records; it never opens a port, waits or sleeps: a transport does (see driver.ts).
//
// Every constructor loads a gate from the embedded spec: the read machines the read-path gate, the write machines
// (`Ftx1Write`, `Ft3185Write`) the write-path gate with the opt-ins the caller names (the core refuses a key the write
// path does not know, and `p105`, which stays closed on it). A write machine is a dry run unless `live` is set. There is
// no way to build a `send` action from JavaScript: they all come out of a core machine that has run the frame through its
// gate. The driver and the transports of this package refuse a write-path machine on a port that reaches a radio (live
// writes are not enabled).
import { JaytError, guard } from './errors.js';
import type {
  Action,
  Baud,
  Ft3185WriteOptions,
  Ftx1IdentifyOptions,
  Ftx1ReadOptions,
  Ftx1WriteOptions,
} from './generated/contract.js';
import type { MachineLike, RadioKey } from './types.js';
import { wasm } from './wasm.js';

export type { Baud, Ft3185WriteOptions, Ftx1IdentifyOptions, Ftx1ReadOptions, Ftx1WriteOptions };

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

  /** The gate path: `read` or `write` (the machines `Ftx1Write` and `Ft3185Write`). */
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

  /** The caller stored the backup of a `save_backup` action (only `Ftx1Write` asks for one); the machine goes on. */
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

/** FTX-1 identity: the optional baud search, `ID;`, `VE0;`..`VE5;`, A2 and A1. */
export class Ftx1Identify extends Machine {
  constructor(options: Ftx1IdentifyOptions = {}) {
    super(guard(() => new wasm.Ftx1Identify(options) as WasmMachine));
  }
}

/**
 * FTX-1 read: identity, the image blocks of the plan, EX reads and the optional reads the opt-ins open. `cat` and `p105`
 * default to what the opt-ins `cat_settings` and `p105` open; asking for a read whose opt-in is not open is allowed, and
 * the gate then ends the sequence `refused`.
 */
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

/**
 * FTX-1 write: a dry run unless `live`; a live write identifies the radio, checks model and firmware, hands over a full
 * backup (`save_backup`), writes the blocks that differ, `PS9;`, waits for the restart, reads the blocks back and
 * compares, then sets and reads back the EX and CAT items that differ. The gate is the write-path gate of the spec with
 * the `optIns` named; a key the write path does not know (or `p105`) is refused. `target` is required.
 *
 * `runMachine` runs it on a simulated transport only: it refuses a write-path machine on a transport that reaches a radio.
 */
export class Ftx1Write extends Machine {
  constructor(options: Ftx1WriteOptions) {
    super(guard(() => new wasm.Ftx1Write(options) as WasmMachine));
  }
}

/**
 * FT-3185 clone write: a dry run unless `live`; refuses a target or backup of the wrong size or model, then answers the
 * radio's requests with slices of the target. `target` is required; a live write needs the `backup` image read from the
 * same radio immediately before.
 */
export class Ft3185Write extends Machine {
  constructor(options: Ft3185WriteOptions) {
    super(guard(() => new wasm.Ft3185Write(options) as WasmMachine));
  }
}
