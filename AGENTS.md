# AGENTS.md

Guidance for AI coding agents (Claude Code and others) working in this repository.

## What this is

`jayt` (just a Yaesu tool): a machine-readable specification of the Yaesu FTX-1 and FT-3185 codeplug
file formats and radio protocols, and the software built on it: a Rust core library, Python and
JavaScript libraries, the `jayt` command-line tool (which is also a local MCP server), a Tauri
desktop application (Linux, macOS, Windows), and a web viewer that later grows into a web tool
over WebSerial.

The requirements (R1-R27) live in OpenSpec (ADR 0023): one capability per requirement in
`openspec/specs/<capability>/spec.md`, with rules `R<n>.<m>`, each with a `Tests:` line. The charter
(goals, non-goals, milestones and what the builder may decide alone) is `openspec/project.md`; read it
before starting work. `openspec/notes.md` is the decision log; append to it, never rewrite history.
In this repository "spec" means the radio spec in `spec/`; the OpenSpec files are called "the requirements".

**Status:** milestones M0 to M6 are built on jayt's own code. SPEC v2 makes jayt a rigpack product (ADR 0020):
the kit supplies the radio-neutral layers, and jayt keeps the Yaesu spec, the Yaesu packs, the product crates and the
apps. The switchovers S1 (codec), S2 (comms) and S3 (shells) are pending.

## Repository layout

```
spec/            machine-readable spec: ksy/ (Kaitai Struct byte layouts), dictionary/ (JSON facts),
                 schema/ (JSON Schema), docs/ (generator for the HTML format documentation), README.md
conformance/     synthetic fixtures and expected results shared by every implementation
crates/          Rust workspace: jayt-core, jayt-serial, jayt-cli (jayt), jayt-py, jayt-wasm
packages/        pnpm workspace: jayt-js (npm library), ui (shared front end)
apps/            web (viewer / web tool), desktop (Tauri)
tools/           repo-internal scripts (fixture generation, spec validation, doc build)
docs/            human-written docs: ARCHITECTURE.md, SAFETY.md, RELEASING.md, adr/ (decision records)
```

## Commands

- Rust: stable toolchain, `cargo build --workspace`, `cargo test --workspace`, `cargo clippy --workspace -- -D warnings`, `cargo fmt --check`.
- Python binding: `uv run --project crates/jayt-py maturin develop -m crates/jayt-py/Cargo.toml` then `uv run pytest crates/jayt-py/tests`. Python tooling is **uv only**; never `pip install` into the system Python.
- JavaScript: `pnpm install`, `pnpm -r build`, `pnpm -r test` (vitest), `pnpm -r lint`.
- wasm: `pnpm -F jayt build` (wraps `wasm-pack`).
- Desktop: `pnpm -F desktop tauri dev` / `tauri build`.
- Development setup: `docs/DEVELOPMENT.md` lists every system tool and every pinned dev tool (`tools/build_deps.json`: cargo-llvm-cov, cargo-deny, wasm-pack, pnpm; `just dev-tools` installs them). Build dependencies: `rustup` (toolchain from `rust-toolchain.toml`), Node.js, `uv`, `just`, `pre-commit` (via `uvx`), a Java runtime and **`kaitai-struct-compiler`** 0.11 (`brew install kaitai-struct-compiler`, the `.deb` from its GitHub release on Debian/Ubuntu; CI installs the version pinned in `tools/build_deps.json`). Download-only build dependencies (the **Mermaid** JS for the docs) are pinned by version and sha256 in `tools/build_deps.json` and fetched by `uv run tools/fetch_build_deps.py` into the git-ignored `.cache/`; never vendor third-party code into the repository (ADR 0012).
- Requirements: `just reqs-validate` (needs `pnpm install`); see "Requirements (OpenSpec)" below.
- Spec: `uv run --group dev tools/spec_check.py --kaitai` (`just spec`) validates every dictionary file against its schema, compiles the `.ksy` files to Python and JavaScript (skipped with a note if `kaitai-struct-compiler` is missing), decodes every conformance fixture with the generated parser and compares it with the expected document, checks that every field key is defined exactly once and that all cross-references resolve. `just docs` (or `uv run tools/spec_docs.py -o site/ --mermaid "$(uv run -q tools/fetch_build_deps.py --path mermaid)"`) builds the HTML documentation. `uv run tools/make_fixtures.py` regenerates `conformance/` deterministically (`SOURCE_DATE_EPOCH` is set by the script).
- CLI: `jayt detect|check|info|dump|diff|export|import|read|write|capture|mcp` (see the capabilities R9 to R12 in `openspec/specs`).
- Runbook: `just` (see `Justfile`) lists the recurring tasks: `just ci`, `just spec`, `just deps`, `just fixtures`, `just fixtures-check`, `just docs`, `just test-tools`, `just deny`, `just hooks`, `just pre-commit`. Recipes are thin wrappers over `tools/`, `cargo` and `pnpm`; put logic in `tools/`, not in the `Justfile` (ADR 0011).
- Commit hooks: `pre-commit` with local hooks only (`.pre-commit-config.yaml`): deny-list grep of the staged diff, a content check that blocks any staged radio file, image or radio document outside `conformance/` (`tools/check_no_radio_data.py`), action pins, ADR index, spec check, fixture regeneration. Install once per clone with `uvx pre-commit install` (or `just hooks`), which also installs the commit-msg hook for the `Kit-Port:` trailer; the deny-list hook fails while `JAYT_DENY_LIST` is unset. Never bypass with `--no-verify`.
- Tests: `tools/ci.sh` runs the **unit tier** (what CI runs on every PR: Ubuntu and Windows; fast, data-free); `tools/ci.sh --integration` runs the **integration tier** on top (conformance replay, fake radios with error injection, CLI and MCP end to end, UI flows; CI runs it on Ubuntu and Windows nightly and on all three OSes weekly, skipping an OS that already ran on the same commit, on demand, and on PRs labelled `full-ci`). Coverage: `tools/ci.sh --coverage`.
- Browsers on macOS: no test starts a browser there (local browsers are suspected in crashes of the window server). `tools/ci.sh --e2e` connects Playwright to a server in a container and sets these defaults when unset: `PW_TEST_CONNECT_WS_ENDPOINT=ws://127.0.0.1:3893/`, `PW_TEST_CONNECT_EXPOSE_NETWORK=<loopback>`, `JAYT_DESKTOP_E2E=0` (skips the desktop WebDriver tier; `1` runs it). It fails with the start command if nothing listens. `apps/web` runs its Chrome test on macOS only when `JAYT_BROWSER` names a browser (`none` skips it everywhere). Start the server (Playwright 1.64.1, as in `pnpm-lock.yaml`; mounts are read-only, at the same paths, because pages load from `file://`): `podman run -d --name playwright-1.64.1 --ipc=host --init -p 127.0.0.1:3893:3000 -v "$PWD:$PWD:ro" -v "$HOME/.archon/workspaces:$HOME/.archon/workspaces:ro" mcr.microsoft.com/playwright:v1.64.1-noble /bin/sh -c 'npx -y playwright@1.64.1 run-server --port 3000 --host 0.0.0.0'`.

## Working rules

### Spec first, code second

- Every byte layout, enum, unit, menu item, protocol command and sequence is defined **once**, in `spec/`. Code loads or embeds the spec (`include_str!`, generated TypeScript types, PyO3 re-export); it never carries a second copy of a table.
- Evidence marks on every spec statement: **[C]** confirmed (byte-exact check or vendor-program behaviour reproduced), **[E]** empirical (seen in files or on the radio, not proven complete), **[?]** guess. Promote only with evidence. The `source` of a mark is one of the generic kinds listed in `spec/README.md` (`cat-manual`, `operating-manual`, `firmware`, `vendor-file`, `vendor-program`, `radio`, `capture`); it is never a path, a file name, a batch or probe identifier, or the name of another repository.
- Every byte is accounted for: a file is a gap-free tiling of regions of kind `structure`, `decoded`, `unused`, `zero` or `unknown`. Unknown ranges are listed in `spec/dictionary/undecoded.json` and preserved as `unknown_hex` in exports. Never drop bytes when adding a decoder.
- Lossless: `parse -> build` and `export(lossless) -> import -> build` are byte-identical for every fixture and every real file the owner tests with.

### The oracle

- The owner has a separate, private, reference implementation and a set of real files. It is the **oracle**: when the spec or the code disagrees with it, the oracle is right until the owner says otherwise. The owner tells an agent where it is in a local, uncommitted brief (`.local/` is git-ignored for this purpose).
- The oracle is consulted, never copied: **no file in this repository may reference it** — not its name, its paths, its document titles, its test or probe identifiers, nor any text copied from it. Facts learnt from it are written down here in this repository's own words with a generic `source`. Code is written from the spec in `spec/`, not transcribed from the oracle.
- A review step before every commit (the `deny-list` pre-commit hook, `tools/check_deny_list.py --diff`) greps the diff for the words and paths named in the local brief's deny list. A hit blocks the commit.

### Radio safety (hard rules, enforced in code and tests)

- The **read** path sends only the commands in `spec/dictionary/protocol_*.json` `read_allowlist`. A data-free test proves that any other command, and every set form, is refused before it reaches a transport.
- The **write** path may send only the commands and address ranges in `write_set`: for the FTX-1 the image block writes, the power/save command the vendor program sends after a write, the menu set items the vendor program sends; for the FT-3185 the clone transfer. Rules: dry run by default; a live write needs an explicit flag **and** a backup directory (any location the user chooses, a git repository included); a full backup read immediately before every write; refuse on model, image size or firmware mismatch; read back and compare after the write.
- Neither allowlist may be widened by code, configuration, an MCP client or an environment variable at run time. Widening them is a spec change that needs the owner's explicit approval in the session that makes it.
- Every live session against a real radio (read or write) needs the owner's go in that session. CI never talks to a radio: it uses the fake radios in `conformance/`.
- Until the Rust write path has been shown to produce the same frames as the oracle for the same input (conformance) **and** a live write of an unchanged backup has read back byte-identical with the owner present, every change to a real radio goes through the owner's existing tools.

### Data policy

Never commit:

- real codeplug files (`*.FTX1`, `*.FTX-1`, `*.FT3185`), radio images, vendor debug dumps, CSV exports, captures (`*.pcap`, `*.pcapng`), or YAML/JSON/HTML derived from real data;
- vendor installers, binaries, libraries, manuals, or anything extracted or decompiled from them;
- anything from the oracle (see above).

`conformance/` holds only **synthetic** data produced by `tools/make_fixtures.py` with made-up callsigns, names and frequencies; a test regenerates and compares, so a real file cannot slip in. Example values in docs and the UI are made up, too. `.gitignore` enforces the policy by extension; a pre-commit check enforces the `MANIFEST.json` of `conformance/`.

### Conventions

- Rust 2021, `clippy -D warnings`, `rustfmt` defaults; errors via `thiserror`, every parse error carries an offset and region name. No `unsafe` outside `jayt-py`/`jayt-wasm` glue. The core crate is sans-IO: no `std::net`, no serial port, no `async`.
- TypeScript strict, ESM only, types generated from `spec/schema/` (never hand-written duplicates).
- Python 3.9+ API surface, type hints, `abi3` wheels.
- Python text I/O always names its encoding (`encoding='utf-8'` on `open`, `read_text`, `write_text`, `subprocess.run(text=True)`); `tools/ci.sh` turns Python's `EncodingWarning` into an error, so a missing encoding fails on every OS, not only on Windows.
- Tests (SPEC R22): two tiers everywhere. **Unit** tests sit next to the code (Rust `#[cfg(test)]`, Python `tests/unit`, JS `*.test.ts`) and must stay fast and data-free. **Integration** tests live in `tests/integration` of each crate/package, are marked (`#[cfg(feature = "integration")]`, `@pytest.mark.integration`, vitest project `integration`) and run the shared conformance harness: for each fixture compare the radio JSON, rebuild and compare bytes, replay the protocol fixtures against the fake radios (including the error-injection cases), reproduce the expected `check` findings, and drive the CLI, the MCP server and the UI end to end.
- **No file read/write path and no radio-handling path is merged without tests in both tiers.** That means every parser, builder, exporter, importer, converter, check rule, template merge, state machine, transport, gate, backup/read-back step, MCP radio tool, Tauri command and WebSerial path. The PR template has this as a checklist item; the coverage floors of R22 are enforced in CI.
- GitHub Actions: every action, GitHub-owned ones (`actions/*`, `github/*`) included, is pinned to a full commit SHA (`uses: owner/repo@<sha> # vX.Y.Z`); a CI job rejects any other form, and the repository enforces SHA pinning and an allowlist of actions. A PR that adds an action names the allowlist entry the owner has to add. Dependabot updates the pins. `.github/workflows/actions.lock` (gh-actions-lock, `--no-narrow`) records every direct and transitive action: regenerate it with `just lock-actions` after any change to a `uses:`, never edit it by hand; zizmor lints `.github/` (`tools/ci.sh`, pre-commit; ADR 0016).
- Format detection by content, never by extension.
- Commits: Conventional Commits (`feat(core): …`, `spec(ftx1): …`, `docs: …`), one commit per logical step. Feature work goes on a branch; a PR collects several commits (a slice, not a single change). Agents commit locally **without a signature** (`git -c commit.gpgsign=false commit …`); the pre-commit hooks still run, and `tools/ci.sh` must pass before each commit. When the branch is ready, the agent tells the owner, who re-signs all of its commits at once (for example `git rebase --force-rebase --gpg-sign origin/main`). Unsigned commits are never pushed. Ask before pushing and before opening a PR; the owner merges. Exception (owner decision 2026-12-17): when the owner approves the merge of a named PR directly in the dialog of the coordinating session, that session may merge it, never with admin rights; when CI did not run, the dialog says so. A branch built on another PR is merged with a merge commit or, after a rebase-merge of its base, rebased onto `main` before signing. The licence is MIT (ADR 0022). Nothing is published to crates.io, PyPI or npmjs without the owner's explicit go — releases go to GitHub Releases and GitHub Packages (npm) only.
- Where things go: current understanding → `spec/` (facts) and `docs/ARCHITECTURE.md` (how the code is built on it); decisions → `docs/adr/` (below) and `openspec/notes.md` (requirement-level decisions only); safety rules → `docs/SAFETY.md` (mirrors this file and the spec; the spec data is authoritative).

### Code shared with rigpack (frozen paths)

- rigpack, the radio-neutral kit (sibling repository `../rigpack`), has seeded jayt's codec, comms and shell layers. The jayt files it copied are **frozen paths**, listed in `tools/kit_frozen_paths.json` (ADR 0019), one entry per layer with its seed: `codec` (`645c729`), `comms` (`ab883f2`), `shell` (`a781aa1`). A layer's entry leaves the list at its switchover (S1 codec, S2 comms, S3 shells, in that order; ADR 0020).
- A frozen path changes only for a bug fix or a radio-specific change. Every commit that touches one ends with a `Kit-Port:` trailer: `rigpack@<sha>` or `rigpack#<pr>` (the port to the kit), `pending` (the port follows; the kit ports it before the switchover), or `not-needed: <reason>` (the change is radio-specific, for example the format dispatch in `lib.rs`).
- The `kit-port` commit-msg hook and `tools/ci.sh` (`tools/check_kit_port.py`) refuse a commit without it.
- Kit pin (R23, ADR 0020): rigpack is consumed as git dependencies pinned to one full commit SHA, recorded in `tools/kit_pin.json`. No submodule, no sibling path dependency, no copy. A pin change is one commit that names the old and the new SHA and the kit changes it takes in.
- Kit findings (R26, ADR 0020): a kit defect or gap is never worked around in jayt. It goes to the PR body section "Kit findings" and to `openspec/notes.md` with the kit commit, a synthetic reproduction and the expected behaviour; the work stops there and delivers what is complete. A workaround is allowed only in a Yaesu pack and only for a Yaesu fact.

### Requirements (OpenSpec)

- Requirements are OpenSpec capabilities in `openspec/specs/`; a rule has the ID `R<n>.<m>` (`R<n>` is the number of the old requirement; IDs are never renumbered), one SHALL sentence, a scenario with WHEN and THEN, and one `Tests:` line that names existing test paths or says `no test`. `openspec/config.yaml` holds the house rules, and `tools/tests/test_requirements.py` checks them without Node.
- Change cycle: a change of behaviour is an OpenSpec change `openspec/changes/<issue>-<slug>/` (proposal, delta specs, tasks, and a design when needed). Write it before the code, tick the tasks, and archive it in the same pull request, so that `openspec/specs/` holds the new text. A refactor, a tooling, CI or docs change needs none.
- Commands: `just reqs <args>` runs the pinned CLI (`tools/reqs`, telemetry off), `just reqs-validate` validates every capability (strict) and the archived changes; `tools/ci.sh` runs both in its javascript step. The agent skills for the cycle are in `.agents/skills`.
- A change of R9 or R12 (the gates, the write tiers) or of an allowlist needs the owner; the proposal says so in its first line.

### Architecture Decision Records

- Every decision that is hard to reverse or that a later reader would otherwise have to rediscover gets an ADR in `docs/adr/NNNN-short-title.md` (MADR format: Context, Decision drivers, Considered options, Decision, Consequences, plus `Status: proposed | accepted | superseded by NNNN` and the date). Examples: one Rust core with bindings instead of per-language implementations; Kaitai + JSON dictionary as the spec; sans-IO protocol core; safety tiers and the MCP gating; partial block writes for channel updates; Tauri; Svelte vs React; private release targets.
- An ADR is written **before** the work that depends on it and is `proposed` until the owner accepts it; the owner's "go" in a session accepts it (note the date). Never edit an accepted ADR's decision; supersede it with a new one.
- `docs/adr/README.md` is the index (number, title, status, date), kept in order. `tools/ci.sh` checks that every ADR file is listed and every `superseded by` points at an existing ADR.
- Live radio sessions (date, what was sent, outcome) are not ADRs; they go to `docs/SAFETY.md` under "Live sessions".

## Subagents

Work is done by subagents; prefer the cheaper model where it is good enough:

- **haiku**: listings, grepping, running test suites and reporting results, extracting tables into JSON given an exact schema, checking links in the generated docs, the oracle deny-list grep.
- **sonnet**: the default for real work: writing `.ksy` and dictionary entries from a described layout, Rust modules against a written spec section, bindings, TypeScript, UI components, tests, docs pages, fixture generators.
- **opus** (the coordinator): planning, splitting work, cross-checking a subagent's spec entries against the oracle, resolving contradictions between formats, safety-relevant code (allowlists, write gates, MCP tool gating), and every decision that goes back to the owner.

Give each subagent: the requirement ID it serves, the exact spec section or file it implements, absolute paths, the evidence standard, and the rule that its findings are claims until checked. A subagent never receives the location of the oracle unless the coordinator decides the task needs it, and then with the deny list.
