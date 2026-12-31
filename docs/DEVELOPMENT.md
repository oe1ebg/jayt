# Development setup

Everything a developer machine needs to build, test and check this repository. Two kinds of dependencies:
**system tools** you install once with your package manager, and **pinned dev tools** whose exact versions live in
`tools/build_deps.json` and are installed by `just dev-tools` (CI installs the exact pins with `--exact`; locally a
version with the same major, or the same minor for 0.x, is accepted, e.g. a newer one from Homebrew).

## System tools

| Tool | Why | macOS (Homebrew) | Debian/Ubuntu |
|---|---|---|---|
| rustup | the Rust toolchain pinned in `rust-toolchain.toml` (compiler, rustfmt, clippy); targets and components for wasm and coverage | `brew install rustup` (keg-only: put `$(brew --prefix rustup)/bin` before `/opt/homebrew/bin` in `PATH`, or `brew unlink rust`) | `curl https://sh.rustup.rs` installer or `apt install rustup` |
| uv | every Python tool in `tools/` and the Python binding (never `pip install` into the system Python); `.python-version` pins the interpreter uv picks to 3.12, as in CI, so a system Python 3.9 is never used for the tools | `brew install uv` | the uv installer |
| just | the runbook (`just` lists the recipes) | `brew install just` | `apt install just` |
| Java runtime + kaitai-struct-compiler 0.11 | compiling the `.ksy` files in `just spec` | `brew install kaitai-struct-compiler` | the `.deb` of the kaitai release (CI: `tools/build_deps.json`) |
| Node.js | the JavaScript workspace (`packages/`, `apps/`); 26 or newer | `brew install node` | `apt install nodejs` or nodesource |
| git, pre-commit | commits and the local hooks | `brew install git`; pre-commit runs via `uvx` (`just hooks`) | `apt install git` |

On Debian/Ubuntu the Tauri crate of `apps/desktop` also needs the WebKitGTK and GTK development packages to compile (the unit
tier builds it): `bash tools/install_linux_desktop_deps.sh` installs them (CI uses the same script). macOS and Windows need
nothing extra.

## Pinned dev tools (`tools/build_deps.json`, `just dev-tools`)

| Tool | Pinned | Why | Installed by |
|---|---|---|---|
| cargo-llvm-cov | 0.9.1 | Rust coverage and its floors (`just coverage`) | `cargo install --locked`, plus the rustup component `llvm-tools-preview` |
| cargo-deny | 0.20.2 | dependency policy: licences, RustSec advisories, bans, sources (`just audit`, `deny.toml`) | `cargo install --locked` |
| wasm-pack | 0.15.0 | builds `crates/jayt-wasm` for `packages/jayt-js` | `cargo install --locked`, plus the rustup target `wasm32-unknown-unknown` |
| pnpm | 12.15.0 | the JavaScript workspace | `npm install -g` |

### The two WebAssembly packages

binaryen (`wasm-opt`) is a pinned build dependency, fetched by `uv run tools/fetch_build_deps.py` into `.cache/build-deps/`. The wasm build (`pnpm -F jayt build`) fails without it.

`pnpm -F jayt build` (`packages/jayt-js/scripts/build-wasm.mjs`) runs wasm-pack twice on `crates/jayt-wasm`:

- `wasm-pkg/`: default features, including the Cargo feature `write` (the write machines `Ftx1Write`, `Ft3185Write`). This is
  the package that is published, and the one Node, vitest, the desktop app and every test use.
- `wasm-pkg-web/`: `--no-default-features`, so no write machine exists in its glue or module. Git-ignored, never published,
  not in `files` of `package.json`. `vite build` of `apps/web` aliases the glue of `jayt` to it (ADR 0017, option A);
  vitest does not.

Both are built whenever `jayt` is built (`pnpm -r build`, which `tools/ci.sh` runs before lint and tests): the web build
and the unit test that checks the exports of both packages need `wasm-pkg-web/`. `tools/ci.sh` also runs clippy and the
tests of `jayt-wasm` with and without `write` (`--no-default-features`).

Download-only build dependencies (the Mermaid JS for the docs, binaryen for the wasm build, the kaitai `.deb` in CI) are pinned by version and
sha256 in the same file and fetched by `just deps` into the git-ignored `.cache/` (ADR 0012).

## Workflow tools (ADR 0016)

| Tool | Pinned | Why | Installed by |
|---|---|---|---|
| gh-actions-lock | 0.4.1 | `.github/workflows/actions.lock`: every direct and transitive action with its commit and repository ids | release binary per platform, pinned by sha256 in `tools/build_deps.json` (`gh_actions_lock`), fetched into `.cache/` by `tools/fetch_build_deps.py`; not `gh extension install` |
| zizmor | 1.32.0 | lints the workflows and `dependabot.yml` (`.github/zizmor.yml` holds the ignores, each with its reason) | the `dev` group of `pyproject.toml` (`uv sync --group dev`, hashes in `uv.lock`; Python 3.11 or newer) |

Both are young releases (under two weeks old on 2026-11-12) that the owner accepted. `tools/ci.sh` and the pre-commit
hooks run the lock check offline (`tools/check_action_lock.py`) and zizmor (`--offline`, or with the online audits when
`GH_TOKEN` is set); the Ubuntu job of `ci.yml` also verifies the lock online.

After you add, remove or change a `uses:` in a workflow, regenerate the lock (needs network and a `gh auth login` or
`GH_TOKEN`) and commit it with the workflow change:

```bash
just lock-actions                          # tools/check_action_lock.py --write: gh-actions-lock --no-narrow, then the offline check
uv run tools/check_action_lock.py --online # optional: the check CI runs
just zizmor --offline                      # the workflow lint
```

The tool must not rewrite our `owner/repo@<sha> # vX.Y.Z` pins; the wrapper restores the workflow files and fails if it does.
Two PRs that change `uses:` conflict in the lock: regenerate it, never merge it by hand.

## Requirements (OpenSpec)

The requirements R1 to R27 are OpenSpec capabilities in `openspec/specs/` (ADR 0023); the charter is `openspec/project.md` and the decision log `openspec/notes.md`. The CLI `@fission-ai/openspec` is pinned to an exact version in the private workspace package `tools/reqs` and runs only through `just reqs <args>` (telemetry off: `OPENSPEC_TELEMETRY=0`, `DO_NOT_TRACK=1`). `just reqs-validate` validates every capability (strict) and the archived changes; it needs `pnpm install`. `tools/ci.sh` runs the same two commands in its javascript step. The house rules (SHALL, scenario with WHEN and THEN, one `Tests:` line with existing paths) are also checked without Node by `tools/tests/test_requirements.py`. A change of behaviour is a change under `openspec/changes/`, archived in the same pull request (see `AGENTS.md`).

## The rigpack kit

Cargo fetches the kit (`rigpack-spec`, `rigpack-codec`) from its public repository, `https://github.com/oe1ebg/rigpack`, at the commit pinned in `tools/kit_pin.json`; the first build needs network access to GitHub. `uv run tools/check_kit_pin.py` checks that every kit reference names the pinned commit (it runs in `tools/ci.sh`; no network). To change the pin, edit the pin file, the references in `Cargo.toml` and run `cargo update -p rigpack-spec -p rigpack-codec` so that `Cargo.lock` follows, then run the check.

## First time

```bash
just dev-tools        # pinned dev tools (and the rustup target/component they need)
just deps             # pinned downloads
just hooks            # pre-commit hooks
just ci               # what CI runs (unit tier); `just ci --integration`, `just coverage`, `just audit`
```

Adding a tool to either list is a dependency decision for the owner; a new pinned tool goes into
`tools/build_deps.json` and into the table above (a test checks that every pinned tool is listed here).
