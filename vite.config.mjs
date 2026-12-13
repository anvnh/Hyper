import { defineConfig } from 'vite'
import { resolve } from 'node:path'

export default defineConfig({
  base: './',
  build: {
    outDir: 'dist',
    rollupOptions: { input: [resolve('frontend/desktop.html'), resolve('frontend/progress.html'), resolve('frontend/confirmation.html')] }
  }
})
