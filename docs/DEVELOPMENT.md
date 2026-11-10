# Development setup

Everything a developer machine needs to build, test and check this repository. Two kinds of dependencies:
**system tools** you install once with your package manager, and **pinned dev tools** whose exact versions live in
`tools/build_deps.json` and are installed by `just dev-tools` (CI installs the exact pins with `--exact`; locally a
version with the same major, or the same minor for 0.x, is accepted, e.g. a newer one from Homebrew).

## System tools

| Tool | Why | macOS (Homebrew) | Debian/Ubuntu |
|---|---|---|---|
| rustup | the Rust toolchain pinned in `rust-toolchain.toml` (compiler, rustfmt, clippy); targets and components for wasm and coverage | `brew install rustup` (keg-only: put `$(brew --prefix rustup)/bin` before `/opt/homebrew/bin` in `PATH`, or `brew unlink rust`) | `curl https://sh.rustup.rs` installer or `apt install rustup` |
| uv | every Python tool in `tools/` and the Python binding (never `pip install` into the system Python) | `brew install uv` | the uv installer |
| just | the runbook (`just` lists the recipes) | `brew install just` | `apt install just` |
| Java runtime + kaitai-struct-compiler 0.11 | compiling the `.ksy` files in `just spec` | `brew install kaitai-struct-compiler` | the `.deb` of the kaitai release (CI: `tools/build_deps.json`) |
| Node.js | the JavaScript workspace (`packages/`, `apps/`) | `brew install node` | `apt install nodejs` or nodesource |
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

Download-only build dependencies (the Mermaid JS for the docs, the kaitai `.deb` in CI) are pinned by version and
sha256 in the same file and fetched by `just deps` into the git-ignored `.cache/` (ADR 0012).

## First time

```bash
just dev-tools        # pinned dev tools (and the rustup target/component they need)
just deps             # pinned downloads
just hooks            # pre-commit hooks
just ci               # what CI runs (unit tier); `just ci --integration`, `just coverage`, `just audit`
```

Adding a tool to either list is a dependency decision for the owner; a new pinned tool goes into
`tools/build_deps.json` and into the table above (a test checks that every pinned tool is listed here).
