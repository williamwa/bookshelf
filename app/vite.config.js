import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

// foliate-js lives in public/ (git submodule) and is imported at runtime as
// native ES modules, untouched by the bundler.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: { port: 5173, strictPort: true },
  build: { target: 'safari16', sourcemap: false },
})
