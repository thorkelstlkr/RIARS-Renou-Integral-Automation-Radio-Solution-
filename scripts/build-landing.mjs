// Builds the website's home page in other languages: website/<folder>/index.html, one short
// page per language, from one template and the texts in scripts/landing/<lang>.json.
// The Spanish (website/index.html) and English (website/en/) pages are written by hand and
// are richer; these pages give a station in another country the essentials in its own
// language and send it to the downloads and to the English manual.
//
//   node scripts/build-landing.mjs          write the pages, the hreflang lines and the sitemap
//   node scripts/build-landing.mjs --check  fail if anything written differs (CI)
//
// Every page lists every other one (hreflang and the language list at the bottom), and the
// script also keeps the hreflang block of the Spanish and English home pages and the
// languages block of website/sitemap.xml in step.

import { readFileSync, writeFileSync, readdirSync, mkdirSync, existsSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const SITE = join(ROOT, "website");
const TEXTS = join(ROOT, "scripts", "landing");
const BASE = "https://thorkelstlkr.github.io/RIARS-Renou-Integral-Automation-Radio-Solution-/";
const REPO = "https://github.com/thorkelstlkr/RIARS-Renou-Integral-Automation-Radio-Solution-";
const DL = `${REPO}/releases/latest/download/`;
const APK = `${REPO}/releases/download/android-v0.1.0/RIARS-DJ-android.apk`;
const VERSION = JSON.parse(readFileSync(join(ROOT, "package.json"), "utf8")).version;
const check = process.argv.includes("--check");

// The two hand-written pages, then the generated ones in the order of their files.
const HAND = [
  { hreflang: "es", url: BASE, name: "Español" },
  { hreflang: "en", url: `${BASE}en/`, name: "English" },
];

const esc = (s) => String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;").replace(/"/g, "&quot;");
// Texts may hold <strong> and <a href="..."> written by us; everything else is escaped.
const rich = (s) => esc(s)
  .replace(/&lt;(\/?)strong&gt;/g, "<$1strong>")
  .replace(/&lt;a href=&quot;([^&]+)&quot;&gt;/g, '<a href="$1">').replace(/&lt;\/a&gt;/g, "</a>");

const REQUIRED = [
  "lang", "hreflang", "folder", "name", "ogLocale", "title", "description", "skip", "navFeatures", "navDownload",
  "navManual", "h1", "lead", "btnDownload", "heroNote", "featH2", "featLead", "f1t", "f1p", "f2t", "f2p", "f3t", "f3p",
  "f4t", "f4p", "f5t", "f5p", "f6t", "f6p", "shotAlt", "shotCaption", "shotNote", "castH2", "castP", "castLink",
  "dlH2", "dlLead", "dlWin", "dlWinBtn", "dlMac", "dlMacBtn", "dlLinux", "dlServer", "dlPi", "dl64", "dl32",
  "dlAndroid", "dlAndroidBtn", "dlNote", "dlAll", "openH2", "o1t", "o1p", "o2t", "o2p", "o3t", "o3p", "helpH2",
  "helpP", "helpLink", "footer", "madeBy", "support", "langs",
];

const pages = readdirSync(TEXTS).filter((f) => f.endsWith(".json")).sort().map((f) => {
  const t = JSON.parse(readFileSync(join(TEXTS, f), "utf8"));
  const missing = REQUIRED.filter((k) => typeof t[k] !== "string" || !t[k].trim());
  if (missing.length) throw new Error(`${f}: missing ${missing.join(", ")}`);
  if (["en", "manual", "img"].includes(t.folder)) throw new Error(`${f}: folder ${t.folder} is taken`);
  return { ...t, url: `${BASE}${t.folder}/` };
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

function page(t) {
  const rtl = t.dir === "rtl";
  const feat = [1, 2, 3, 4, 5, 6].map((i) => `          <article class="card">
            <h3>${esc(t[`f${i}t`])}</h3>
            <p>${rich(t[`f${i}p`])}</p>
          </article>`).join("\n");
  const open = [1, 2, 3].map((i) => `          <article class="card">
            <h3>${esc(t[`o${i}t`])}</h3>
            <p>${rich(t[`o${i}p`])}</p>
          </article>`).join("\n");
  const ld = {
    "@context": "https://schema.org",
    "@type": "SoftwareApplication",
    name: "RIARS",
    alternateName: "Renou Integral Automation Radio Solution",
    description: t.description,
    url: t.url,
    inLanguage: t.hreflang,
    applicationCategory: "MultimediaApplication",
    applicationSubCategory: "Radio automation",
    operatingSystem: "Windows, macOS, Linux, Raspberry Pi OS, Android",
    offers: { "@type": "Offer", price: "0", priceCurrency: "EUR" },
    isAccessibleForFree: true,
    license: "https://opensource.org/licenses/MIT",
    softwareVersion: `${VERSION} beta`,
    downloadUrl: `${REPO}/releases/latest`,
    softwareHelp: `${BASE}en/manual/`,
    image: `${BASE}img/og-en.jpg`,
    screenshot: [`${BASE}img/screens/playlist-en-1600.jpg`],
    sameAs: [REPO],
  };
  return `<!doctype html>
<html lang="${t.lang}"${rtl ? ' dir="rtl"' : ""}>
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>${esc(t.title)}</title>
  <meta name="description" content="${esc(t.description)}">
  <meta name="theme-color" content="#131314">
  <meta property="og:type" content="website">
  <meta property="og:title" content="${esc(t.title)}">
  <meta property="og:description" content="${esc(t.description)}">
  <meta property="og:url" content="${t.url}">
  <meta property="og:site_name" content="RIARS">
  <meta property="og:locale" content="${t.ogLocale}">
  <meta property="og:image" content="${BASE}img/og-en.jpg">
  <meta property="og:image:width" content="1200">
  <meta property="og:image:height" content="630">
  <meta name="twitter:card" content="summary_large_image">
  <meta name="twitter:title" content="${esc(t.title)}">
  <meta name="twitter:description" content="${esc(t.description)}">
  <meta name="twitter:image" content="${BASE}img/og-en.jpg">
  <link rel="canonical" href="${t.url}">
${hreflangLines("  ")}
  <link rel="icon" type="image/png" href="../img/favicon.png">
  <link rel="apple-touch-icon" href="../img/apple-touch-icon.png">
  <link rel="stylesheet" href="../style.css">
  <script src="../script.js" defer></script>
  <script type="application/ld+json">
${JSON.stringify(ld, null, 2)}
  </script>
</head>
<body class="landing">
  <a class="skip" href="#main">${esc(t.skip)}</a>

  <header class="site-header">
    <div class="wrap">
      <a class="brand" href="#top"><img src="../img/logo-horizontal.png" alt="RIARS" width="143" height="34" loading="eager"></a>
      <nav class="site-nav" aria-label="RIARS">
        <a class="nav-link" href="#features">${esc(t.navFeatures)}</a>
        <a class="nav-link" href="#download">${esc(t.navDownload)}</a>
        <a class="nav-link manual-link" href="../en/manual/" hreflang="en">${esc(t.navManual)}</a>
        ${langMenu(t.url, t.hreflang.split("-")[0].toUpperCase(), t.langs)}
        <a class="btn btn-ghost" href="${REPO}" target="_blank" rel="noopener">GitHub</a>
      </nav>
    </div>
  </header>

  <main id="main">
    <section id="top" class="hero">
      <div class="wrap">
        <div class="hero-text">
          <h1>${esc(t.h1)}</h1>
          <p class="lead">${rich(t.lead)}</p>
          <div class="buttons">
            <a class="btn btn-primary" href="#download">${esc(t.btnDownload)}</a>
            <a class="btn btn-ghost" href="${REPO}" target="_blank" rel="noopener">GitHub</a>
          </div>
          <p class="note">${esc(t.heroNote.replace("{version}", VERSION))}</p>
        </div>
      </div>
    </section>

    <section id="features" class="alt">
      <div class="wrap">
        <h2>${esc(t.featH2)}</h2>
        <p class="lead">${rich(t.featLead)}</p>
        <div class="grid grid-3">
${feat}
        </div>
      </div>
    </section>

    <section id="screenshots">
      <div class="wrap">
        <figure class="shot wide">
          <a href="../img/screens/playlist-en-1600.jpg"><img src="../img/screens/playlist-en-1600.jpg" srcset="../img/screens/playlist-en-800.jpg 800w, ../img/screens/playlist-en-1600.jpg 1600w" sizes="(max-width: 759px) 100vw, 1080px" width="1600" height="900" alt="${esc(t.shotAlt)}" loading="lazy"></a>
          <figcaption>${rich(t.shotCaption)} <span>${esc(t.shotNote)}</span></figcaption>
        </figure>
      </div>
    </section>

    <section id="riarscast" class="alt">
      <div class="wrap">
        <h2>${esc(t.castH2)}</h2>
        <p class="lead">${rich(t.castP)}</p>
        <p><a href="../en/riarscast.html" hreflang="en">${esc(t.castLink)}</a></p>
      </div>
    </section>

    <section id="download">
      <div class="wrap">
        <h2>${esc(t.dlH2)}</h2>
        <p class="lead">${esc(t.dlLead.replace("{version}", VERSION))}</p>
        <div class="grid downloads">
          <article class="card dl">
            <h3>Windows</h3>
            <p>${esc(t.dlWin)}</p>
            <div class="dl-links"><a class="btn btn-primary" href="${DL}RIARS-windows-x64-setup.exe">${esc(t.dlWinBtn)}</a></div>
          </article>
          <article class="card dl">
            <h3>macOS</h3>
            <p>${esc(t.dlMac)}</p>
            <div class="dl-links"><a class="btn btn-primary" href="${DL}RIARS-macos-universal.dmg">${esc(t.dlMacBtn)}</a></div>
          </article>
          <article class="card dl">
            <h3>Linux</h3>
            <p>${esc(t.dlLinux)}</p>
            <div class="dl-links">
              <a class="btn btn-primary" href="${DL}RIARS-linux-x86_64.AppImage">AppImage</a>
              <a class="btn btn-ghost" href="${DL}RIARS-linux-amd64.deb">.deb</a>
              <a class="btn btn-ghost" href="${DL}riars-server-linux-x86_64.tar.gz">${esc(t.dlServer)}</a>
            </div>
          </article>
          <article class="card dl">
            <h3>Raspberry Pi</h3>
            <p>${esc(t.dlPi)}</p>
            <div class="dl-links">
              <a class="btn btn-primary" href="${DL}riars-server-linux-arm64.tar.gz">${esc(t.dl64)}</a>
              <a class="btn btn-ghost" href="${DL}riars-server-linux-armv7.tar.gz">${esc(t.dl32)}</a>
            </div>
          </article>
          <article class="card dl" id="dl-android">
            <h3>Android</h3>
            <p>${esc(t.dlAndroid)}</p>
            <div class="dl-links"><a class="btn btn-primary" href="${APK}">${esc(t.dlAndroidBtn)}</a></div>
          </article>
        </div>
        <p class="note dl-note">${esc(t.dlNote)} <a href="${REPO}/releases" target="_blank" rel="noopener">${esc(t.dlAll)}</a></p>
      </div>
    </section>

    <section id="open" class="alt">
      <div class="wrap">
        <h2>${esc(t.openH2)}</h2>
        <div class="grid grid-3">
${open}
        </div>
      </div>
    </section>

    <section id="help">
      <div class="wrap">
        <h2>${esc(t.helpH2)}</h2>
        <p class="lead">${rich(t.helpP)}</p>
        <p><a class="btn btn-ghost" href="${REPO}/issues/new?labels=translation&amp;title=${encodeURIComponent(`Translation (${t.name}): `)}" target="_blank" rel="noopener">${esc(t.helpLink)}</a></p>
      </div>
    </section>
  </main>

  <footer class="site-footer">
    <div class="wrap">
      <div>
        <img src="../img/logo-horizontal.png" alt="RIARS" width="117" height="28" loading="lazy">
        <p>${esc(t.footer)}</p>
        <p>© 2026 RIARS Contributors</p>
        <p>${esc(t.madeBy)} <a href="https://www.kikesilva.es" target="_blank" rel="noopener">Kike Silva</a> · <a href="https://www.paypal.me/kikesilva" target="_blank" rel="noopener">${esc(t.support)}</a></p>
      </div>
      <nav id="languages" class="lang-list" aria-label="${esc(t.langs)}">
          ${langList(t.url)}
      </nav>
    </div>
  </footer>
</body>
</html>
`;
}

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

for (const t of pages) put(join(SITE, t.folder, "index.html"), page(t));

// The hand-written home pages: their hreflang block, their language menu and their list of languages.
const BEGIN = "<!-- languages: written by scripts/build-landing.mjs -->";
const END = "<!-- /languages -->";
const MENU_BEGIN = "<!-- language menu: written by scripts/build-landing.mjs -->";
const MENU_END = "<!-- /language menu -->";
for (const [file, self, code, label] of [
  [join(SITE, "index.html"), BASE, "ES", "Idioma"],
  [join(SITE, "en", "index.html"), `${BASE}en/`, "EN", "Language"],
]) {
  let s = readFileSync(file, "utf8").replace(/\r\n/g, "\n");
  if (!s.includes(MENU_BEGIN)) throw new Error(`${file} has no ${MENU_BEGIN} block`);
  s = s.replace(new RegExp(`${MENU_BEGIN}[\\s\\S]*?${MENU_END}`), `${MENU_BEGIN}\n        ${langMenu(self, code, label)}\n        ${MENU_END}`);
  s = s.replace(/(  <link rel="alternate" hreflang="[^"]+" href="[^"]+">\n)+/, `${hreflangLines("  ")}\n`);
  const block = `${BEGIN}\n      <nav id="languages" class="lang-list" aria-label="Languages">\n          ${langList(self)}\n      </nav>\n      ${END}`;
  if (s.includes(BEGIN)) s = s.replace(new RegExp(`${BEGIN}[\\s\\S]*?${END}`), block);
  else throw new Error(`${file} has no ${BEGIN} block`);
  put(file, s);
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

if (check && changed.length) {
  console.error(`Out of date, run npm run landing:\n  ${changed.join("\n  ")}`);
  process.exit(1);
}
console.log(check ? "Language pages are up to date." : `${pages.length} language pages; updated ${changed.length} file(s).`);
