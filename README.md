# jayt — just a Yaesu tool

A machine-readable specification of the Yaesu FTX-1 and FT-3185 codeplug file formats and
radio protocols, and the software built on it: a Rust core, Python and JavaScript libraries,
the `jayt` CLI (also a local MCP server), a desktop application and a web viewer/tool.

> Private repository. No codeplug data, no vendor software and no vendor code is in this
> repository. Use it with radios you own. Licence: not decided yet.

- Scope, requirements and plan: [`SPEC.md`](SPEC.md) (decision log: [`SPEC.notes.md`](SPEC.notes.md))
- Working rules for agents and people: [`AGENTS.md`](AGENTS.md)
- Architecture decisions: [`docs/adr/`](docs/adr/README.md)
- Safety rules for anything that talks to a radio: [`docs/SAFETY.md`](docs/SAFETY.md)

## Status

Bootstrapped 2026-11-06. Milestone M0 (the spec in `spec/`, the conformance corpus, the generated
documentation) is in progress; nothing under `crates/`, `packages/` or `apps/` exists yet.

## Layout

```
spec/            machine-readable spec: ksy/, dictionary/, schema/, README.md
conformance/     synthetic fixtures and expected results shared by every implementation
crates/          Rust workspace (jayt-core, jayt-serial, jayt-cli, jayt-py, jayt-wasm)
packages/        pnpm workspace (jayt-js, ui)
apps/            web, desktop
tools/           repo-internal scripts; tools/ci.sh runs what CI runs
docs/            ARCHITECTURE.md, SAFETY.md, RELEASING.md, adr/
```

## Quick start (tooling only, for now)

```sh
uv sync
tools/ci.sh                 # unit tier: spec checks, tests, docs build, pin check
tools/ci.sh --integration   # integration tier (slower)
```
