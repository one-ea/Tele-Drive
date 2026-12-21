import { defineConfig } from 'vite'

// Rust build artifacts sit inside the repository and are locked by cargo and
// the running desktop executable. Watching them crashes the dev server with
// EBUSY, so they stay outside the file watcher. Tauri expects a fixed port.
export default defineConfig({
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    watch: {
      ignored: ['**/target/**', '**/src-tauri/gen/**', '**/.local/**', '**/.tele-drive/**'],
    },
  },
  build: {
    target: 'chrome110',
    sourcemap: false,
  },
})
