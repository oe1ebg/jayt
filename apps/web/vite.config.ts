import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig } from 'vite';
import { inlineSingleFile } from './vite/inline.ts';
import { stripWriteFromGlue } from './vite/stripWrite.ts';

// A static site: no server, relative URLs only (`base: './'`), one self-contained index.html (see vite/inline.ts for why).
// The output is deterministic: no timestamps, no source maps, content-hashed names, and everything is inlined.
export default defineConfig({
  base: './',
  plugins: [stripWriteFromGlue(), svelte(), inlineSingleFile()],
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
});
