// The podcasts' page (docs/riarscast-podcasts.md): `/podcasts/<station>`, those of a
// station, and `/podcasts/<station>/<podcast>`, one with its episodes. It wears the
// station's look, as the listeners' page does, and everything is written as text.
import "../../src/web/look/style.css";
import "./podcasts.css";
import { asStyle, dress, type Style } from "../../src/web/look/style";
import plain from "../templates/riars.json";
import { isRtl, preferredLanguage } from "../../src/i18n/languages";

interface Look { style: unknown; text: string; logo: number | null }
interface About { slug: string; title: string; description: string; author: string; explicit: boolean; cover: number | null }
interface Episode { file: string; title: string; description: string; published_at: number; duration_ms: number }
interface Station { name: string; look: Look; podcasts: (About & { episodes: number })[] }
interface Podcast { name: string; look: Look; podcast: About; episodes: Episode[] }

/** From the panel's own texts, put here by vite.config.ts. */
declare const __TEXTS__: Record<string, Record<string, string>>;

const PLAY = "M8 5v14l11-7z";
const PAUSE = "M6 5h4v14H6zM14 5h4v14h-4z";
const lang = preferredLanguage();
const texts = __TEXTS__[lang] ?? __TEXTS__.en;
const [, , slug, podcast] = location.pathname.split("/");
const here = `/podcasts/${slug}/${podcast}`;
const el = <T extends Element = HTMLElement>(id: string) => document.getElementById(id) as unknown as T;

const root = document.documentElement;
root.lang = lang;
root.dir = isRtl(lang) ? "rtl" : "ltr";
const wear = (style: unknown) => dress(root, asStyle(style) ?? (asStyle(plain) as Style));

function make<K extends keyof HTMLElementTagNameMap>(tag: K, name = "", text = ""): HTMLElementTagNameMap[K] {
  const made = document.createElement(tag);
  if (name) made.className = name;
  if (text) {
    made.textContent = text;
    made.dir = "auto";
  }
  return made;
}

/** A picture, or the first letter of `name` when there is none. */
function picture(box: HTMLElement, src: string | null, name: string): void {
  if (src === null) {
    box.textContent = [...name][0] ?? "";
    return;
  }
  const img = new Image();
  img.alt = "";
  img.decoding = "async";
  img.loading = "lazy";
  img.src = src;
  box.replaceChildren(img);
}

/** `text` with its web addresses as links. */
function linked(text: string): HTMLElement {
  const p = make("p", "text");
  p.dir = "auto";
  for (const [i, part] of text.split(/(https?:\/\/[^\s<>"]*[^\s<>".,;:!?)\]])/).entries()) {
    if (i % 2 === 0) p.append(part);
    else {
      const a = make("a");
      a.href = part;
      a.rel = "noopener nofollow ugc";
      a.textContent = part;
      p.append(a);
    }
  }
  return p;
}

const clock = (seconds: number): string => {
  const s = Math.max(0, Math.floor(seconds));
  const [h, m] = [Math.floor(s / 3600), Math.floor(s / 60) % 60];
  return `${h ? `${h}:${String(m).padStart(2, "0")}` : m}:${String(s % 60).padStart(2, "0")}`;
};
const date = new Intl.DateTimeFormat(lang, { dateStyle: "long" });

function head(name: string, by: string, text: string, src: string | null): void {
  el("name").textContent = name;
  el("by").textContent = by;
  el("by").hidden = by === "";
  el("text").replaceWith(Object.assign(linked(text), { id: "text", hidden: text.trim() === "" }));
  picture(el("cover"), src, name);
}

function link(id: string, href: string, text: string): void {
  const a = el<HTMLAnchorElement>(id);
  a.href = href;
  a.textContent = text;
  a.hidden = false;
}

function showStation({ name, look, podcasts }: Station): void {
  wear(look.style);
  document.title = `${texts.title} · ${name}`;
  head(name, podcasts.length ? texts.title : texts.missing, "", look.logo === null ? null : `/listen/${slug}/logo?v=${look.logo}`);
  link("station", `/listen/${slug}`, texts.listen);
  el("list").className = "podcasts";
  el("list").replaceChildren(...podcasts.map((about) => {
    const [item, a, cover, body] = [make("li"), make("a", "panel"), make("div", "cover"), make("div")];
    a.href = `/podcasts/${slug}/${about.slug}`;
    picture(cover, about.cover === null ? null : `${a.pathname}/cover?v=${about.cover}`, about.title);
    cover.ariaHidden = "true";
    body.append(make("strong", "", about.title), make("span", "soft", `${texts.episodes}: ${about.episodes}`));
    if (about.description.trim()) body.append(make("span", "short", about.description));
    a.append(cover, body);
    item.append(a);
    return item;
  }));
}

function showPodcast({ name, look, podcast: about, episodes }: Podcast): void {
  wear(look.style);
  document.title = `${about.title} · ${name}`;
  const cover = about.cover === null ? null : `${here}/cover?v=${about.cover}`;
  head(about.title, [about.author || name, about.explicit && texts.explicit].filter(Boolean).join(" · "), about.description, cover);
  link("all", `/podcasts/${slug}`, texts.all);
  link("station", `/listen/${slug}`, name);
  link("feed", `${here}/feed.xml`, texts.follow);
  el("follow").hidden = false;
  el("what").textContent = texts.episodes;
  el("what").hidden = false;
  const play = player(about, name, cover);
  el("list").replaceChildren(...episodes.map((episode) => {
    const [item, body] = [make("li", "panel"), make("div")];
    const button = make("button", "play");
    button.type = "button";
    button.append(icon());
    const when = make("time", "", date.format(episode.published_at * 1000));
    when.dateTime = new Date(episode.published_at * 1000).toISOString();
    const facts = make("p", "soft");
    facts.append(when, " · ", clock(episode.duration_ms / 1000));
    body.append(make("h3", "", episode.title), facts);
    if (episode.description.trim()) body.append(linked(episode.description));
    item.append(button, body);
    play(episode, item, button);
    return item;
  }));
}

function icon(): SVGSVGElement {
  return el("toggle").querySelector("svg")!.cloneNode(true) as SVGSVGElement;
}

/** The bar that plays the episodes. What it returns gives an episode its button. */
function player(about: About, station: string, cover: string | null) {
  const audio = new Audio();
  audio.preload = "none";
  const [bar, toggle, seek] = [el("bar"), el("toggle"), el<HTMLInputElement>("seek")];
  const buttons = new Map<Episode, [HTMLElement, HTMLElement]>();
  let now: Episode | null = null;
  let sliding = false;

  const face = (button: HTMLElement, playing: boolean, title = "") => {
    button.querySelector("path")!.setAttribute("d", playing ? PAUSE : PLAY);
    const label = playing ? texts.pause : texts.play;
    button.ariaLabel = title ? `${label}: ${title}` : label;
  };
  const draw = () => {
    const playing = !audio.paused;
    face(toggle, playing);
    for (const [episode, [item, button]] of buttons) {
      face(button, playing && episode === now, episode.title);
      item.toggleAttribute("data-now", episode === now);
    }
    if ("mediaSession" in navigator) navigator.mediaSession.playbackState = playing ? "playing" : "paused";
  };
  const length = () => (Number.isFinite(audio.duration) ? audio.duration : (now?.duration_ms ?? 0) / 1000);
  const place = (at: number) => {
    el("at").textContent = clock(at);
    el("end").textContent = clock(length());
    seek.max = String(Math.ceil(length()));
    if (!sliding) seek.value = String(at);
    seek.setAttribute("aria-valuetext", clock(at));
    // How much of the line is painted.
    seek.style.setProperty("--done", `${Math.min(100, (at / (length() || 1)) * 100)}%`);
  };
  const go = (at: number) => {
    audio.currentTime = Math.min(Math.max(0, at), length());
    place(audio.currentTime);
  };
  const start = () => {
    el("trouble").textContent = "";
    audio.play().catch((e: unknown) => {
      // Another episode was chosen, or it was stopped before it began.
      if ((e as DOMException).name !== "AbortError") el("trouble").textContent = texts.no_signal;
      draw();
    });
  };
  const change = (episode: Episode) => {
    if (episode === now) {
      if (audio.paused) start();
      else audio.pause();
      return;
    }
    now = episode;
    audio.src = `${here}/${episode.file}`;
    bar.hidden = false;
    root.classList.add("playing");
    el("playing").textContent = episode.title;
    bar.ariaLabel = seek.ariaLabel = episode.title;
    place(0);
    start();
    if ("mediaSession" in navigator) {
      navigator.mediaSession.metadata = new MediaMetadata({
        title: episode.title, artist: about.author || station, album: about.title,
        artwork: cover ? [{ src: cover, type: "image/jpeg" }] : [],
      });
    }
  };

  el("back").ariaLabel = texts.back;
  el("ahead").ariaLabel = texts.ahead;
  el("back").addEventListener("click", () => go(audio.currentTime - 15));
  el("ahead").addEventListener("click", () => go(audio.currentTime + 30));
  toggle.addEventListener("click", () => now && change(now));
  seek.addEventListener("keydown", (event) => {
    // The bar always goes from left to right.
    const step = { ArrowRight: 5, ArrowUp: 5, ArrowLeft: -5, ArrowDown: -5 }[event.key];
    if (!step) return;
    event.preventDefault();
    go(audio.currentTime + step);
  });
  seek.addEventListener("input", () => {
    sliding = true;
    place(Number(seek.value));
  });
  seek.addEventListener("change", () => {
    sliding = false;
    go(Number(seek.value));
  });
  for (const event of ["play", "pause", "ended"]) audio.addEventListener(event, draw);
  for (const event of ["timeupdate", "durationchange"]) audio.addEventListener(event, () => sliding || place(audio.currentTime));
  audio.addEventListener("error", () => {
    if (audio.error) el("trouble").textContent = texts.no_signal;
    draw();
  });
  if ("mediaSession" in navigator) {
    const { mediaSession } = navigator;
    mediaSession.setActionHandler("play", start);
    mediaSession.setActionHandler("pause", () => audio.pause());
    mediaSession.setActionHandler("seekbackward", () => go(audio.currentTime - 15));
    mediaSession.setActionHandler("seekforward", () => go(audio.currentTime + 30));
    mediaSession.setActionHandler("seekto", ({ seekTime }) => seekTime !== undefined && go(seekTime));
  }

  return (episode: Episode, item: HTMLElement, button: HTMLElement) => {
    buttons.set(episode, [item, button]);
    face(button, false, episode.title);
    button.addEventListener("click", () => change(episode));
  };
}

const copy = el("copy");
copy.textContent = texts.copy;
// Only over HTTPS.
copy.hidden = !navigator.clipboard;
copy.addEventListener("click", () => {
  navigator.clipboard.writeText(el<HTMLAnchorElement>("feed").href).then(() => {
    copy.textContent = texts.copied;
    setTimeout(() => { copy.textContent = texts.copy; }, 2000);
  }).catch(() => {});
});

async function read<T>(path: string): Promise<T | null> {
  const answer = await fetch(path);
  if (answer.ok) return (await answer.json()) as T;
  if (answer.status === 404) return null;
  throw new Error(String(answer.status));
}

async function load(): Promise<void> {
  wear(plain);
  try {
    const one = podcast ? await read<Podcast>(`/listen/${slug}/podcasts/${podcast}`) : null;
    if (one) showPodcast(one);
    else {
      const all = await read<Station>(`/listen/${slug}/podcasts`);
      if (all && !podcast) showStation(all);
      else {
        // The podcast is not there, but its station may be.
        if (all) wear(all.look.style);
        if (all?.podcasts.length) link("all", `/podcasts/${slug}`, texts.all);
        head(all?.name ?? texts.title, texts.missing, "", null);
        if (all) link("station", `/listen/${slug}`, texts.listen);
      }
    }
  } catch {
    head(texts.title, texts.no_signal, "", null);
  }
  el("page").hidden = false;
}
void load();
