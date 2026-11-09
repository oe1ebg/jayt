import { describe, expect, it } from 'vitest';
import { inlineAssets } from '../../vite/inline.ts';

const page = (body: string) => `<!doctype html><html><head>${body}</head><body><div id="app"></div></body></html>`;

describe('inlineAssets', () => {
  it('replaces a module script by an inline module script', () => {
    const html = page('<script type="module" crossorigin src="./assets/index-abc.js"></script>');
    const out = inlineAssets(html, new Map([['assets/index-abc.js', 'console.log(1)']]));
    expect(out).toContain('<script type="module">console.log(1)</script>');
    expect(out).not.toContain('src=');
  });

  it('replaces a stylesheet link by a style element and drops modulepreload links', () => {
    const html = page('<link rel="modulepreload" href="./assets/x.js"><link rel="stylesheet" crossorigin href="./assets/index-1.css">');
    const out = inlineAssets(html, new Map([['assets/index-1.css', 'body{margin:0}']]));
    expect(out).toContain('<style>body{margin:0}</style>');
    expect(out).not.toContain('href=');
  });

  it('does not let the code end its own script element or open an HTML comment', () => {
    const html = page('<script type="module" src="./a.js"></script>');
    const out = inlineAssets(html, new Map([['a.js', 'const s = "</script><!-- $& $1";']]));
    expect(out.match(/<\/script>/g)?.length).toBe(1);
    expect(out).not.toContain('<!--');
    expect(out).toContain('$& $1'); // no replacement-pattern expansion
  });

  it('refuses a reference the build did not produce', () => {
    expect(() => inlineAssets(page('<script type="module" src="./missing.js"></script>'), new Map())).toThrow(/missing\.js/);
  });
});
