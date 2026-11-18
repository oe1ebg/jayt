// Builds crates/jayt-wasm with wasm-pack (target `web`: one ES module that runs in browsers and, with the bytes handed to
// init(), in Node; see src/wasm.ts) into two directories of the same layout and name (jayt_wasm):
//   wasm-pkg/      the full build (default features, `write` included): what the package publishes and what Node and desktop use;
//   wasm-pkg-web/  built with --no-default-features, i.e. without the write machines: what the production web page is built
//                  from (apps/web/vite.config.ts aliases the glue to it for `vite build`; ADR 0017). Not published.
// wasm-pack and the rustup target wasm32-unknown-unknown are pinned dev tools (tools/build_deps.json, docs/DEVELOPMENT.md).
//
// After each wasm-pack run the module is optimised in place with the pinned wasm-opt (binaryen, tools/build_deps.json,
// fetched by `uv run tools/fetch_build_deps.py` into .cache/build-deps/) at -Oz. wasm-pack's own wasm-opt step stays off
// (`wasm-opt = false` in crates/jayt-wasm/Cargo.toml): it would download an unpinned binaryen. This script only looks the
// pinned binary up and never downloads; the build fails before wasm-pack runs when it is missing.
//
// Feature flags: wasm-opt rejects a module that uses a post-MVP feature it was not told about. The set of features is not
// guessed. rustc/LLVM record the features the module uses in its `target_features` custom section, and this script maps
// each `+feature` there to the wasm-opt flag. A module without that section gets the fixed set the stable rustc enables
// for wasm32-unknown-unknown by default (sign-ext, mutable-globals, multivalue, reference-types, bulk-memory,
// nontrapping-fptoint). Newer rustc records `bulk-memory-opt` (memory.copy and memory.fill only) and
// `call-indirect-overlong` as separate features; binaryen 133 has a flag for each. The repository sets no RUSTFLAGS or target-feature options (rust-toolchain.toml only pins the channel).
import { readFile, rename, rm } from 'node:fs/promises';
import { existsSync, readFileSync } from 'node:fs';
import { spawnSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { TextDecoder } from 'node:util';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const repo = path.resolve(root, '../..');
const crate = path.resolve(root, '../../crates/jayt-wasm');

const builds = [
  { out: path.join(root, 'wasm-pkg'), cargoArgs: [] },
  { out: path.join(root, 'wasm-pkg-web'), cargoArgs: ['--no-default-features'] },
];

// target-feature name (as in the wasm tool-conventions) -> wasm-opt flag
const FEATURE_FLAGS = {
  'sign-ext': '--enable-sign-ext',
  'mutable-globals': '--enable-mutable-globals',
  multivalue: '--enable-multivalue',
  'reference-types': '--enable-reference-types',
  'bulk-memory': '--enable-bulk-memory',
  'bulk-memory-opt': '--enable-bulk-memory-opt',
  'call-indirect-overlong': '--enable-call-indirect-overlong',
  'nontrapping-fptoint': '--enable-nontrapping-float-to-int',
  simd128: '--enable-simd',
  atomics: '--enable-threads',
  'tail-call': '--enable-tail-call',
  'extended-const': '--enable-extended-const',
  'exception-handling': '--enable-exception-handling',
  multimemory: '--enable-multimemory',
};
const FALLBACK_FEATURES = ['sign-ext', 'mutable-globals', 'multivalue', 'reference-types', 'bulk-memory', 'nontrapping-fptoint'];

function fail(message, status = 1) {
  console.error(message);
  process.exit(status);
}

/** Path of the pinned wasm-opt (a lookup only; never downloads). Exits 1 naming the fetch command when it is absent. */
function findWasmOpt() {
  const hint = 'run `uv run tools/fetch_build_deps.py` to fetch the pinned binaryen';
  const deps = JSON.parse(readFileSync(path.join(repo, 'tools', 'build_deps.json'), 'utf8'));
  const entry = deps.binaryen;
  if (!entry) fail(`tools/build_deps.json has no binaryen entry; ${hint}`);
  const os = { darwin: 'darwin', linux: 'linux', win32: 'windows' }[process.platform];
  const cpu = { arm64: 'arm64', x64: 'amd64' }[process.arch];
  const key = `${os}-${cpu}`;
  const platform = entry.platforms?.[key];
  if (!os || !cpu || !platform) fail(`binaryen has no pinned download for ${key}; ${hint}`);
  const exe = path.join(repo, '.cache', 'build-deps', `binaryen-${entry.version}`, platform.executable);
  if (!existsSync(exe)) fail(`wasm-opt not found at ${exe}; ${hint}`);
  return exe;
}

/** Reads one LEB128 unsigned integer at `pos`; returns [value, next position]. */
function leb(bytes, pos) {
  let value = 0;
  let shift = 0;
  for (;;) {
    const b = bytes[pos++];
    value += (b & 0x7f) * 2 ** shift;
    if ((b & 0x80) === 0) return [value, pos];
    shift += 7;
  }
}

/** The `+feature` names of the module's `target_features` custom section, or null when the section is absent. */
function targetFeatures(bytes) {
  const text = new TextDecoder();
  let pos = 8; // magic + version
  while (pos < bytes.length) {
    const id = bytes[pos++];
    let size;
    [size, pos] = leb(bytes, pos);
    const end = pos + size;
    if (id === 0) {
      let nameLen;
      let p;
      [nameLen, p] = leb(bytes, pos);
      if (text.decode(bytes.subarray(p, p + nameLen)) === 'target_features') {
        p += nameLen;
        let count;
        [count, p] = leb(bytes, p);
        const features = [];
        for (let i = 0; i < count; i++) {
          const prefix = String.fromCharCode(bytes[p++]); // '+' used, '-' disallowed, '=' used and required
          let len;
          [len, p] = leb(bytes, p);
          const name = text.decode(bytes.subarray(p, p + len));
          p += len;
          if (prefix === '+' || prefix === '=') features.push(name);
        }
        return features;
      }
    }
    pos = end;
  }
  return null;
}

async function optimise(wasmOpt, file) {
  const features = targetFeatures(new Uint8Array(await readFile(file))) ?? FALLBACK_FEATURES;
  const flags = features.map((f) => FEATURE_FLAGS[f] ?? fail(`the module uses the target feature ${f}, which build-wasm.mjs does not map to a wasm-opt flag`));
  const tmp = `${file}.opt`;
  const run = spawnSync(wasmOpt, ['-Oz', ...flags, file, '-o', tmp], { stdio: 'inherit' });
  if (run.error) fail(`could not run wasm-opt (${run.error.message}); run \`uv run tools/fetch_build_deps.py\``);
  if (run.status !== 0) {
    await rm(tmp, { force: true });
    process.exit(run.status ?? 1);
  }
  await rename(tmp, file);
}

const wasmOpt = findWasmOpt();

for (const { out, cargoArgs } of builds) {
  const args = ['build', crate, '--target', 'web', '--release', '--no-pack', '--out-dir', out, '--out-name', 'jayt_wasm', ...cargoArgs];
  const run = spawnSync('wasm-pack', args, { stdio: 'inherit', shell: process.platform === 'win32' });
  if (run.error) {
    console.error(`could not run wasm-pack (${run.error.message}); install the pinned dev tools: uv run tools/install_dev_tools.py`);
    process.exit(1);
  }
  if (run.status !== 0) process.exit(run.status ?? 1);
  // wasm-pack drops a .gitignore into its output directory; both directories are ignored by the repository's own
  await rm(path.join(out, '.gitignore'), { force: true });
  await optimise(wasmOpt, path.join(out, 'jayt_wasm_bg.wasm'));
}
