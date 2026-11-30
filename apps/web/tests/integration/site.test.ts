// Integration tier: build the site twice and check what comes out. The page is one self-contained index.html so that it
// works from file:// (no module script to fetch, the WebAssembly module inside it as a data: URL) and from any static
// server (GitHub Pages) alike. Two builds must be byte for byte the same.
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync } from 'node:fs';
import { createRequire } from 'node:module';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { afterAll, beforeAll, describe, expect, it } from 'vitest';

const here = path.dirname(fileURLToPath(import.meta.url));
const appDir = path.resolve(here, '../..');
const wasmFile = path.resolve(appDir, '../../packages/jayt-js/wasm-pkg-web/jayt_wasm_bg.wasm'); // the no-write module (ADR 0017)
const viteBin = path.join(path.dirname(createRequire(import.meta.url).resolve('vite/package.json')), 'bin/vite.js');

let work = '';
const outA = () => path.join(work, 'a');
const outB = () => path.join(work, 'b');

function build(outDir: string): void {
  const run = spawnSync(process.execPath, [viteBin, 'build', '--outDir', outDir, '--emptyOutDir'], { cwd: appDir, encoding: 'utf-8' });
  if (run.status !== 0) throw new Error(`vite build failed:\n${run.stdout}\n${run.stderr}`);
}

function listFiles(dir: string, base = dir): string[] {
  return readdirSync(dir, { withFileTypes: true })
    .flatMap((e) => (e.isDirectory() ? listFiles(path.join(dir, e.name), base) : [path.relative(base, path.join(dir, e.name))]))
    .sort();
}

const sha = (file: string) => createHash('sha256').update(readFileSync(file)).digest('hex');

/** The HTML outside inline scripts and styles: the tags a browser would fetch things for. */
function markup(html: string): string {
  return html.replace(/<script\b[^>]*>[\s\S]*?<\/script>/g, '<script/>').replace(/<style\b[^>]*>[\s\S]*?<\/style>/g, '<style/>');
}

function findBrowser(): string | null {
  const candidates = [
    process.env['JAYT_BROWSER'],
    '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
    '/usr/bin/google-chrome',
    '/usr/bin/google-chrome-stable',
    '/usr/bin/chromium',
    '/usr/bin/chromium-browser',
  ];
  return candidates.find((c): c is string => typeof c === 'string' && c !== '' && existsSync(c)) ?? null;
}

describe('the built site', () => {
  beforeAll(() => {
    work = mkdtempSync(path.join(os.tmpdir(), 'jayt-web-'));
    build(outA());
    build(outB());
  });
  afterAll(() => {
    if (work) rmSync(work, { recursive: true, force: true });
  });

  it('is reproducible: two builds give the same files with the same bytes', () => {
    const a = listFiles(outA());
    expect(a).toEqual(listFiles(outB()));
    expect(a.length).toBeGreaterThan(0);
    for (const f of a) expect(sha(path.join(outA(), f)), f).toBe(sha(path.join(outB(), f)));
  });

  it('is one index.html, with no other file to fetch', () => {
    expect(listFiles(outA())).toEqual(['index.html']);
  });

  it('references nothing by URL: no src or href but data: URLs and fragments, no absolute path', () => {
    const html = readFileSync(path.join(outA(), 'index.html'), 'utf-8');
    const tags = markup(html);
    const refs = [...tags.matchAll(/\b(?:src|href|action|poster|data)="([^"]*)"/g)].map((m) => m[1] ?? '');
    for (const ref of refs) expect(ref, ref).toMatch(/^(data:|#|$)/);
    expect(tags).not.toMatch(/https?:\/\//);
    expect(tags).not.toMatch(/\bcrossorigin\b/);
  });

  it('carries the WebAssembly module inside the page, byte for byte the no-write one of the jayt package', () => {
    const html = readFileSync(path.join(outA(), 'index.html'), 'utf-8');
    const found = [...html.matchAll(/data:application\/wasm;base64,([A-Za-z0-9+/=]+)/g)];
    expect(found).toHaveLength(1);
    const module = Buffer.from(found[0]?.[1] ?? '', 'base64');
    expect([...module.subarray(0, 4)]).toEqual([0x00, 0x61, 0x73, 0x6d]);
    expect(module.length).toBe(statSync(wasmFile).size);
    expect(createHash('sha256').update(module).digest('hex')).toBe(sha(wasmFile));
  });

  it('has one inline module script that no code can end early, and the app element', () => {
    const html = readFileSync(path.join(outA(), 'index.html'), 'utf-8');
    expect(html.match(/<script\b[^>]*type="module"[^>]*>/g)).toHaveLength(1);
    expect(html.match(/<\/script>/g)).toHaveLength(1);
    expect(html).toContain('<div id="app"></div>');
    expect(html).toContain('<title>jayt');
  });

  it('contains no reference to the test-only write host seam (ADR 0017)', () => {
    const html = readFileSync(path.join(outA(), 'index.html'), 'utf-8');
    // the seam's file, factory and marker text (packages/ui/tests/support/writeHost.ts), none of which a src/ file may name
    const seam = readFileSync(path.resolve(appDir, '../../packages/ui/tests/support/writeHost.ts'), 'utf-8');
    const marker = /WRITE_HOST_SEAM_MARKER\s*=\s*'([^']+)'/.exec(seam)?.[1];
    expect(marker).toBeTruthy();
    for (const needle of [marker ?? '', 'writeHost', 'createWriteHost', 'simulatedPlan', 'simulated-plan-1', 'simulated-backup', 'ScriptedOutcome']) {
      expect(html.includes(needle), needle).toBe(false);
    }
    // the web radio itself has no write member: the page's own radio object is built from webRadio.ts, which names none
    const webRadio = readFileSync(path.resolve(appDir, 'src/webRadio.ts'), 'utf-8');
    for (const member of ['planWrite', 'chooseBackupDir', 'downloadBackup', 'write(']) expect(webRadio.includes(member), member).toBe(false);
  });

  it('contains no write machine and no write harness: production web cannot write (ADR 0017 option A)', () => {
    const html = readFileSync(path.join(outA(), 'index.html'), 'utf-8');
    for (const needle of ['Ftx1Write', 'Ft3185Write', 'writeHarness', 'writeHost', 'jayt-test-only-write-seam']) {
      expect(html.includes(needle), needle).toBe(false);
    }
    // nothing the build starts from imports the harness or the host: the app sources and the build configuration
    const sources = (dir: string): string[] =>
      readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? sources(path.join(dir, e.name)) : [path.join(dir, e.name)]));
    const files = [
      ...sources(path.join(appDir, 'src')),
      ...sources(path.join(appDir, 'vite')),
      path.join(appDir, 'vite.config.ts'),
      path.join(appDir, 'index.html'),
    ];
    expect(files.length).toBeGreaterThan(0);
    for (const file of files) {
      const text = readFileSync(file, 'utf-8');
      for (const needle of ['writeHarness', 'writeHost']) expect(text.includes(needle), `${path.relative(appDir, file)} names ${needle}`).toBe(false);
    }
  });

  const browser = findBrowser();
  it.skipIf(browser === null)('opens from file:// in a headless browser and shows the start page', () => {
    const profile = mkdtempSync(path.join(work, 'profile-'));
    mkdirSync(profile, { recursive: true });
    const url = pathToFileURL(path.join(outA(), 'index.html')).href;
    const run = spawnSync(
      browser as string,
      [
        '--headless=new',
        '--disable-gpu',
        '--no-first-run',
        // Chrome's own sandbox cannot start as root (containers) or inside another sandbox: a radio-cps-factory gate
        // runs its checks under macOS sandbox-exec and says so with RCF_NESTED_SANDBOX=1
        ...(process.getuid?.() === 0 || process.env.RCF_NESTED_SANDBOX === '1' ? ['--no-sandbox'] : []),
        `--user-data-dir=${profile}`,
        '--virtual-time-budget=20000',
        '--dump-dom',
        url,
      ],
      { encoding: 'utf-8', maxBuffer: 64 * 1024 * 1024, timeout: 120_000 },
    );
    expect(run.status).toBe(0);
    // the dumped DOM contains the inline script too; look at the page the script built
    const page = markup(run.stdout);
    expect(page).toContain('Open a codeplug file');
    expect(page).not.toContain('class="banner error"');
  });
});
