import { defineConfig } from 'vite'
import { resolve } from 'node:path'

export default defineConfig({
  base: './',
  build: {
    outDir: 'dist',
    rollupOptions: { input: ['desktop', 'progress', 'confirmation', 'completion', 'settings'].map(page => resolve('frontend/' + page + '.html')) }
  }
})
