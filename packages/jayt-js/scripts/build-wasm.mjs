// Builds crates/jayt-wasm with wasm-pack (target `web`: one ES module that runs in browsers and, with the bytes handed to
// init(), in Node; see src/wasm.ts) into two directories of the same layout and name (jayt_wasm):
//   wasm-pkg/      the full build (default features, `write` included): what the package publishes and what Node and desktop use;
//   wasm-pkg-web/  built with --no-default-features, i.e. without the write machines: what the production web page is built
//                  from (apps/web/vite.config.ts aliases the glue to it for `vite build`; ADR 0017). Not published.
// wasm-pack and the rustup target wasm32-unknown-unknown are pinned dev tools (tools/build_deps.json, docs/DEVELOPMENT.md).
import { rm } from 'node:fs/promises';
import { spawnSync } from 'node:child_process';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const crate = path.resolve(root, '../../crates/jayt-wasm');

const builds = [
  { out: path.join(root, 'wasm-pkg'), cargoArgs: [] },
  { out: path.join(root, 'wasm-pkg-web'), cargoArgs: ['--no-default-features'] },
];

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
}
