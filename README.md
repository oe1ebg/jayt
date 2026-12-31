# jayt — just a Yaesu tool

A machine-readable specification of the Yaesu FTX-1 and FT-3185 codeplug file formats and
radio protocols, and the software built on it: a Rust core, Python and JavaScript libraries,
the `jayt` CLI (also a local MCP server), a desktop application and a web viewer/tool.

> No codeplug data, no vendor software and no vendor code is in this
> repository. Use it with radios you own, at your own risk. jayt is not affiliated with Yaesu.
> Licence: MIT, see [`LICENSE`](LICENSE).

- Scope, requirements and plan: [`openspec/project.md`](openspec/project.md) (requirements: [`openspec/specs/`](openspec/specs); decision log: [`openspec/notes.md`](openspec/notes.md))
- Working rules for agents and people: [`AGENTS.md`](AGENTS.md)
- Architecture decisions: [`docs/adr/`](docs/adr/README.md)
- Safety rules for anything that talks to a radio: [`docs/SAFETY.md`](docs/SAFETY.md)
- Development setup (system tools, pinned dev tools): [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md)

## Status

Milestones M0 to M6 are built: the spec, the Rust core, the Python and JavaScript libraries, the CLI with its MCP
server, the desktop application and the web tool. The web tool edits files and reads a radio; it does not write to a
radio. There is no release yet. The radio-neutral layers are moving to the kit
[rigpack](https://github.com/oe1ebg/rigpack) (ADR 0020).

## Layout

```
spec/            machine-readable spec: ksy/, dictionary/, schema/, README.md
conformance/     synthetic fixtures and expected results shared by every implementation
crates/          Rust workspace (jayt-core, jayt-serial, jayt-cli, jayt-py, jayt-wasm)
packages/        pnpm workspace (jayt-js, ui)
apps/            web, desktop
tools/           repo-internal scripts; tools/ci.sh runs what CI runs
docs/            ARCHITECTURE.md, SAFETY.md, RELEASING.md, CONFIG_IN_GIT.md, DEVELOPMENT.md, adr/
```

## Quick start (repository tooling)

Needs [uv](https://docs.astral.sh/uv/), [just](https://just.systems/), a Java runtime and
[kaitai-struct-compiler](https://kaitai.io/) 0.11 (`brew install kaitai-struct-compiler`); the Mermaid
JS for the docs is fetched on demand, pinned in `tools/build_deps.json`.

```sh
uv sync --group dev
just hooks                  # install the pre-commit hooks (uvx pre-commit)
just                        # list the tasks
just ci                     # unit tier: spec checks (incl. Kaitai decode), tests, docs build, pin check
just ci --integration       # integration tier (slower)
just docs                   # HTML documentation into site/
```
