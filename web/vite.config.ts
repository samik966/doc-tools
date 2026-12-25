/// <reference types="vitest/config" />
import react from '@vitejs/plugin-react';
import { defineConfig, type Plugin } from 'vite';
import { cjkFonts } from './vite/cjk-fonts.ts';
import { offline } from './vite/offline.ts';

// Strict Content-Security-Policy for production builds: no remote anything,
// so file contents can't be sent anywhere even by injected code.
// (Dev server needs inline scripts for hot reload, so it's build-only.)
const csp: Plugin = {
  name: 'csp',
  apply: 'build',
  transformIndexHtml: () => [
    {
      tag: 'meta',
      attrs: {
        'http-equiv': 'Content-Security-Policy',
        content: [
          "default-src 'self'",
          "script-src 'self' 'wasm-unsafe-eval'",
          "worker-src 'self' blob:",
          "style-src 'self'",
          "img-src 'self' blob: data:",
          "connect-src 'self'",
          "object-src 'none'",
          "base-uri 'self'",
          "form-action 'none'",
        ].join('; '),
      },
      injectTo: 'head-prepend',
    },
  ],
};

export default defineConfig({
  base: '/doc-tools/',
  plugins: [react(), csp, cjkFonts(), offline()],
  // '/src' is resolved from the project root (no Node path APIs needed).
  resolve: { alias: { '@': '/src' } },
  worker: { format: 'es' },
  build: { target: 'es2022', manifest: true },
  test: { include: ['src/**/*.test.ts'] },
});
