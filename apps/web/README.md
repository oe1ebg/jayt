# jayt web viewer

A static page: `packages/ui` (Svelte) over the `jayt` package (the Rust core as WebAssembly). It opens a codeplug file of the
FTX-1 or FT-3185 (the format is found by content), shows the `check` findings first, lets you edit channels and settings,
compare two files, export and import the radio document (JSON, YAML), build a file, and convert to the other radio. All of it
happens in the page; nothing is uploaded, and nothing is written to a radio (SPEC R15, R16). Reading from a radio over
WebSerial comes with the web tool (R18).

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

## Reproducible

The build has no timestamps, no source maps and no random names; `tests/integration/site.test.ts` builds twice and compares
every byte.

## Tests

```bash
pnpm -F web test               # unit: the inlining step
pnpm -F web test:integration   # builds the site twice; checks one self-contained file, the wasm inside is the package's;
                               # if Chrome/Chromium is installed (or JAYT_BROWSER points to one) opens it from file:// headless
```

A scripted end-to-end run of the R15 flow in a browser needs a browser-automation dependency that is not approved yet
(`packages/ui/tests/e2e/README.md`).
