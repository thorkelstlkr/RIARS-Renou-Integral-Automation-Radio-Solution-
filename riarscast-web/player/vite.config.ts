import { defineConfig } from "vite";
import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

// The listeners' page, apart from the panel: it goes in frames of other websites, so it
// holds none of the panel's code. Its few texts are the panel's.
const locales = fileURLToPath(new URL("../src/locales/", import.meta.url));
const KEYS = ["listen", "stop_listening", "connecting", "no_signal", "nothing"];
const texts = Object.fromEntries(readdirSync(locales).map((file) => {
  const { station, ask, streams } = JSON.parse(readFileSync(locales + file, "utf8")) as Record<string, Record<string, string>>;
  return [file.replace(/\.json$/, ""), { ...Object.fromEntries(KEYS.map((key) => [key, station[key]])), ...ask, quality: streams.quality }];
}));

export default defineConfig({
  root: fileURLToPath(new URL(".", import.meta.url)),
  base: "/",
  define: { __TEXTS__: JSON.stringify(texts) },
  build: {
    outDir: "../dist",
    // After the panel's build, in the same folder.
    emptyOutDir: false,
    assetsInlineLimit: 0,
    modulePreload: { polyfill: false },
    rollupOptions: {
      input: fileURLToPath(new URL("player.html", import.meta.url)),
      output: { entryFileNames: "player.js", assetFileNames: "player[extname]" },
    },
  },
});
