# jayt for JavaScript

`jayt` (just a Yaesu tool) reads, checks, converts and builds the codeplug files of the Yaesu FTX-1 and FT-3185, and
speaks the read side of their programming protocols. It is the Rust core of the repository compiled to WebAssembly
behind plain functions: bytes in (`Uint8Array`), plain objects out, errors as `JaytError`. Browsers and Node 26+; ESM
only; no runtime dependency. Not published yet (the package is `private`); releases go to GitHub Packages.

```bash
pnpm install
pnpm -F jayt build        # wasm-pack on crates/jayt-wasm, types from spec/schema/, tsc
pnpm -F jayt test         # unit tier
pnpm -F jayt test:integration   # the shared conformance corpus
```

Build needs `wasm-pack` and the rustup target `wasm32-unknown-unknown` (`just dev-tools`, `docs/DEVELOPMENT.md`).
binaryen (`wasm-opt`) is a pinned build dependency, fetched by `uv run tools/fetch_build_deps.py` into `.cache/build-deps/`; the build fails without it.

## Files

```ts
import { readFile } from 'node:fs/promises';
import * as jayt from 'jayt';

const bytes = new Uint8Array(await readFile('radio.dat'));      // any file; the format is found by content

jayt.detect(bytes);                  // { format: 'ftx1_sd', radio: 'FTX-1', size: 1234, notes: [], ... }
const report = jayt.check(bytes);    // { format, findings: [...], notes: [], ok: true }; findings are data, not errors
const doc = jayt.exportDocument(bytes, { lossless: true });     // the radio document, a plain object
doc.channels;                        // [{ slot: 1, name: 'DEMO 1', freq_hz: 145500000, ... }]

const edited = jayt.channelsSet(doc, 5, { name: 'TEST' });      // { document, created, changed }; `doc` is not changed
const built = jayt.build(edited.document, { template: bytes }); // { data, bytes, errors, warnings, notes, findings }
```

`jayt.export` is the same function as `jayt.exportDocument`. A built file is checked before it is returned: if the check
finds errors (or cannot run) `build` throws a `JaytError` of kind `refused`, unless `{ force: true }`.

The functions: `detect`, `check`, `info`, `exportDocument` (`export`), `build`, `convert`, `diff`, `dump`,
`regions`, `documentToYaml`, `documentFromYaml`, `channelLists`, `channelsGet`, `channelsSet`, `channelsDelete`, `settingsGet`, `settingsSet`,
`specVersion`, `dictLookup`, `dictSearch`, `catDescribe`, `tones`, `linkSettings`, `classifyPorts`. Required arguments are
positional, optional ones are one trailing options object (an unknown option is a `request` error). The data keeps the keys
of the command-line tool's `--json` output (`image_state`, `check_failed`, ...); `build` returns the file as `data` and its
size as `bytes`, and `convert` with `to` also builds the converted document (`file`). The functions, arguments, results and
error kinds are those of the contract `spec/dictionary/binding_api.json`, which the Python package follows as well (the same
names in snake_case).

## Types

`RadioDocument` (`Ftx1Document | Ft3185Document`), `Finding`, `SpecVersion` and the protocol transcript types are generated
from `spec/schema/` by `scripts/gen-types.mjs` (config: `scripts/types.config.json`) when the package is built; the
generated files are not committed. The result envelopes (`Detected`, `CheckReport`, `BuildResult`, ...), the action records,
the option objects and the error kinds are generated from the API contract `spec/dictionary/binding_api.json` (the same
script, `scripts/contract-ts.mjs`), so they cannot drift from the Python package's.

## Errors

```ts
try {
  jayt.detect(new Uint8Array(3));
} catch (e) {
  if (e instanceof jayt.JaytError) console.log(e.kind, e.message, e.offset, e.region); // 'unknown_format', ...
}
```

`kind` is one of `parse`, `unknown_format`, `document`, `request`, `template_required`, `missing_country`, `refused`,
`unsupported`, `spec`, `json`, `transport`, `driver`, `internal`. A parse error carries `offset` and `region`.

## Protocol machines

The machines of the core are objects without I/O: events in (`start`, `feed`, `tick`, `disconnected`, `backupSaved`), plain
action records out: `Ftx1Identify`, `Ftx1Read`, `Ft3185Read` on a read-path gate of the embedded spec, and the write machines
`Ftx1Write` and `Ft3185Write` on a write-path gate (`new Ftx1Write({ target, live, backupDirGiven, ... })`; a dry run unless
`live`; the core refuses an opt-in the write path does not know, and `p105`). There is no way to make a `send` action
yourself. **The driver and both transports refuse a write machine on a real port, before the port is opened: live writes to
a radio are not enabled.** Only a simulated transport runs one (the tests do).

```ts
const machine = new jayt.Ftx1Read({ plan: 'adms', exKeys: ['01-01-01'], optIns: ['cat_settings'] });
machine.openBaud;        // 38400: the rate to open the port at
for (const action of machine.start()) {
  // { type: 'send', frame: Uint8Array, entry: 'R1' } | { type: 'wait', seconds } | { type: 'set_baud', baud }
  // | { type: 'progress', phase, unit, done, total } | { type: 'done', status, image, details } | { type: 'failed', ... }
}
```

`runMachine(machine, transport, { onProgress })` is the loop that drives a machine over a transport and returns the
`done` or `failed` action. It refuses a machine whose `path` is not `read` on a transport that reaches a radio, and asks the
transport (`checkMachine`) as well; `WebSerialTransport.open(port, link, baud, machine)` and
`NodeSerialTransport.open(path, link, baud, SerialPort, machine)` refuse a write machine before they touch the port.

To record the exchange (every frame both ways, with time stamps, in the transcript format of `jayt read --capture`), give
the driver the hooks of a `Recorder`; it only listens:

```ts
const recorder = new jayt.Recorder(() => transport.now());
const end = await jayt.runMachine(machine, transport, { ...recorder.hooks });
const transcript = await recorder.document({ radio: 'ftx1', optIns: [], args: { plan: 'rt' } }, end);
```

A host write that failed (the radio had gone) reaches no hook, so that frame is not listed; the `disconnect` event is.

## Transports

Transports are separate entry points; they carry bytes and nothing else, and a driver writes only the frames of `send`
actions. Neither is used in the tests against hardware: the tests use fake ports.

```ts
// Browser (WebSerial; the user picks the port)
import { requestPort, WebSerialTransport } from 'jayt/webserial';
const machine = new jayt.Ft3185Read();
const port = await requestPort();
const transport = await WebSerialTransport.open(port, jayt.linkSettings(machine.radio), machine.openBaud);
const end = await jayt.runMachine(machine, transport);

// Node (optional peer dependency `serialport` >= 12)
import { NodeSerialTransport } from 'jayt/node-serial';
const transport2 = await NodeSerialTransport.open('/dev/ttyUSB0', jayt.linkSettings('ftx1'), 38400);
```

A real radio needs the owner's go (docs/SAFETY.md): never run these against a radio you did not mean to talk to.

## Browser tier

The `browser` vitest project runs the conformance harness in headless Chromium and Firefox. It loads the web build
(`wasm-pkg-web/`), which has no write machines. It covers detect, info, check and the lossless round trip of every
fixture in `conformance/files`, and the replay of every read transcript, the gated one included.

```sh
pnpm -F jayt build            # produces wasm-pkg and wasm-pkg-web
pnpm -F @jayt/ui exec playwright install chromium firefox   # once per machine
pnpm -F jayt test:browser
```

`tools/ci.sh --e2e` runs it too. The tests read the fixtures from `conformance/` through vitest commands; nothing is
copied into the package. The write machines are not covered in the browser: replay the write transcripts with
`pnpm -F jayt test:integration` (Node).
