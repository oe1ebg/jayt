# End-to-end tests (done) and component tests (done)

Two kinds of test sit behind this folder. Both are done.

1. **Component tests** (SPEC R15 "component tests"): **done** (2026-11-17, see `openspec/notes.md`). Each of the 11 Svelte
   components is rendered with jsdom and `@testing-library/svelte` and checked for DOM, events and accessible names. The files
   are named `*.component.test.ts` and sit in `tests/unit` and `tests/integration`; the existing `unit` and `integration`
   vitest projects run them in jsdom, and every other test stays on node.
2. **Browser end-to-end** (SPEC R16 "the end-to-end test of R15 runs against the built site"): **done** (2026-11-17, see
   `openspec/notes.md`, open point 2). Playwright (`@playwright/test`) opens the built `apps/web/dist/index.html` from `file://`
   in a real browser and drives the web tool.

## Run the browser end-to-end tests

```
tools/ci.sh --e2e              # the same run through the CI script
pnpm -F @jayt/ui test:e2e      # the run alone
playwright install chromium firefox   # once on a new machine: downloads the two browsers
```

- Two projects run headless: Chromium and Firefox.
- The page is loaded from `file://` of `apps/web/dist/index.html`.
- `globalSetup` runs `pnpm -F web build` first, so the tests always see a fresh build.
- Every test installs the `navigator.serial` mock with no port. No radio and no device is needed, and nothing is sent to a port.
- The run is not part of the default, `--integration` or `--coverage` tiers of `tools/ci.sh`.

## Layout

- `tests/e2e/*.spec.ts`: the specs `start`, `radio`, `flow` and `refused`.
- `tests/e2e/support/`: helpers shared by the specs, among them the `navigator.serial` mock.

## Other browser checks

- `packages/ui/tests/integration/flow.test.ts` drives the same R15 flow through the logic layer (`Session`) for every fixture:
  open, check findings, edit one channel and one setting, export, build, compare against the core.
- `apps/web/tests/integration/site.test.ts` builds the site twice (reproducible), checks that the page is one self-contained
  file whose WebAssembly module is byte for byte the package's, and, when a Chromium-based browser is installed (set
  `JAYT_BROWSER` to its path to choose one), opens it from `file://` headless and checks the start page (no dependency: the
  browser binary is run as a process).
