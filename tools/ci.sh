#!/usr/bin/env bash
# Runs what CI runs. Unit tier by default; --integration adds the integration tier; --coverage adds coverage.
# --coverage measures Python, Rust and JavaScript (v8 provider) and enforces tools/coverage_floors.json.
# --e2e adds the browser end-to-end tier of packages/ui (Playwright: Chromium and Firefox, builds apps/web first; runs `pnpm -F @jayt/ui test:e2e`),
# the browser tier of packages/jayt-js (the conformance harness in Chromium and Firefox against wasm-pkg-web; runs the `test:browser` script of jayt)
# and the desktop WebDriver tier (`pnpm -F desktop test:e2e`: the e2e build of apps/desktop with a scripted radio, driven through its embedded WebDriver server); it is not part of --coverage.
# Every step is skipped with a note while the component it tests does not exist yet (bootstrap phase).
set -euo pipefail
cd "$(dirname "$0")/.."

INTEGRATION=0; COVERAGE=0; E2E=0
for a in "$@"; do
  case "$a" in
    --integration) INTEGRATION=1 ;;
    --coverage) COVERAGE=1 ;;
    --e2e) E2E=1 ;;
    *) echo "usage: tools/ci.sh [--integration] [--coverage] [--e2e]" >&2; exit 2 ;;
  esac
done

if [ "$E2E" = 1 ] && [ "$(uname -s)" = Darwin ]; then
  # macOS never starts a browser itself (local browsers are suspected in crashes of the window server): Playwright connects to a server in a container
  export PW_TEST_CONNECT_WS_ENDPOINT="${PW_TEST_CONNECT_WS_ENDPOINT:-ws://127.0.0.1:3893/}"
  export PW_TEST_CONNECT_EXPOSE_NETWORK="${PW_TEST_CONNECT_EXPOSE_NETWORK:-<loopback>}"
  export JAYT_DESKTOP_E2E="${JAYT_DESKTOP_E2E:-0}"
  echo "   (macOS: browsers run on the Playwright server $PW_TEST_CONNECT_WS_ENDPOINT)"
  hostport="${PW_TEST_CONNECT_WS_ENDPOINT#ws://}"; hostport="${hostport%%/*}"
  if ! (exec 3<>"/dev/tcp/${hostport%:*}/${hostport##*:}") 2>/dev/null; then
    echo "error: no Playwright server listens on $PW_TEST_CONNECT_WS_ENDPOINT; no browser is started on macOS. Start it (see AGENTS.md, Tests):" >&2
    echo "  podman run -d --name playwright-1.64.1 --ipc=host --init -p 127.0.0.1:3893:3000 -v \"$PWD:$PWD:ro\" -v \"\$HOME/.archon/workspaces:\$HOME/.archon/workspaces:ro\" mcr.microsoft.com/playwright:v1.64.1-noble /bin/sh -c 'npx -y playwright@1.64.1 run-server --port 3000 --host 0.0.0.0'" >&2
    exit 1
  fi
fi

# Python tools: a text read/write without an explicit encoding is an error (Windows defaults to cp1252)
export PYTHONWARNDEFAULTENCODING=1 PYTHONWARNINGS=error::EncodingWarning

step() { printf '\n== %s\n' "$*"; }
skip() { printf '   (skipped: %s)\n' "$*"; }

step "action pins"
uv run tools/check_action_pins.py

step "action lock (offline: every uses: has an entry in .github/workflows/actions.lock)"
if [ ! -f .github/workflows/actions.lock ]; then skip "no actions.lock yet"
elif ! uv run -q tools/fetch_build_deps.py --path gh_actions_lock >/dev/null 2>&1; then
  skip "the pinned gh-actions-lock binary is not cached and cannot be downloaded (CI verifies online)"
else uv run tools/check_action_lock.py; fi

step "workflow lint (zizmor, .github/zizmor.yml)"
if ! uv run --group dev zizmor --version >/dev/null 2>&1; then skip "zizmor needs Python 3.11 or newer (uv sync --group dev)"
elif [ -n "${GH_TOKEN:-${GITHUB_TOKEN:-}}" ]; then uv run --group dev zizmor --no-progress .github  # online audits too
else uv run --group dev zizmor --offline --no-progress .github; fi

step "ADR index"
uv run tools/check_adr_index.py

step "kit freeze (Kit-Port: trailer on commits that touch tools/kit_frozen_paths.json, ADR 0019)"
uv run tools/check_kit_port.py

step "kit pin (every reference to the kit names the commit of tools/kit_pin.json, R23)"
uv run tools/check_kit_pin.py

step "tool tests"
if [ -d tools/tests ]; then
  if [ "$COVERAGE" = 1 ]; then
    # one measured run over the selected tiers; floors are in tools/coverage_floors.json (SPEC R22)
    uv run --group dev python -m coverage erase
    if [ "$INTEGRATION" = 1 ]; then SEL=(); else SEL=(-m "not integration"); fi
    uv run --group dev python -m coverage run -m pytest tools/tests -q -n auto -W error::EncodingWarning ${SEL[@]+"${SEL[@]}"}
    # the floors are checked once, after the Python binding's tests have added their data (step "python")
  else
    uv run --group dev pytest tools/tests -q -n auto -W error::EncodingWarning -m "not integration"
    if [ "$INTEGRATION" = 1 ]; then uv run --group dev pytest tools/tests -q -n auto -W error::EncodingWarning -m integration; fi
  fi
else skip "no tool tests yet"; fi

step "spec"
# --kaitai compiles spec/ksy (kaitai-struct-compiler on PATH) and decodes every fixture with the generated parser
if ls spec/dictionary/*.json >/dev/null 2>&1; then uv run --group dev tools/spec_check.py --kaitai; else skip "no dictionary files yet"; fi

step "fixtures"
if [ -f conformance/MANIFEST.json ]; then uv run tools/make_fixtures.py --check; else skip "no fixtures yet"; fi

step "docs"
if ls spec/dictionary/*.json >/dev/null 2>&1; then
  uv run tools/spec_docs.py -o site/ --check-links --mermaid "$(uv run -q tools/fetch_build_deps.py --path mermaid)"
else skip "no spec to render yet"; fi

step "rust"
if [ -f Cargo.toml ]; then
  cargo fmt --all -- --check
  cargo clippy --workspace --all-targets -- -D warnings
  # jayt-wasm without its default feature `write` (the build the web page uses, ADR 0017): clippy and unit tests
  cargo clippy -p jayt-wasm --all-targets --no-default-features -- -D warnings
  cargo test -p jayt-wasm --no-default-features
  if [ "$COVERAGE" = 1 ]; then
    # one measured run over the selected tiers (unit, plus integration when asked) -> one lcov; floors: tools/coverage_floors.json
    mkdir -p coverage; rm -f coverage/rust.lcov
    if [ "$INTEGRATION" = 1 ]; then FEAT=(--features integration); else FEAT=(); fi
    eval "$(uv run -q tools/install_dev_tools.py --llvm-env)"  # a rustup-less Rust: point cargo-llvm-cov at a matching LLVM
    cargo llvm-cov --workspace ${FEAT[@]+"${FEAT[@]}"} --lcov --output-path coverage/rust.lcov
    uv run --group dev tools/check_coverage.py --rust
  else
    cargo test --workspace
    if [ "$INTEGRATION" = 1 ]; then cargo test --workspace --features integration; fi
  fi
else skip "no Cargo workspace yet"; fi

step "dependency policy (cargo-deny, deny.toml)"
if [ -f deny.toml ] && cargo deny --version >/dev/null 2>&1; then cargo deny check; else skip "cargo-deny not installed (just dev-tools; CI runs it nightly and with full-ci)"; fi

step "python"
if [ -d crates/jayt-py ]; then
  uv run --project crates/jayt-py maturin develop --release -m crates/jayt-py/Cargo.toml
  if [ "$COVERAGE" = 1 ]; then
    # the pure-Python package (crates/jayt-py/python/jayt) is measured; its data joins the tools' in coverage/ (parallel mode)
    if [ "$INTEGRATION" = 1 ]; then SEL=(); else SEL=(-m "not integration"); fi
    COVERAGE_FILE="$PWD/coverage/.coverage" uv run --project crates/jayt-py python -m coverage run --rcfile=crates/jayt-py/pyproject.toml --parallel-mode -m pytest crates/jayt-py/tests -q ${SEL[@]+"${SEL[@]}"}
  else
    uv run --project crates/jayt-py pytest crates/jayt-py/tests -m "not integration"
    if [ "$INTEGRATION" = 1 ]; then uv run --project crates/jayt-py pytest crates/jayt-py/tests -m integration; fi
  fi
else skip "no Python binding yet"; fi
if [ "$COVERAGE" = 1 ] && [ -d tools/tests ]; then uv run --group dev tools/check_coverage.py --python; fi

step "javascript"
if [ ! -f pnpm-workspace.yaml ]; then skip "no pnpm workspace yet"
elif ! command -v pnpm >/dev/null || ! command -v wasm-pack >/dev/null; then
  # the build of packages/jayt-js runs wasm-pack on crates/jayt-wasm; CI installs both (docs/DEVELOPMENT.md)
  skip "pnpm or wasm-pack not installed (just dev-tools; CI installs the pinned versions)"
  if [ "$COVERAGE" = 1 ]; then echo "   JavaScript coverage was not measured"; fi
else
  pnpm install --frozen-lockfile
  # the requirements (OpenSpec, ADR 0023; `just reqs-validate` runs the same two commands), telemetry off. A check that sits
  # here, not in its own step, because only this step has node_modules
  OPENSPEC_TELEMETRY=0 DO_NOT_TRACK=1 pnpm --silent --filter jayt-reqs run reqs validate --all --strict --no-interactive
  OPENSPEC_TELEMETRY=0 DO_NOT_TRACK=1 pnpm --silent --filter jayt-reqs run reqs validate --archived --no-interactive
  # build first: the lint of packages/ui and apps/web type-checks the components against the built jayt package
  # the wasm build runs the pinned wasm-opt (binaryen) from .cache/build-deps/
  uv run -q tools/fetch_build_deps.py
  pnpm -r build
  if [ "$INTEGRATION" = 1 ]; then
    # the wasm modules exist only now; the run of the tool tests above skipped this test (each spec text occurs once in them)
    # the web bundle check needs the built jayt package, so it runs here too
    uv run --group dev pytest tools/tests/test_wasm_embeds_once.py tools/tests/test_check_web_bundle.py -q -W error::EncodingWarning -m integration
  fi
  pnpm -r lint
  if [ "$E2E" = 1 ]; then
    # browser tiers: the e2e global setup rebuilds apps/web; the jayt-js browser project needs the wasm-pkg-web built above; both need the Playwright browsers (pnpm -F @jayt/ui exec playwright install chromium firefox)
    pnpm -F @jayt/ui test:e2e
    pnpm -F jayt test:browser
    # desktop WebDriver tier: builds the e2e build of apps/desktop (scripted radio, embedded WebDriver server) and drives its window
    case "$(uname -s)" in
      Darwin | Linux | MINGW* | MSYS* | CYGWIN*)
        if [ "${JAYT_DESKTOP_E2E:-1}" = 0 ]; then
          echo "   (skipped: desktop WebDriver tier: JAYT_DESKTOP_E2E=0)"
        elif [ "$(uname -s)" = Linux ] && [ -z "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ] && ! command -v xvfb-run >/dev/null; then
          echo "   (skipped: desktop WebDriver tier: Linux without a display; run under xvfb-run)"
        else
          pnpm -F desktop test:e2e
        fi ;;
      *) echo "   (skipped: desktop WebDriver tier: no supported WebView on $(uname -s))" ;;
    esac
  fi
  if [ "$COVERAGE" = 1 ]; then
    # one measured vitest run per package over the selected tiers -> coverage/js-<package>.lcov; floors: tools/coverage_floors.json
    # (the reports directory is relative to the package, so it works the same on Windows and Linux)
    mkdir -p coverage; rm -f coverage/js-*.lcov; rm -rf coverage/js-tmp
    if [ "$INTEGRATION" = 1 ]; then PROJ=(--project unit --project integration); else PROJ=(--project unit); fi
    pnpm -F jayt run typecheck   # prerequisites of the package scripts `test`
    pnpm -F @jayt/ui run gen:menu
    for pkg in "jayt:jayt-js" "@jayt/ui:ui" "web:web"; do
      IFS=: read -r name short <<<"$pkg"
      pnpm -F "$name" exec vitest run "${PROJ[@]}" --coverage --coverage.reportsDirectory="../../coverage/js-tmp/$short"
      mv "coverage/js-tmp/$short/lcov.info" "coverage/js-$short.lcov"
    done
    rm -rf coverage/js-tmp
    uv run --group dev tools/check_coverage.py --js
    # apps/desktop is not measured (no floor): run its tests as `pnpm -r test` would
    pnpm -F desktop test
    if [ "$INTEGRATION" = 1 ]; then pnpm -F desktop test:integration; fi
  else
    pnpm -r test
    if [ "$INTEGRATION" = 1 ]; then pnpm -r test:integration; fi
  fi
  if [ "$INTEGRATION" = 1 ]; then
    # the production bundle of apps/web must hold no protocol dictionary (the USB ids come from the core)
    uv run tools/check_web_bundle.py
  fi
fi

step "third-party licences (tools/third_party.py --check; the policy is deny.toml)"
# after the javascript step, so that node_modules exists; without cargo the step cannot run, without node_modules only the npm part is skipped (with a note)
if [ -f deny.toml ] && command -v cargo >/dev/null 2>&1; then uv run tools/third_party.py --check; else skip "cargo or deny.toml missing"; fi

step "deny list"
if [ -n "${JAYT_DENY_LIST:-}" ]; then uv run tools/check_deny_list.py; else skip "JAYT_DENY_LIST not set (CI secret / .local brief)"; fi

printf '\nall steps done\n'
