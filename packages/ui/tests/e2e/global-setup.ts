import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

// Builds apps/web before the browsers start. A failed build fails the whole run; an old dist is never used.
export default function globalSetup(): void {
  const repoRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..', '..', '..', '..');
  const result = spawnSync('pnpm', ['-F', 'web', 'build'], {
    cwd: repoRoot,
    stdio: 'inherit',
    shell: process.platform === 'win32', // pnpm is pnpm.cmd on Windows
  });
  if (result.error) throw new Error(`e2e setup: could not run "pnpm -F web build": ${result.error.message}`);
  if (result.status !== 0) throw new Error(`e2e setup: "pnpm -F web build" failed (exit status ${String(result.status)})`);
  const index = resolve(repoRoot, 'apps', 'web', 'dist', 'index.html');
  if (!existsSync(index)) throw new Error('e2e setup: apps/web/dist/index.html is missing after the build');
}
