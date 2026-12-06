// Test helper: run a Chromium-based browser headless, isolated from any browser the user has open, and say why when it fails.
import { spawnSync, type SpawnSyncReturns } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';

export const STDERR_LIMIT = 8000;

export interface BrowserResult {
  status: number | null;
  signal: NodeJS.Signals | null;
  stdout: string;
  stderr: string;
  error?: Error | undefined;
}

export type SpawnFn = (command: string, args: string[]) => BrowserResult | SpawnSyncReturns<string>;

/** True when Chrome's own sandbox cannot start: running as root (containers) or inside another sandbox (RCF_NESTED_SANDBOX=1). */
export function needsNoSandbox(): boolean {
  return process.getuid?.() === 0 || process.env['RCF_NESTED_SANDBOX'] === '1';
}

/** The argument list for one isolated launch that dumps the DOM of `url`. */
export function browserArgs(profileDir: string, url: string, noSandbox: boolean = needsNoSandbox()): string[] {
  return [
    '--headless=new',
    '--disable-gpu',
    '--no-first-run',
    '--no-default-browser-check',
    '--disable-extensions',
    '--disable-sync',
    '--disable-component-update',
    '--disable-background-networking',
    '--use-mock-keychain',
    '--password-store=basic',
    ...(noSandbox ? ['--no-sandbox'] : []),
    `--user-data-dir=${profileDir}`,
    '--virtual-time-budget=20000',
    '--dump-dom',
    url,
  ];
}

const realSpawn: SpawnFn = (command, args) =>
  spawnSync(command, args, { encoding: 'utf-8', maxBuffer: 64 * 1024 * 1024, timeout: 120_000 });

/** Run the browser with a fresh, empty profile directory that is removed afterwards, whatever happens. */
export function runHeadless(browser: string, url: string, spawn: SpawnFn = realSpawn, tmpRoot: string = os.tmpdir()): BrowserResult {
  const profile = mkdtempSync(path.join(tmpRoot, 'jayt-chrome-profile-'));
  try {
    const run = spawn(browser, browserArgs(profile, url));
    return {
      status: run.status ?? null,
      signal: run.signal ?? null,
      stdout: String(run.stdout ?? ''),
      stderr: String(run.stderr ?? ''),
      error: run.error,
    };
  } finally {
    rmSync(profile, { recursive: true, force: true });
  }
}

/** Why the browser did not exit cleanly: status, signal, spawn error and the end of stderr. Empty string on a clean exit. */
export function describeFailure(run: BrowserResult): string {
  if (run.status === 0 && !run.error) return '';
  const parts = [`browser exited with status ${run.status === null ? 'null' : run.status}`];
  if (run.signal) parts.push(`signal ${run.signal}`);
  if (run.error) parts.push(`spawn error: ${run.error.message}`);
  let stderr = run.stderr;
  if (stderr.length > STDERR_LIMIT) stderr = `[start of stderr cut, last ${STDERR_LIMIT} characters]\n${stderr.slice(-STDERR_LIMIT)}`;
  parts.push(`stderr:\n${stderr === '' ? '(empty)' : stderr}`);
  return parts.join('; ');
}
