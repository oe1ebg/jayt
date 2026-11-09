# End-to-end and component tests (open points)

Nothing runs from this folder yet. Two kinds of tests are missing on purpose, because each needs a dependency that SPEC.md's
Stack does not name and the owner has not approved:

1. **Component tests** (SPEC R15 "component tests"): render each Svelte component with the data of the fixtures and check the
   DOM, keyboard use and the accessible names. The components are thin over `src/*.ts`, which is fully covered by the unit and
   integration tiers without a DOM; what is left for component tests is the wiring (props, events, derived values).
   Proposed dependencies: `jsdom` (or `happy-dom`) as the vitest environment, `@testing-library/svelte` (with
   `@testing-library/dom` and `@testing-library/user-event`), and `@testing-library/jest-dom` for matchers. They would be a
   third vitest project, `component`, in `vitest.config.ts` with `environment: 'jsdom'`, and its files in `tests/component/`.
2. **Browser end-to-end** (SPEC R16 "the end-to-end test of R15 runs against the built site"): open the built `apps/web/dist/index.html`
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
