# End-to-end tests (open point) and component tests (done)

Nothing runs from this folder yet. One kind of test is missing on purpose, because it needs a dependency that SPEC.md's
Stack does not name and the owner has not approved:

1. **Component tests** (SPEC R15 "component tests"): **done** (2026-11-17, see `SPEC.notes.md`). Each of the 11 Svelte
   components is rendered with jsdom and `@testing-library/svelte` and checked for DOM, events and accessible names. The files
   are named `*.component.test.ts` and sit in `tests/unit` and `tests/integration`; the existing `unit` and `integration`
   vitest projects run them in jsdom, and every other test stays on node.
2. **Browser end-to-end** (open point) (SPEC R16 "the end-to-end test of R15 runs against the built site"): open the built `apps/web/dist/index.html`
   from `file://` in a real browser, load a fixture of `conformance/files` through the file input, edit a channel and a setting,
   export, and compare the downloaded JSON with the expected document. Proposed dependency: `@playwright/test` (Chromium and
   Firefox; the browsers are downloaded by `playwright install`, which CI would run as a step). The tests would live here, in
   `tests/e2e/*.spec.ts`, with a `playwright.config.ts` that opens `file://` URLs of `../../apps/web/dist`.

What runs today instead:

- `packages/ui/tests/integration/flow.test.ts` drives the same R15 flow through the logic layer (`Session`) for every fixture:
  open, check findings, edit one channel and one setting, export, build, compare against the core.
- `apps/web/tests/integration/site.test.ts` builds the site twice (reproducible), checks that the page is one self-contained
  file whose WebAssembly module is byte for byte the package's, and, when a Chromium-based browser is installed (set
  `JAYT_BROWSER` to its path to choose one), opens it from `file://` headless and checks the start page (no dependency: the
  browser binary is run as a process).
