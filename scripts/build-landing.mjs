// Builds the website's home page in other languages: website/<folder>/index.html, one page per
// language, from the English home page (website/en/index.html) and the translations in
// scripts/landing/<lang>.json. The Spanish (website/index.html) and English pages are written
// by hand; every other language is the English page with its texts translated.
//
//   node scripts/build-landing.mjs                 write the pages, the hreflang lines and the sitemap
//   node scripts/build-landing.mjs --check         fail if anything written differs (CI)
//   node scripts/build-landing.mjs --units FILE    write the English texts to translate, as JSON
//
// How a translation is found: the script cuts the English page into texts (a heading, a
// paragraph with its links and bold words, a button, an alt text...) and looks each one up in
// the "strings" of the language file, keyed by the English text with its spaces collapsed.
// When the English page changes, the texts that changed have no translation any more and the
// script stops with the list, so no language is left behind; translations nobody uses any
// more are reported too. A translation must keep the HTML tags of its English text.
//
// Every page lists every other one (hreflang, the language menu at the top and the language
// list at the bottom), and the script also keeps those blocks of the Spanish and English home
// pages and the languages block of website/sitemap.xml in step.

import { readFileSync, writeFileSync, readdirSync, mkdirSync, existsSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const SITE = join(ROOT, "website");
const TEXTS = join(ROOT, "scripts", "landing");
const BASE = "https://thorkelstlkr.github.io/RIARS-Renou-Integral-Automation-Radio-Solution-/";
const REPO = "https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-";
const check = process.argv.includes("--check");
const unitsArg = process.argv.indexOf("--units");
const unitsFile = unitsArg > 0 ? process.argv[unitsArg + 1] : null;

// The two hand-written pages, then the generated ones in the order of their files.
const HAND = [
  { hreflang: "es", url: BASE, name: "Español" },
  { hreflang: "en", url: `${BASE}en/`, name: "English" },
];

const esc = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
// Help texts may hold <strong> and <a href="..."> written by us; everything else is escaped.
const rich = (s) => esc(s)
  .replace(/&lt;(\/?)strong&gt;/g, "<$1strong>")
  .replace(/&lt;a href=&quot;([^&]+)&quot;&gt;/g, '<a href="$1">').replace(/&lt;\/a&gt;/g, "</a>");

const META = ["lang", "hreflang", "folder", "name", "ogLocale", "langs", "helpH2", "helpP", "helpLink"];

const pages = readdirSync(TEXTS).filter((f) => f.endsWith(".json")).sort().map((f) => {
  const t = JSON.parse(readFileSync(join(TEXTS, f), "utf8"));
  const missing = META.filter((k) => typeof t[k] !== "string" || !t[k].trim());
  if (missing.length) throw new Error(`${f}: missing ${missing.join(", ")}`);
  if (["en", "manual", "img"].includes(t.folder)) throw new Error(`${f}: folder ${t.folder} is taken`);
  if (typeof t.strings !== "object" || !t.strings) throw new Error(`${f}: missing strings`);
  return { ...t, file: f, url: `${BASE}${t.folder}/` };
});
const ALL = [...HAND, ...pages];

const hreflangLines = (indent) => [
  ...ALL.map((p) => `${indent}<link rel="alternate" hreflang="${p.hreflang}" href="${p.url}">`),
  `${indent}<link rel="alternate" hreflang="x-default" href="${BASE}">`,
].join("\n");

// The language menu in the header: every page, this one marked, each name in its own language.
const langMenu = (self, code, label) => `<details class="lang-menu">
          <summary class="lang" aria-label="${esc(label)}">${esc(code)}</summary>
          <div class="lang-menu-list">
            ${ALL.map((p) => `<a href="${p.url}" hreflang="${p.hreflang}" lang="${p.hreflang}"${p.url === self ? ' aria-current="page"' : ""}>${esc(p.name)}</a>`).join("\n            ")}
          </div>
        </details>`;

const langList = (self) => ALL.filter((p) => p.url !== self)
  .map((p) => `<a href="${p.url}" hreflang="${p.hreflang}" lang="${p.hreflang}">${esc(p.name)}</a>`).join("\n          ");

const MENU_BEGIN = "<!-- language menu: written by scripts/build-landing.mjs -->";
const MENU_END = "<!-- /language menu -->";
const LIST_BEGIN = "<!-- languages: written by scripts/build-landing.mjs -->";
const LIST_END = "<!-- /languages -->";
const between = (s, b, e, inner, file) => {
  if (!s.includes(b)) throw new Error(`${file} has no ${b} block`);
  return s.replace(new RegExp(`${b}[\\s\\S]*?${e}`), () => `${b}\n${inner}\n${e}`);
};
const withMenus = (s, self, code, label, listLabel, file) => {
  s = between(s, MENU_BEGIN, `        ${MENU_END}`, `        ${langMenu(self, code, label)}`, file);
  return between(s, LIST_BEGIN, `      ${LIST_END}`,
    `      <nav id="languages" class="lang-list" aria-label="${esc(listLabel)}">\n          ${langList(self)}\n      </nav>`, file);
};

let changed = [];
function put(file, text) {
  const old = existsSync(file) ? readFileSync(file, "utf8").replace(/\r\n/g, "\n") : null;
  if (old === text) return;
  changed.push(file.slice(ROOT.length + 1));
  if (!check) {
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, text);
  }
}

// The hand-written home pages: their hreflang block, their language menu and their list of languages.
const hand = {};
for (const [file, self, code, label] of [
  [join(SITE, "index.html"), BASE, "ES", "Idioma"],
  [join(SITE, "en", "index.html"), `${BASE}en/`, "EN", "Language"],
]) {
  let s = readFileSync(file, "utf8").replace(/\r\n/g, "\n");
  s = s.replace(/(  <link rel="alternate" hreflang="[^"]+" href="[^"]+">\n)+/, `${hreflangLines("  ")}\n`);
  s = withMenus(s, self, code, label, "Languages", file);
  put(file, s);
  hand[code] = s;
}

// ---- Cutting the English page into texts ----

// Tags that can sit inside a sentence. Every other tag ends a text.
const INLINE = new Set(["a", "strong", "em", "b", "i", "code", "span", "br", "abbr", "kbd", "small"]);
const VOID = new Set(["br", "img", "meta", "link", "input", "hr", "source"]);
// Names and words that stay as they are in every language.
const KEEP = new Set(["RIARS", "RIARSCast", "AzuraCast", "Icecast", "GitHub", "MIT", "AGPL-3.0", "GPL-2.0", "Docker",
  "FM", "RDS", "Windows", "macOS", "Linux", "Raspberry Pi", "Android", "AppImage", ".deb", "64-bit", "32-bit", "MP3",
  "Claude", "Claude + RIARS", "Beta", "Kike Silva", "Español", "Download .exe", "Download .dmg"]);
// Attributes whose text is read by people.
const ATTRS = ["alt", "aria-label", "title", "placeholder"];
const HEAD_META = /^(description|og:title|og:description|og:image:alt|twitter:title|twitter:description)$/;

const norm = (s) => s.replace(/\s+/g, " ").trim();
const tagName = (tok) => (/^<\/?([a-zA-Z][a-zA-Z0-9]*)/.exec(tok) || [])[1]?.toLowerCase();
const isClose = (tok) => tok.startsWith("</");
const plain = (html) => html.replace(/<[^>]*>/g, "");
const tagsOf = (html) => (html.match(/<[^>]+>/g) || []).map((t) => t.replace(/\s+/g, " ")).sort().join("\n");
const keepUnit = (u) => KEEP.has(norm(plain(u))) || !/\p{L}/u.test(plain(u));

// Splits a run of inline tokens into the texts to translate. A run made only of elements and
// spaces (two buttons side by side, a row of chips) is split into its elements; otherwise the
// whole run, tags included, is one text. Returns [{ start, end, key }] over the token indexes.
function unitsOfRun(toks, from, to, out) {
  // Top-level children of the run.
  const kids = [];
  for (let i = from; i < to; i++) {
    const tok = toks[i];
    if (!tok.startsWith("<")) { kids.push({ text: true, i, j: i + 1, ws: !tok.trim() }); continue; }
    const name = tagName(tok);
    if (isClose(tok) || VOID.has(name) || tok.endsWith("/>")) { kids.push({ i, j: i + 1, empty: true }); continue; }
    let depth = 0, j = i;
    for (; j < to; j++) {
      const n = tagName(toks[j]);
      if (!toks[j].startsWith("<") || n !== name || VOID.has(n)) continue;
      depth += isClose(toks[j]) ? -1 : 1;
      if (depth === 0) break;
    }
    kids.push({ i, j: j + 1, el: true, open: tok });
    i = j;
  }
  const raw = toks.slice(from, to).join("");
  if (!plain(raw).trim()) return;
  if (kids.every((k) => (k.text && k.ws) || k.el || k.empty)) {
    for (const k of kids.filter((k) => k.el)) {
      if (/class="[^"]*\b(chip(?! more)|fn|dot)\b/.test(k.open) && !/\bmore\b/.test(k.open)) continue;
      unitsOfRun(toks, k.i + 1, k.j - 1, out);
    }
    return;
  }
  // Leading and trailing spaces stay outside the text.
  let a = from, b = to;
  while (a < b && !toks[a].startsWith("<") && !toks[a].trim()) a++;
  while (b > a && !toks[b - 1].startsWith("<") && !toks[b - 1].trim()) b--;
  const key = norm(toks.slice(a, b).join(""));
  if (/^\{/.test(plain(key).trim()) || keepUnit(key)) return;
  out.push({ start: a, end: b, key });
}

// Cuts a page: returns its tokens, the texts with where they are, and the attributes to translate.
function cut(html) {
  const toks = html.match(/<!--[\s\S]*?-->|<[^>]+>|[^<]+/g);
  const units = [];
  const attrs = []; // { i, name, value }
  let runFrom = -1, inHead = true;
  const flush = (to) => { if (runFrom >= 0) unitsOfRun(toks, runFrom, to, units); runFrom = -1; };
  for (let i = 0; i < toks.length; i++) {
    const tok = toks[i];
    const name = tok.startsWith("<!--") ? null : tok.startsWith("<") ? tagName(tok) : null;
    if (tok.startsWith("<!--")) { flush(i); continue; }
    if (name === "body") inHead = false;
    // Code, scripts and the generated language blocks are never translated.
    if (name === "pre" || name === "script" || name === "style" || (name === "details" && /lang-menu/.test(tok))
      || (name === "nav" && /id="languages"/.test(tok))) {
      flush(i);
      const end = name === "details" ? "</details>" : `</${name}>`;
      while (i < toks.length && !toks[i].toLowerCase().startsWith(end)) i++;
      continue;
    }
    if (name) {
      for (const a of ATTRS) {
        const m = new RegExp(`\\s${a}="([^"]*)"`).exec(tok);
        if (m && m[1].trim() && !keepUnit(m[1])) attrs.push({ i, name: a, value: m[1] });
      }
      if (name === "button") for (const a of ["data-label", "data-done"]) {
        const m = new RegExp(`\\s${a}="([^"]*)"`).exec(tok);
        if (m && m[1].trim()) attrs.push({ i, name: a, value: m[1] });
      }
      const meta = name === "meta" && /\s(?:name|property)="([^"]+)"/.exec(tok);
      if (meta && HEAD_META.test(meta[1])) attrs.push({ i, name: "content", value: /\scontent="([^"]*)"/.exec(tok)[1] });
    }
    if (inHead && name && name !== "title") { flush(i); continue; }
    if (name && !INLINE.has(name)) { flush(i); continue; }
    if (runFrom < 0) runFrom = i;
  }
  flush(toks.length);
  return { toks, units, attrs };
}

// Text inside the head: only the <title> counts; the rest of the head is not text.
function headSafe(units, toks) {
  let bodyAt = toks.findIndex((t) => /^<body\b/i.test(t));
  return units.filter((u) => u.start > bodyAt || /^<title\b/i.test(toks[u.start - 1] || ""));
}

const en = hand.EN;
const template = cut(en);
template.units = headSafe(template.units, template.toks);
const KEYS = [...new Set([...template.units.map((u) => u.key), ...template.attrs.map((a) => norm(a.value))])];

if (unitsFile) {
  mkdirSync(dirname(unitsFile), { recursive: true });
  writeFileSync(unitsFile, JSON.stringify(KEYS, null, 2) + "\n");
  console.log(`${KEYS.length} English texts written to ${unitsFile}`);
}

// ---- Writing a language ----

const problems = [];
function translate(t, key, where) {
  const v = t.strings[key];
  if (typeof v !== "string" || !v.trim()) { problems.push(`${t.file}: no translation for ${JSON.stringify(key)}`); return key; }
  if (tagsOf(v) !== tagsOf(key)) problems.push(`${t.file}: the tags differ from the English text in ${JSON.stringify(key)}`);
  if (where === "attr" && /[<"]/.test(v)) problems.push(`${t.file}: ${JSON.stringify(key)} goes in an attribute and cannot hold < or "`);
  return v;
}

function page(t) {
  const toks = [...template.toks];
  for (const a of template.attrs) {
    const v = translate(t, norm(a.value), "attr");
    toks[a.i] = toks[a.i].replace(`${a.name}="${a.value}"`, () => `${a.name}="${v}"`);
  }
  // Replace each text, from the end so the indexes stay right.
  for (const u of [...template.units].sort((x, y) => y.start - x.start)) {
    toks.splice(u.start, u.end - u.start, translate(t, u.key));
  }
  let s = toks.join("");
  const rtl = t.dir === "rtl";
  const desc = translate(t, norm(/<meta name="description" content="([^"]*)"/.exec(en)[1]), "attr");
  s = s.replace('<html lang="en">', `<html lang="${t.lang}"${rtl ? ' dir="rtl"' : ""}>`)
    .replace(`<meta property="og:url" content="${BASE}en/">`, `<meta property="og:url" content="${t.url}">`)
    .replace(`<link rel="canonical" href="${BASE}en/">`, `<link rel="canonical" href="${t.url}">`)
    .replace('<meta property="og:locale" content="en_GB">', `<meta property="og:locale" content="${t.ogLocale}">`)
    .replace('  <meta property="og:locale:alternate" content="es_ES">\n', "")
    .replace(/("description": )"[^"]*"/, (_, k) => `${k}${JSON.stringify(desc)}`)
    .replace(`"url": "${BASE}en/"`, `"url": "${t.url}"`)
    .replace('"inLanguage": "en"', `"inLanguage": "${t.hreflang}"`)
    // Links to pages that exist only in English (manual, RIARSCast, map...) point to them.
    .replace(/(\s(?:href|src))="(?!\.\.\/|#|https?:|mailto:)([^"]+)"/g, '$1="../en/$2"')
    // The footer's link to the Spanish page: the language list below has every language.
    .replace(/\n\s*<a href="\.\.\/" hreflang="es" lang="es">Español<\/a>/, "")
    .replace("  </main>", `    <section id="help" class="alt">
      <div class="wrap">
        <h2>${esc(t.helpH2)}</h2>
        <p class="lead">${rich(t.helpP)}</p>
        <p><a class="btn btn-ghost" href="${REPO}/issues/new?labels=translation&amp;title=${encodeURIComponent(`Translation (${t.name}): `)}" target="_blank" rel="noopener">${esc(t.helpLink)}</a></p>
      </div>
    </section>
  </main>`);
  // The language blocks were copied from the English page: write this page's own.
  return withMenus(s, t.url, t.hreflang.split("-")[0].toUpperCase(), t.langs, t.langs, t.file);
}

for (const t of pages) {
  const html = page(t);
  const unused = Object.keys(t.strings).filter((k) => !KEYS.includes(k));
  for (const k of unused) problems.push(`${t.file}: translation no longer used: ${JSON.stringify(k)}`);
  put(join(SITE, t.folder, "index.html"), html);
}

// The sitemap: one entry per generated page, between markers.
{
  const file = join(SITE, "sitemap.xml");
  let s = readFileSync(file, "utf8").replace(/\r\n/g, "\n");
  const B = "  <!-- languages: written by scripts/build-landing.mjs -->";
  const E = "  <!-- /languages -->";
  const entries = pages.map((t) => `  <url>\n    <loc>${t.url}</loc>\n    <changefreq>monthly</changefreq>\n    <priority>0.8</priority>\n  </url>`).join("\n");
  const block = `${B}\n${entries}\n${E}`;
  if (s.includes(B)) s = s.replace(new RegExp(`${B}[\\s\\S]*?${E}`), block);
  else s = s.replace("</urlset>", `${block}\n</urlset>`);
  put(file, s);
}

if (problems.length && !unitsFile) {
  const shown = problems.slice(0, 40);
  console.error(`The translations do not match the English page (website/en/index.html):\n  ${shown.join("\n  ")}`
    + (problems.length > shown.length ? `\n  ...and ${problems.length - shown.length} more` : "")
    + "\nUpdate scripts/landing/<lang>.json; node scripts/build-landing.mjs --units FILE lists the English texts.");
  process.exit(1);
}
if (check && changed.length) {
  console.error(`Out of date, run npm run landing:\n  ${changed.join("\n  ")}`);
  process.exit(1);
}
console.log(check ? "Language pages are up to date." : `${pages.length} language pages; updated ${changed.length} file(s).`);
