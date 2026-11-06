# 7. Tauri desktop app with a front end shared with the web viewer

**Status:** accepted
**Date:** 2026-11-06

## Context
A cross-platform desktop application and a web viewer/tool are both wanted.
## Decision drivers
- One front end for desktop and web; small binaries; native serial access on the desktop.
- Rust side can use `jayt-core` and `jayt-serial` directly.
## Considered options
1. Electron (Node + wasm, large binaries).
2. Native Rust UI (egui/iced) with a separate web UI.
3. Tauri 2: Rust backend exposing core + serial as commands; web front end shared with `apps/web`.
## Decision
Option 3. Front-end framework: Svelte unless the owner chooses React (SPEC Q4).
## Consequences
- Good: shared UI code, small bundles, native serial.
- Bad: platform signing and WebView differences to handle in CI.
