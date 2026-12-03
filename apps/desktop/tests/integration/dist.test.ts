// Integration tier: build the front end and check the files the Tauri window will serve from its own origin. The
// Content-Security-Policy of tauri.conf.json allows scripts from 'self' (plus 'wasm-unsafe-eval' for the core), styles from
// 'self' and fetches from 'self' and the IPC: so the page must reference its script, style and WebAssembly module by
// relative URL, hold no inline script or style, and reach no remote address.
import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readdirSync, readFileSync, rmSync } from 'node:fs';
import { createRequire } from 'node:module';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

const appDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
const viteBin = path.join(path.dirname(createRequire(import.meta.url).resolve('vite/package.json')), 'bin/vite.js');

let out = '';
let html = '';
let files: string[] = [];

beforeAll(() => {
  out = mkdtempSync(path.join(os.tmpdir(), 'jayt-desktop-dist-'));
  const run = spawnSync(process.execPath, [viteBin, 'build', '--outDir', out, '--emptyOutDir'], { cwd: appDir, encoding: 'utf-8' });
  if (run.status !== 0) throw new Error(`vite build failed:\n${run.stdout}\n${run.stderr}`);
  html = readFileSync(path.join(out, 'index.html'), 'utf-8');
  files = readdirSync(path.join(out, 'assets'));
});

afterAll(() => {
  if (out) rmSync(out, { recursive: true, force: true });
});

describe('the built front end', () => {
  it('is an index.html with relative script and style, no inline code and no remote address', () => {
    expect(html).toMatch(/<script type="module"[^>]* src="\.\/assets\/index-[\w-]+\.js"><\/script>/);
    expect(html).toMatch(/<link rel="stylesheet"[^>]* href="\.\/assets\/index-[\w-]+\.css">/);
    expect(html).not.toMatch(/<script(?![^>]* src=)[^>]*>/);
    expect(html).not.toMatch(/<style/);
    expect(html).not.toMatch(/\son\w+=/);
    expect(html).not.toMatch(/https?:\/\//);
  });

  it('keeps the WebAssembly module as a file of its own, served from the same origin', () => {
    const wasm = files.filter((f) => f.endsWith('.wasm'));
    expect(wasm).toHaveLength(1);
    const js = files.filter((f) => f.endsWith('.js'));
    expect(js).toHaveLength(1);
    const code = readFileSync(path.join(out, 'assets', js[0] as string), 'utf-8');
    // the glue names the module by a relative URL: no data: URL carrying it, nothing remote
    expect(code).toContain(wasm[0]);
    expect(code).not.toMatch(/data:application\/wasm/);
    // (Svelte's own messages name https://svelte.dev/e/... and https://github.com/sveltejs/svelte in strings;
    // nothing is fetched from them)
    const stripped = code.replaceAll("https://svelte.dev/", "").replaceAll("https://github.com/sveltejs/svelte", "");
    expect(stripped).not.toMatch(/https?:\/\/(?!www\.w3\.org|localhost)[a-z]/i);
    // CSP 'unsafe-eval' is not granted: the bundle must not need eval or new Function
    expect(code).not.toMatch(/\beval\(/);
    expect(code).not.toMatch(/new Function\(/);
  });

  it('names the radio commands and the write commands, with a plan id and a confirmation as the write request', () => {
    const js = files.find((f) => f.endsWith('.js')) as string;
    const code = readFileSync(path.join(out, 'assets', js), 'utf-8');
    for (const c of ['list_ports', 'identify', 'open_file', 'save_file', 'choose_backup_dir', 'write_plan', 'write']) {
      expect(code).toMatch(new RegExp('[\'"`]' + c + '[\'"`]'));
    }
    // the write command takes a plan id and the typed text; the bundle names the keys of both requests
    expect(code).toContain('plan_id');
    expect(code).toContain('confirmation');
  });

  it('is the dist that tauri.conf.json points at', () => {
    const conf = JSON.parse(readFileSync(path.join(appDir, 'src-tauri/tauri.conf.json'), 'utf-8')) as {
      build: { frontendDist: string };
    };
    expect(path.resolve(appDir, 'src-tauri', conf.build.frontendDist)).toBe(path.join(appDir, 'dist'));
    expect(existsSync(path.join(appDir, 'index.html'))).toBe(true);
  });
});
