import { defineConfig } from 'vite'

// Eigenständiges Skript für Betreiber-Webseiten: <script src=".../embed/nexoforge-embed.js">
export default defineConfig({
  publicDir: false,
  build: {
    outDir: 'dist/embed',
    emptyOutDir: false,
    target: 'es2020',
    sourcemap: false,
    lib: { entry: 'src/embed/index.ts', name: 'NexoForge', formats: ['iife'], fileName: () => 'nexoforge-embed.js' },
  },
})
