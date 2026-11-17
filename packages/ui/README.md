# @jayt/ui

The shared front end of jayt (SPEC R15): Svelte 5 components over plain TypeScript logic modules. The web viewer
(`apps/web`) and the desktop app (`apps/desktop`, later) mount it with a `Platform` of their own. Source-only package: the
host's Vite builds it.

```ts
import { createBrowserPlatform, mount } from '@jayt/ui';
mount({ target: document.getElementById('app')!, platform: createBrowserPlatform() });
```

- `@jayt/ui/logic` exports the logic layer alone (no Svelte, no DOM): `Session` (open by content, findings, edits through the
  radio document, undo, export/import, build, diff, convert), the channel grid, settings form, byte map and diff view models.
- `Platform` (`src/platform.ts`) is what a host provides: open a file, save bytes or text, optionally a read-only `radio`.
  There is no write to a radio in it.
- The settings form is generated from `spec/dictionary/menu_*.json` by `scripts/gen-menu.mjs` (`pnpm run gen:menu`, part of
  `build`, `lint` and `test`; the output `src/generated/` is git-ignored).

```bash
pnpm -F @jayt/ui test               # unit tier (vitest, node; no DOM library)
pnpm -F @jayt/ui test:integration   # the R15 flow over every fixture of conformance/files
pnpm -F @jayt/ui lint               # eslint + svelte-check
```

`pnpm -F jayt build` first: the tests and the type check use the built `jayt` package. Browser end-to-end tests
(Playwright) run with `pnpm -F @jayt/ui test:e2e` or `tools/ci.sh --e2e`: `tests/e2e/README.md`.
