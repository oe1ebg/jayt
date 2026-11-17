# jayt web viewer

A static page: `packages/ui` (Svelte) over the `jayt` package (the Rust core as WebAssembly). It opens a codeplug file of the
FTX-1 or FT-3185 (the format is found by content), shows the `check` findings first, lets you edit channels and settings,
compare two files, export and import the radio document (JSON, YAML), build a file, and convert to the other radio. All of it
happens in the page; nothing is uploaded, and nothing is written to a radio (SPEC R15, R16). Reading from a radio over
WebSerial is the web tool's read side (R18 phase 2, see "Reading from a radio" below). The write flow is visible and refused on every real port in this build: nothing is
opened or sent. A web write path is deferred.

## Build and open

```bash
pnpm install
pnpm -F jayt build        # the WebAssembly module (wasm-pack) and the generated types; needs docs/DEVELOPMENT.md's dev tools
pnpm -F web build         # -> apps/web/dist/index.html
open apps/web/dist/index.html          # or double-click it; file:// works
pnpm -F web dev           # development server with hot reload
pnpm -F web preview       # serve dist/ over http://localhost
```

`pnpm -r build` builds in dependency order (`jayt`, then `@jayt/ui`, then `web`).

## One file, and why

`dist/` contains a single `index.html` of about 14 MB. The script, the style and the WebAssembly module (10 MB, as a `data:`
URL) are inside it. Two things do not work from `file://`: Chromium refuses a module script loaded by URL (the page has an
opaque origin, and module scripts need CORS), and `fetch` of a sibling `.wasm` file is blocked. An inline module script needs
no fetch, and `fetch` of a `data:` URL is allowed from any origin. The page has no `src` or `href` that is not a `data:` URL or
a fragment, so there is no path to get wrong: it works the same from a folder, from GitHub Pages (any sub-path) or from any
static server. Vite does the inlining (`assetsInlineLimit`), `vite/inline.ts` puts script and style into the HTML.

The size is the price. Served over HTTP, gzip brings it to about 2.7 MB. A smaller wasm module (`wasm-opt`, trimmed spec
data) or a two-file build for servers (separate `.wasm`, inline fallback for `file://`) are possible later.

## Reading from a radio (WebSerial)

The Radio tab reads an image from an FTX-1 or FT-3185 over USB and opens it in the viewer (it can be saved as a file as well). **Read only**: this page cannot write to a radio.

- **Browser:** Chromium-based (Chrome, Edge, Opera, Brave). Firefox and Safari have no WebSerial; the tab then says so and the rest of the tool works as before.
- **Serve it, do not double-click it.** WebSerial exists only in a secure context. A page opened from `file://` does **not** get it, so the file works as a viewer but the Radio tab explains that the radio is unavailable. Serve `dist/` over https (GitHub Pages) or from localhost:
  ```bash
  pnpm -F web build
  pnpm -F web preview          # http://localhost:4173, a secure context
  # or: python3 -m http.server -d apps/web/dist 8000   (then http://localhost:8000)
  ```
- **Port choice is yours.** Nothing happens at page load. Click "Choose port...": the browser shows its own list of ports, limited to the USB ids of the two radios. Pick one, check the radio shown, click "Read". The FTX-1 has two ports on one cable: choose the **Enhanced** one (CAT-1, the lower-numbered of the pair; the browser does not tell the USB interface, so jayt can only say `interface_unknown`). "Search the baud rate" tries the rates the radio offers.
- **FT-3185:** the radio drives the transfer. Put it in its clone/read mode first (the display shows EDT TX or EDT RX as the manual describes), then choose the port: the radio re-enumerates its USB device when it enters the editor, so a port chosen earlier is dead. A repeated start frame is handled.
- **Drivers:**

  | OS | FTX-1 (Silicon Labs CP2105, USB 10c4:ea70) | FT-3185 (CDC serial, USB 26aa:002d) |
  |---|---|---|
  | Windows | CP210x VCP driver from Silicon Labs | built-in (usbser) driver |
  | macOS | CP210x VCP driver from Silicon Labs | built-in |
  | Linux | built-in (`cp210x`); your user needs access to `/dev/ttyUSB*` (group `dialout`/`uucp`) | built-in (`cdc_acm`); group `dialout`/`uucp` |

- **Identify, opt-ins, recording.** "Identify" (FTX-1) asks the radio who it is and shows `FTX-1 (Optima) - firmware V01-10 - PORT` with the ID, model code, variant and firmware units. Two unticked checkboxes add the optional reads the spec defines for the read path, "CAT settings read" and "EX read P1 05" (the text next to them is the spec's); they go to the core by key, which checks them. "Record the exchange" keeps every frame sent and received, with time stamps, and offers it as a download after the read (also when the read failed), in the transcript format of `jayt read --capture`. A recording holds the radio's identity answers: do not commit it.
- A read is a live session against a radio: do it only with the radio you mean, switched on, with nothing else holding the port (close the vendor programs).

## Reproducible

The build has no timestamps, no source maps and no random names; `tests/integration/site.test.ts` builds twice and compares
every byte.

## Tests

```bash
pnpm -F web test               # unit: the inlining step; the web radio on mock WebSerial ports
pnpm -F web test:integration   # builds the site twice; checks one self-contained file, the wasm inside is the package's;
                               # plays the 15 read transcripts through the web radio over a mock port;
                               # if Chrome/Chromium is installed (or JAYT_BROWSER points to one) opens it from file:// headless
```

The scripted end-to-end run of the web tool in Chromium and Firefox uses Playwright: `tools/ci.sh --e2e` or
`pnpm -F @jayt/ui test:e2e` (`packages/ui/tests/e2e/README.md`).
