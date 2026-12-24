// The listeners' page (docs/riarscast-listen.md): `/listen/<station>`, and the widgets for
// other websites, `/embed/<station>?view=card|bar|now|page`. It knows nothing of the panel.
import "../../src/web/look/style.css";
import "./player.css";
import { asStyle, dress, type Style } from "../../src/web/look/style";
import plain from "../templates/riars.json";
import { isRtl, preferredLanguage } from "../../src/i18n/languages";
import { askForSongs } from "./ask";
import { liveStream, type StreamState } from "../../src/web/stream";

interface Now {
  name: string;
  playing: boolean;
  requests: boolean;
  podcasts: boolean;
  artist: string;
  title: string;
  bitrates: { main: number; more: number[]; hls: boolean };
  look: { style: unknown; text: string; logo: number | null };
}

/** From the panel's own texts, put here by vite.config.ts. */
declare const __TEXTS__: Record<string, Record<string, string>>;

const PLAY = "M8 5v14l11-7z";
const STOP = "M6 6h12v12H6z";
const lang = preferredLanguage();
const texts = __TEXTS__[lang] ?? __TEXTS__.en;
const [, kind, slug] = location.pathname.split("/");
const options = new URLSearchParams(location.search);
const view = kind === "embed" ? options.get("view") ?? "card" : "page";
const el = <T extends Element = HTMLElement>(id: string) => document.getElementById(id) as unknown as T;

const root = document.documentElement;
root.lang = lang;
root.dir = isRtl(lang) ? "rtl" : "ltr";
root.classList.add(view === "card" || view === "page" ? view : "bar");
el("listen").hidden = view === "now";

// The bar has no room for it.
const showAsk = view === "page" || view === "card" ? askForSongs(slug, texts) : () => {};

const podcasts = el<HTMLAnchorElement>("podcasts");
podcasts.href = `/podcasts/${slug}`;
podcasts.textContent = texts.podcasts;
// The radio goes on meanwhile, and that page cannot be in a frame.
podcasts.target = "_blank";
podcasts.rel = "noopener";

let state: StreamState = "off";
let shownLogo: string | null = null;

function show(next: StreamState): void {
  state = next;
  root.classList.toggle("on", next === "on");
  const busy = state === "on" || state === "connecting";
  el("label").textContent = texts[({ off: "listen", connecting: "connecting", on: "stop_listening", failed: "no_signal" } as const)[state]];
  el("listen").title = el("label").textContent ?? "";
  el("icon").setAttribute("d", busy ? STOP : PLAY);
  if ("mediaSession" in navigator) navigator.mediaSession.playbackState = state === "on" ? "playing" : "none";
}

/** Widgets have no room for most layouts. */
function wear(style: Style): void {
  const blocks = view === "card" && (style.layout === "split" || style.layout === "band");
  dress(root, view === "page" || blocks ? style : { ...style, layout: "center" });
}
const usual = asStyle(plain) as Style;
wear(usual);

// The console shows here a style that is not saved yet. Nobody else can: it must come
// from this same address.
let tried = false;
window.addEventListener("message", (event) => {
  if (event.origin !== location.origin || event.source !== window.parent) return;
  const style = asStyle((event.data as { style?: unknown } | null)?.style);
  if (!style) return;
  tried = true;
  wear(style);
});

function draw(now: Now): void {
  if (!tried) wear(asStyle(now.look.style) ?? usual);
  el("name").textContent = now.name;
  el("text").textContent = now.look.text;
  el("text").hidden = now.look.text === "";
  const title = now.playing ? now.title : texts.nothing;
  // Written only when they change: a screen reader says them again each time.
  if (el("title").textContent !== title) el("title").textContent = title;
  if (el("artist").textContent !== now.artist) el("artist").textContent = now.artist;

  const song = [now.artist, now.title].filter(Boolean).join(" - ");
  document.title = song ? `${song} · ${now.name}` : now.name;

  const logo = now.look.logo === null ? "" : `/listen/${slug}/logo?v=${now.look.logo}`;
  if (logo !== shownLogo) {
    shownLogo = logo;
    if (logo) {
      const img = new Image();
      img.alt = "";
      img.src = logo;
      el("logo").replaceChildren(img);
    } else el("logo").textContent = [...now.name][0] ?? "";
  }
  if ("mediaSession" in navigator) {
    // What a phone shows on its lock screen.
    navigator.mediaSession.metadata = new MediaMetadata({
      title: now.title || now.name, artist: now.artist || now.name, album: now.name,
      artwork: logo ? [{ src: logo, type: "image/png" }] : [],
    });
  }
  drawQualities(now.bitrates);
  showAsk(now.requests);
  podcasts.hidden = !now.podcasts || (view !== "page" && view !== "card");
  el("player").hidden = false;
}

async function refresh(): Promise<void> {
  if (document.hidden && state === "off") return;
  try {
    const answer = await fetch(`/listen/${slug}/now`);
    if (answer.ok) draw((await answer.json()) as Now);
    else if (answer.status === 404) {
      el("name").textContent = texts.no_signal;
      el("listen").hidden = true;
      el("player").hidden = false;
    }
  } catch { /* asked again in a moment */ }
}

let stream = liveStream(`/${slug}.mp3`, show);

/** The qualities to choose from, when there are more than one and room for them. */
const quality = el<HTMLSelectElement>("quality");
let shownQualities = "";
/** Only where the browser plays it by itself. */
const playsHls = new Audio().canPlayType("application/vnd.apple.mpegurl") !== "";
function drawQualities({ main, more, hls }: Now["bitrates"]): void {
  const next = [main, ...more, hls].join();
  if (next === shownQualities) return;
  shownQualities = next;
  const chosen = quality.value;
  // The main one keeps its address whatever its bitrate.
  quality.replaceChildren(new Option(`${main} kbps`, ""), ...more.map((kbps) => new Option(`${kbps} kbps`, `.${kbps}`)));
  if (hls && playsHls) quality.add(new Option("HLS", "hls"));
  quality.value = chosen;
  if (quality.selectedIndex < 0) {
    quality.value = "";
    change();
  }
  quality.hidden = quality.length < 2 || (view !== "page" && view !== "card");
}
function change(): void {
  const listening = state === "on" || state === "connecting";
  stream.stop();
  stream = liveStream(quality.value === "hls" ? `/hls/${slug}/live.m3u8` : `/${slug}${quality.value}.mp3`, show);
  if (listening) stream.toggle();
}
quality.setAttribute("aria-label", texts.quality);
quality.addEventListener("change", change);
el("listen").addEventListener("click", () => stream.toggle());
if ("mediaSession" in navigator) {
  navigator.mediaSession.setActionHandler("play", () => { if (state === "off" || state === "failed") stream.toggle(); });
  navigator.mediaSession.setActionHandler("pause", () => stream.stop());
  navigator.mediaSession.setActionHandler("stop", () => stream.stop());
}
show("off");
if (kind === "listen" || (view !== "now" && options.get("autoplay") === "1")) {
  // It starts by itself; where the browser does not let it, with the first touch or key.
  stream.toggle();
  const start = (e: Event) => {
    document.removeEventListener("click", start);
    document.removeEventListener("keydown", start);
    if (state === "off" && !el("listen").contains(e.target as Node)) stream.toggle();
  };
  document.addEventListener("click", start);
  document.addEventListener("keydown", start);
}
void refresh();
setInterval(() => void refresh(), 5000);
document.addEventListener("visibilitychange", () => void refresh());
