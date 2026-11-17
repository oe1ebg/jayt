import { fileURLToPath } from 'node:url';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig } from 'vite';
import { inlineSingleFile } from './vite/inline.ts';

// The production page reads and never writes (ADR 0017, option A). `vite build` therefore takes the wasm glue of the `jayt`
// package from wasm-pkg-web/, which is the same crate built without its `write` feature (no Ftx1Write, no Ft3185Write); the
// module it loads sits next to that glue. Vitest does not apply the alias (command `serve`), so tests use the full package.
const noWriteGlue = fileURLToPath(new URL('../../packages/jayt-js/wasm-pkg-web/jayt_wasm.js', import.meta.url));

// A static site: no server, relative URLs only (`base: './'`), one self-contained index.html (see vite/inline.ts for why).
// The output is deterministic: no timestamps, no source maps, content-hashed names, and everything is inlined.
export default defineConfig(({ command }) => ({
  base: './',
  plugins: [svelte(), inlineSingleFile()],
  resolve: {
    alias: command === 'build' ? [{ find: /^\.\.\/wasm-pkg\/jayt_wasm\.js$/, replacement: noWriteGlue }] : [],
  },
  build: {
    target: 'es2022', // the jayt package awaits the WebAssembly module at the top level of a module
    outDir: 'dist',
    emptyOutDir: true,
    sourcemap: false,
    cssCodeSplit: false,
    modulePreload: false,
    reportCompressedSize: false,
    // inline every asset: the wasm module (about 10 MB) must travel inside the page for file://
    assetsInlineLimit: 64 * 1024 * 1024,
  },
}));
