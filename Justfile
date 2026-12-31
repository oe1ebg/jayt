# Runbook for recurring tasks (ADR 0011). `just` lists them. Every recipe is a thin wrapper; the logic lives in tools/.

set shell := ["bash", "-euo", "pipefail", "-c"]

default:
    @just --list

# unit tier, as CI runs it (add --integration / --coverage as arguments)
ci *ARGS:
    tools/ci.sh {{ARGS}}

# validate spec/ (schemas, cross-references, tiling, ksy marks), compile the .ksy files and decode every fixture with the generated parser
spec *ARGS:
    uv run --group dev tools/spec_check.py --kaitai {{ARGS}}

# regenerate conformance/ deterministically
fixtures:
    uv run tools/make_fixtures.py

# check that conformance/ regenerates byte for byte and matches MANIFEST.json
fixtures-check:
    uv run tools/make_fixtures.py --check

# build the jayt command-line tool (release) into target/release/jayt
build:
    cargo build --release -p jayt-cli
    @echo "built: $(pwd)/target/release/jayt"

# run the desktop app from source (dev server, live reload, web inspector); builds the WebAssembly core and the shared UI first
desktop:
    pnpm install --frozen-lockfile
    pnpm --filter "desktop^..." build
    pnpm -F desktop tauri dev

# build the desktop app bundles (unsigned) into target/release/bundle/; extra arguments go to `tauri build`, e.g. `--bundles app`
build-desktop *args:
    pnpm install --frozen-lockfile
    pnpm --filter "desktop^..." build
    CI=true pnpm -F desktop tauri build {{args}}
    @echo "built: $(pwd)/target/release/bundle/"

# remove build output: the Rust target/ directory and the generated docs in site/ (keeps .cache/ with the pinned downloads)
clean:
    cargo clean
    rm -rf site/

# install the pinned developer tools (cargo-llvm-cov and its rustup component; versions in tools/build_deps.json)
dev-tools:
    uv run tools/install_dev_tools.py

# dependency policy of the Rust workspace: licences, RustSec advisories, bans, sources (deny.toml; needs `just dev-tools`)
audit:
    cargo deny check

# unit + integration tiers with coverage and the enforced floors (tools/coverage_floors.json); needs `just dev-tools`
coverage:
    tools/ci.sh --integration --coverage

# regenerate .github/workflows/actions.lock after a workflow change (network and a gh login or GH_TOKEN; ADR 0016)
lock-actions:
    uv run tools/check_action_lock.py --write

# lint the workflows with the pinned zizmor (add --offline to skip the online audits)
zizmor *ARGS:
    uv run --group dev zizmor --no-progress {{ARGS}} .github

# fetch the pinned build-time dependencies (Mermaid) into .cache/build-deps/
deps:
    uv run tools/fetch_build_deps.py

# build the HTML documentation into site/ (fetches the pinned Mermaid on first use)
docs out="site/":
    uv run tools/spec_docs.py -o {{out}} --check-links --mermaid "$(uv run -q tools/fetch_build_deps.py --path mermaid)"

# unit tests of the repository tools
test-tools:
    uv run --group dev pytest tools/tests -q

# THIRD-PARTY-NOTICES.txt of a release (licence texts of every shipped Rust crate and npm package; needs `cargo fetch` and `pnpm install`); `just notices --check` only checks the licences
notices *ARGS="--out release/THIRD-PARTY-NOTICES.txt":
    uv run tools/third_party.py {{ARGS}}

# deny-list grep over all tracked files (needs JAYT_DENY_LIST from the local brief)
deny:
    uv run tools/check_deny_list.py

# install the git pre-commit hooks
hooks:
    uvx pre-commit install

# run every pre-commit hook on all files
pre-commit:
    uvx pre-commit run --all-files

# the requirements (OpenSpec, ADR 0023): the pinned CLI with telemetry off; `just reqs list --specs`, `just reqs new change <name>`
reqs *args:
    @OPENSPEC_TELEMETRY=0 DO_NOT_TRACK=1 pnpm --silent --filter jayt-reqs run reqs {{args}}

# validate the requirements, strict, and the archived changes (needs `pnpm install`)
reqs-validate:
    @just reqs validate --all --strict --no-interactive
    @just reqs validate --archived --no-interactive
