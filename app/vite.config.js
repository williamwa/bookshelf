import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import { devCsp } from './vite-csp.js'

// foliate-js lives in public/ (git submodule) and is imported at runtime as
// native ES modules, untouched by the bundler.
export default defineConfig({
  plugins: [react(), devCsp()],
  clearScreen: false,
  server: { port: 5173, strictPort: true },
  build: { target: 'safari16', sourcemap: false },
})
