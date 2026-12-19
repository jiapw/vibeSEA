import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'

// Tauri expects a fixed dev server port; `clearScreen: false` keeps Rust
// compiler output visible when running `tauri dev`.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 5173,
    strictPort: true,
    watch: { ignored: ['**/src-tauri/**'] }
  },
  build: {
    // Windows uses WebView2 (Chromium), macOS WKWebView, Linux WebKitGTK.
    target: ['es2021', 'chrome100', 'safari14'],
    outDir: 'dist',
    reportCompressedSize: false
  }
})
