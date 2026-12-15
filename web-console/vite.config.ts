import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import { fileURLToPath } from "node:url";

const here = (path: string) => fileURLToPath(new URL(path, import.meta.url));

// The desktop interface (../src) with the Tauri modules replaced by ones that talk to
// the REST API. See docs/web-console.md.
export default defineConfig({
  root: here("."),
  publicDir: here("../public"),
  plugins: [react()],
  define: { "import.meta.env.VITE_RIARS_WEB": JSON.stringify("1") },
  resolve: {
    alias: {
      "@tauri-apps/api/core": here("shims/core.ts"),
      "@tauri-apps/api/event": here("shims/event.ts"),
      "@tauri-apps/api/app": here("shims/app.ts"),
      "@tauri-apps/api/webview": here("shims/webview.ts"),
      "@tauri-apps/api/window": here("shims/window.ts"),
      "@tauri-apps/plugin-dialog": here("shims/dialog.tsx"),
    },
  },
  // No inlined assets and no polyfill: the page's CSP allows only its own files.
  build: { outDir: "dist", emptyOutDir: true, assetsInlineLimit: 0, modulePreload: { polyfill: false } },
  server: {
    port: 1440,
    strictPort: true,
    fs: { allow: [here("..")] },
    proxy: {
      "/api": { target: "http://127.0.0.1:3100" },
      "/ws": { target: "ws://127.0.0.1:3100", ws: true },
    },
  },
});
