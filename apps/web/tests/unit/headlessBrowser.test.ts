import { existsSync, mkdtempSync, readdirSync, rmSync } from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { browserArgs, describeFailure, runHeadless, STDERR_LIMIT, type BrowserResult, type SpawnFn } from '../support/headlessBrowser.ts';

const result = (over: Partial<BrowserResult>): BrowserResult => ({ status: 0, signal: null, stdout: '', stderr: '', ...over });

afterEach(() => {
  vi.unstubAllEnvs();
});

describe('browserArgs', () => {
  it('isolates the browser and ends with the page URL', () => {
    const args = browserArgs('/p/dir', 'file:///x/index.html', false);
    for (const flag of [
      '--headless=new',
      '--no-first-run',
      '--no-default-browser-check',
      '--disable-extensions',
      '--disable-sync',
      '--disable-component-update',
      '--disable-background-networking',
      '--use-mock-keychain',
      '--password-store=basic',
      '--user-data-dir=/p/dir',
      '--virtual-time-budget=20000',
      '--dump-dom',
    ]) {
      expect(args, flag).toContain(flag);
    }
    expect(args).not.toContain('--no-sandbox');
    expect(args[args.length - 1]).toBe('file:///x/index.html');
  });

  it('adds --no-sandbox when asked, and by RCF_NESTED_SANDBOX=1', () => {
    expect(browserArgs('/p', 'u', true)).toContain('--no-sandbox');
    vi.stubEnv('RCF_NESTED_SANDBOX', '1');
    expect(browserArgs('/p', 'u')).toContain('--no-sandbox');
  });

  it('adds no --no-sandbox for a non-root process without the variable', () => {
    vi.stubEnv('RCF_NESTED_SANDBOX', '');
    const root = process.getuid?.() === 0;
    expect(browserArgs('/p', 'u').includes('--no-sandbox')).toBe(root);
  });
});

describe('runHeadless', () => {
  const root = os.tmpdir();
  const profileOf = (args: string[]) => (args.find((a) => a.startsWith('--user-data-dir=')) ?? '').slice('--user-data-dir='.length);

  it('uses a new, empty profile directory per launch and removes it afterwards', () => {
    const seen: string[] = [];
    const spawn: SpawnFn = (_cmd, args) => {
      const dir = profileOf(args);
      expect(existsSync(dir)).toBe(true);
      expect(readdirSync(dir)).toEqual([]);
      expect(path.dirname(dir)).toBe(root);
      seen.push(dir);
      return { status: 0, signal: null, stdout: '<html/>', stderr: '' };
    };
    const a = runHeadless('chrome', 'u', spawn);
    runHeadless('chrome', 'u', spawn);
    expect(a.stdout).toBe('<html/>');
    expect(seen).toHaveLength(2);
    expect(seen[0]).not.toBe(seen[1]);
    for (const dir of seen) expect(existsSync(dir)).toBe(false);
  });

  it('removes the profile after a non-zero exit', () => {
    let dir = '';
    const run = runHeadless('chrome', 'u', (_c, args) => {
      dir = profileOf(args);
      return { status: 2, signal: null, stdout: '', stderr: 'boom' };
    });
    expect(run.status).toBe(2);
    expect(run.stderr).toBe('boom');
    expect(existsSync(dir)).toBe(false);
  });

  it('removes the profile after a spawn error, and reports the error', () => {
    let dir = '';
    const run = runHeadless('/nonexistent/browser', 'u', (c, args) => {
      dir = profileOf(args);
      return { status: null, signal: null, stdout: '', stderr: '', error: new Error(`spawn ${c} ENOENT`) };
    });
    expect(run.status).toBeNull();
    expect(run.error?.message).toContain('ENOENT');
    expect(existsSync(dir)).toBe(false);
  });

  it('runs a real process with the real spawn and cleans up', () => {
    const own = mkdtempSync(path.join(root, 'jayt-headless-test-'));
    try {
      const run = runHeadless('/nonexistent/browser-for-test', 'u', undefined, own);
      expect(run.status).toBeNull();
      expect(run.error).toBeDefined();
      expect(readdirSync(own)).toEqual([]);
    } finally {
      rmSync(own, { recursive: true, force: true });
    }
  });
});

describe('describeFailure', () => {
  it('is empty for a clean exit', () => {
    expect(describeFailure(result({}))).toBe('');
  });

  it('names the status and the stderr text', () => {
    const text = describeFailure(result({ status: 2, stderr: 'FATAL: no display' }));
    expect(text).toContain('status 2');
    expect(text).toContain('FATAL: no display');
  });

  it('names the signal when there is no status', () => {
    const text = describeFailure(result({ status: null, signal: 'SIGTERM' }));
    expect(text).toContain('SIGTERM');
    expect(text).toContain('status null');
  });

  it('contains the spawn error message', () => {
    expect(describeFailure(result({ status: null, error: new Error('spawn x ENOENT') }))).toContain('spawn x ENOENT');
  });

  it('keeps the last 8000 characters of a long stderr and says the start was cut', () => {
    const stderr = 'Q' + 'X'.repeat(100) + 'b'.repeat(STDERR_LIMIT);
    const text = describeFailure(result({ status: 2, stderr }));
    expect(text).toContain('b'.repeat(STDERR_LIMIT));
    expect(text).toContain('cut');
    expect(text).not.toContain('Q');
    expect(text).not.toContain('X');
  });

  it('does not cut a stderr of exactly the limit', () => {
    const text = describeFailure(result({ status: 1, stderr: 'x'.repeat(STDERR_LIMIT) }));
    expect(text).not.toContain('cut');
  });
});
