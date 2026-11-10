import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig } from 'vite';

// The front end of the Tauri window. Unlike the web viewer this is not one inlined file: the window serves `dist/` from its
// own origin (tauri://localhost), so the WebAssembly module stays a separate file and the Content-Security-Policy of
// tauri.conf.json needs no `data:` in `connect-src`. Deterministic output: no source maps, content-hashed names.
export default defineConfig({
  base: './',
  plugins: [svelte()],
  clearScreen: false,
  server: { port: 5174, strictPort: true, host: '127.0.0.1' },
  build: {
    target: 'es2022', // the jayt package awaits the WebAssembly module at the top level of a module
    outDir: 'dist',
    emptyOutDir: true,
    sourcemap: false,
    modulePreload: false,
    reportCompressedSize: false,
    assetsInlineLimit: 0,
  },
});
