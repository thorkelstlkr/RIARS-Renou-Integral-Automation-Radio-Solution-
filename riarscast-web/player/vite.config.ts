import { defineConfig } from "vite";
import { readdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

// What listeners see, apart from the panel: their page, which goes in frames of other
// websites, and with `--mode podcasts` the podcasts' (each its own files). They hold none
// of the panel's code. Their few texts are the panel's.
const locales = fileURLToPath(new URL("../src/locales/", import.meta.url));
const KEYS = ["listen", "stop_listening", "connecting", "no_signal", "nothing"];
type Texts = Record<string, string>;
const some = (from: Texts, keys: string[]) => Object.fromEntries(keys.map((key) => [key, from[key]]));
const textsOf = (podcasts: boolean) => Object.fromEntries(readdirSync(locales).map((file) => {
  const { station, ask, streams, pod, secrets } = JSON.parse(readFileSync(locales + file, "utf8")) as Record<string, Texts>;
  return [file.replace(/\.json$/, ""), podcasts
    ? { ...some(pod, ["title", "episodes", "explicit", "follow", "missing", "all", "back", "ahead"]),
        ...some(station, ["listen", "play", "pause", "no_signal"]), ...some(secrets, ["copy", "copied"]) }
    : { ...some(station, KEYS), ...ask, quality: streams.quality, podcasts: pod.title }];
}));

// The looks to choose from (docs/riarscast-templates.md), as one file: RIARS's own first.
const folder = fileURLToPath(new URL("../templates/", import.meta.url));
const first = (file: string) => (file === "riars.json" ? "" : file);
const templates = readdirSync(folder).filter((file) => file.endsWith(".json"))
  .sort((a, b) => (first(a) < first(b) ? -1 : 1))
  .map((file) => JSON.parse(readFileSync(folder + file, "utf8")) as unknown);

export default defineConfig(({ mode }) => {
  const page = mode === "podcasts" ? "podcasts" : "player";
  return {
    plugins: page === "podcasts" ? [] : [{
      name: "templates",
      generateBundle() {
        this.emitFile({ type: "asset", fileName: "templates.json", source: JSON.stringify(templates) });
      },
    }],
    root: fileURLToPath(new URL(".", import.meta.url)),
    base: "/",
    define: { __TEXTS__: JSON.stringify(textsOf(page === "podcasts")) },
    build: {
      outDir: "../dist",
      // After the panel's build, in the same folder.
      emptyOutDir: false,
      assetsInlineLimit: 0,
      modulePreload: { polyfill: false },
      rollupOptions: {
        input: fileURLToPath(new URL(`${page}.html`, import.meta.url)),
        output: { entryFileNames: `${page}.js`, assetFileNames: `${page}[extname]` },
      },
    },
  };
});
