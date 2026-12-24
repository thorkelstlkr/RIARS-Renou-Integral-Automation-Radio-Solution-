import { defineConfig } from "vite";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

// What a DJ's browser runs off the page (docs/riarscast-4d.md): taking the sound out of the
// mixer (`dj-worklet.js`) and turning it into MP3 for the server (`dj-worker.js`).
const file = (name: string) => fileURLToPath(new URL(name, import.meta.url));
const wasm = createRequire(import.meta.url).resolve("wasm-media-encoders/wasm/mp3");

export default defineConfig({
  root: file("."),
  base: "/",
  define: { __MP3_WASM__: JSON.stringify(readFileSync(wasm).toString("base64")) },
  build: {
    outDir: "../dist",
    // After the panel's build, in the same folder.
    emptyOutDir: false,
    modulePreload: { polyfill: false },
    rollupOptions: {
      input: { "dj-worker": file("worker.ts"), "dj-worklet": file("worklet.ts") },
      output: { entryFileNames: "[name].js" },
    },
  },
});
