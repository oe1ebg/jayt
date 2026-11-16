# 17. Test-only injection of write-capable hosts

**Status:** proposed
**Date:** 2026-11-17

## Context
The UI in `packages/ui` has a write flow: plan, backup, typed confirmation, write, result. The desktop host provides it. The web tool (`apps/web`) has no write member on its radio host and refuses every machine whose path is not `read`. In this build the web tool shows the write flow as a refused state on every real WebSerial port. Nothing is opened or sent.

The other states (plan shown, typed confirmation, backup download, writing with progress, read-back verified, failed) must still be tested in the web UI setup. That needs a host that can write. Tests must reach it without a real port, and production code must have no way to reach it.

A web write path is deferred. This ADR does not add one.

## Decision drivers
- No production path to a write-capable web host: not in the bundle, not through an entry point, not through a switch.
- The write switch stays `LIVE_WRITE_RADIOS` in the comms library (`crates/jayt-core/src/protocol/gate.rs`). Front ends have no switch of their own.
- `read_allowlist` and `write_set` are not widened, and no second copy of a spec table is made.
- Tests reach every UI state without a physical device (SPEC R22).
- A build-output check can prove the absence.

## Considered options
1. A build-time feature flag (a Vite define or an env var that compiles a write host in). Rejected: the host code ships in a build made with the flag, and a flag set by mistake or by a changed build config turns it on. The switch is not in the comms library.
2. A dependency-injection parameter on the public API (for example `createWebPlatform({ radio })`). Rejected: any caller of the shipped API can pass a write-capable host. The production bundle contains the parameter and the code that uses it.
3. A separate test-only entry point in `src/` (for example `src/testing.ts`). Rejected: it is part of the source tree and the package, so a bundler entry, a package `exports` entry or a stray import can ship it.
4. A factory exported only from `tests/support`: `packages/ui/tests/support/writeHost.ts`. It builds a fake host with write members for tests. No `src/` file imports it, no package entry point or Vite entry exports it, and it is not part of any build.

## Decision
Option 4.
- The factory lives at `packages/ui/tests/support/writeHost.ts`. Only test files import it.
- The production web host has no `write`, `planWrite` or `chooseBackupDir` member. A test asserts this.
- No environment variable, configuration file, MCP client or run-time flag enables writes. The write switch stays `LIVE_WRITE_RADIOS` in the comms library.
- `read_allowlist` and `write_set` are untouched. The fake host is a UI-level fake. It builds no frames and holds no spec table.
- A test or build-output check shows that the built web bundle holds no reference to the factory or to a write member.
- A web write implementation is a later decision with its own ADR and the owner's approval.

## Consequences
- Good: the production bundle cannot reach a write-capable web host, so the refused state on a real port cannot be bypassed from the web side.
- Good: the UI states are testable without a device.
- Bad: the fake host is a second implementation of the host interface in test code. It can drift from the desktop host, so the shared `Platform` types and the existing desktop write-flow tests stay the reference.
- Bad: a future web write path needs a new ADR and cannot reuse this seam as a production switch.
- Not changed: the desktop host, the CLI and the MCP server follow `LIVE_WRITE_RADIOS` as before.
