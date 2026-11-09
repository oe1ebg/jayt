// Makes the build one self-contained HTML file. Why: a page opened from file:// cannot load a module script by URL in
// Chromium (the origin is opaque, module scripts need CORS), and cannot fetch() a sibling .wasm either. An inline module
// script needs no fetch, and the WebAssembly module is embedded in it as a data: URL (Vite inlines the asset that the
// wasm-bindgen glue names with `new URL('jayt_wasm_bg.wasm', import.meta.url)`; `build.assetsInlineLimit` allows it), which
// fetch() reads from any origin. The same file works from GitHub Pages or any static server.
import type { Plugin } from 'vite';

/** Replace the `<script type="module" src>` and `<link rel="stylesheet" href>` tags of `html` by the given file contents. */
export function inlineAssets(html: string, files: Map<string, string>): string {
  const take = (ref: string): string => {
    const name = ref.replace(/^\.\//, '').replace(/^\//, '');
    const content = files.get(name);
    if (content === undefined) throw new Error(`inline: the page references ${ref}, which the build did not produce`);
    return content;
  };
  let out = html.replace(/<script\b[^>]*\bsrc="([^"]+)"[^>]*><\/script>/g, (_all, ref: string) => {
    // a `</script` or `<!--` inside the code would end or confuse the inline script element
    const code = take(ref).replace(/<\/script/gi, '<\\/script').replace(/<!--/g, '<\\!--');
    return `<script type="module">${code}</script>`;
  });
  out = out.replace(/<link\b[^>]*\brel="stylesheet"[^>]*\bhref="([^"]+)"[^>]*>/g, (_all, ref: string) => `<style>${take(ref).replace(/<\/style/gi, '<\\/style')}</style>`);
  out = out.replace(/<link\b[^>]*\brel="modulepreload"[^>]*>/g, '');
  return out;
}

export function inlineSingleFile(): Plugin {
  return {
    name: 'jayt-inline-single-file',
    enforce: 'post',
    generateBundle(_options, bundle) {
      const html = bundle['index.html'];
      if (!html || html.type !== 'asset') return;
      const files = new Map<string, string>();
      for (const [name, item] of Object.entries(bundle)) {
        if (item.type === 'chunk') files.set(name, item.code);
        else if (name.endsWith('.css')) files.set(name, String(item.source));
      }
      html.source = inlineAssets(String(html.source), files);
      for (const name of files.keys()) delete bundle[name];
    },
  };
}
