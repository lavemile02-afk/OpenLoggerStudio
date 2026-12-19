import { defineConfig } from 'vite'
import { svelte } from '@sveltejs/vite-plugin-svelte'
import solid from 'vite-plugin-solid'

// The mode selects which of the two mock-ups is built into dist/.
export default defineConfig(({ mode }) => ({
  root: mode,
  plugins: [mode === 'solid' ? solid() : svelte()],
  build: { outDir: '../dist', emptyOutDir: true },
}))
