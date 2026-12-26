// Draws the diagrams of "ways to broadcast" on the website: website/img/modes/<mode>-<lang>.svg.
// They are generated, not edited: change them here and run `npm run diagrams`.
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const OUT = join(dirname(fileURLToPath(import.meta.url)), "..", "website", "img", "modes");
const W = 480;
const H = 270;

// What each kind of line carries: the same colours in every diagram, named in the legend of the page.
const LINES = {
  fm: { color: "#ff5c74", dash: "2 8", width: 3 },
  net: { color: "#6cb0ff", dash: "2 8", width: 3 },
  live: { color: "#f2b84b", dash: "2 8", width: 3 },
  control: { color: "#8c8c92", dash: "5 6", width: 1.5 },
};

const F = `fill="#232326" stroke="#c9c9cf" stroke-width="1.6" stroke-linejoin="round" stroke-linecap="round"`;
const L = `fill="none" stroke="#c9c9cf" stroke-width="1.6" stroke-linejoin="round" stroke-linecap="round"`;
const D = `fill="none" stroke="#77777d" stroke-width="1.6" stroke-linecap="round"`;
const RED = "#ff5c74";

/** Devices, drawn around their centre in a box of about 64 × 56. */
const ICONS = {
  // The desktop app: a playlist with the song on air, and the meter.
  app: `<rect x="-29" y="-24" width="58" height="38" rx="3" ${F}/><path d="M-36 20h72l-5-6h-62z" ${F}/>
    <rect x="-24" y="-19" width="30" height="6" rx="1.5" fill="${RED}"/><path d="M-24-8h30M-24-2h24M-24 4h27" ${D}/>
    <path d="M13 8v-12M18 8v-20M23 8v-15" stroke="#5fbf80" stroke-width="3" fill="none"/>`,
  // A small computer board, next to the transmitter.
  board: `<rect x="-29" y="-19" width="58" height="38" rx="4" ${F}/><rect x="-9" y="-9" width="18" height="18" rx="2" ${L}/>
    <path d="M-5-9v-4M0-9v-4M5-9v-4M-5 9v4M0 9v4M5 9v4" ${D}/><path d="M19-12h14v9H19zM19 3h14v9H19z" ${F}/>
    <circle cx="-22" cy="-12" r="2.5" fill="#5fbf80"/><path d="M-24 12h8" ${D}/>`,
  server: `<rect x="-27" y="-26" width="54" height="15" rx="3" ${F}/><rect x="-27" y="-8" width="54" height="15" rx="3" ${F}/><rect x="-27" y="10" width="54" height="15" rx="3" ${F}/>
    <path d="M-6-18.500h26M-6-.500h26M-6 17.500h26" ${D}/><g fill="#5fbf80"><circle cx="-19" cy="-18.500" r="2.5"/><circle cx="-19" cy="-.5" r="2.5"/><circle cx="-19" cy="17.500" r="2.5"/></g>`,
  tower: `<path d="M0-16L-15 27M0-16L15 27M-5-2h10M-9 10H9M-13 22h26M-5-2L9 10M5-2L-9 10M-9 10l22 12M9 10l-22 12" ${L}/><circle cy="-19" r="3.5" fill="${RED}"/>
    <path d="M-9-28a13 13 0 0 0 0 18M9-28a13 13 0 0 1 0 18M-16-34a22 22 0 0 0 0 30M16-34a22 22 0 0 1 0 30" fill="none" stroke="${RED}" stroke-width="1.8" stroke-linecap="round"/>`,
  radio: `<path d="M-16-14L14-27" ${L}/><rect x="-29" y="-14" width="58" height="36" rx="5" ${F}/><circle cx="-13" cy="4" r="10" ${L}/><circle cx="-13" cy="4" r="3.5" ${D}/>
    <rect x="3" y="-7" width="20" height="9" rx="1.5" fill="${RED}" opacity=".85"/><circle cx="8" cy="12" r="3" ${L}/><circle cx="19" cy="12" r="3" ${L}/>`,
  phone: `<rect x="-16" y="-27" width="32" height="54" rx="5" ${F}/><path d="M-4 22h8" ${D}/><circle cy="-5" r="9" fill="#6cb0ff"/><path d="M-2.500-9.500v9l7-4.500z" fill="#131314"/><path d="M-9 11H9" ${D}/>`,
  browser: `<rect x="-30" y="-23" width="60" height="46" rx="4" ${F}/><path d="M-30-12h60" ${L}/><g fill="#77777d"><circle cx="-24" cy="-17.500" r="1.8"/><circle cx="-18" cy="-17.500" r="1.8"/></g>
    <path d="M-23 14v-7M-16 14v-13M-9 14V3" stroke="#6cb0ff" stroke-width="4" fill="none"/><path d="M0-4h22M0 4h22M0 12h14" ${D}/>`,
  mic: `<rect x="-9" y="-28" width="18" height="32" rx="9" ${F}/><path d="M-17-6a17 17 0 0 0 34 0M0 11v11M-10 24h20" ${L}/><path d="M-9-18h6M-9-11h6" ${D}/>`,
  // Icecast: the signal that goes out to many.
  cloud: `<path d="M-18 18a13 13 0 0 1-2-26 19 19 0 0 1 37-3 14.500 14.500 0 0 1 2 29z" ${F}/><circle cy="6" r="3" fill="#6cb0ff"/>
    <path d="M-6 0a9 9 0 0 0 0 12M6 0a9 9 0 0 1 0 12" fill="none" stroke="#6cb0ff" stroke-width="2" stroke-linecap="round"/>`,
  agent: `<path d="M-28-22h56a4 4 0 0 1 4 4v28a4 4 0 0 1-4 4H0l-13 12V14h-15a4 4 0 0 1-4-4v-28a4 4 0 0 1 4-4z" ${F}/><path d="M-21-10h42M-21-2h34M-21 6h22" ${D}/>`,
};

const esc = (text) => text.replaceAll("&", "&amp;").replaceAll("<", "&lt;");

/** A device with its name under it, and what it does under that. */
const node = (icon, x, y, name, sub = "") =>
  `<g transform="translate(${x} ${y})">${ICONS[icon]}</g><text x="${x}" y="${y + 44}" class="n">${esc(name)}</text>${sub && `<text x="${x}" y="${y + 60}" class="s">${esc(sub)}</text>`}`;

/** What travels along `d`; `label` at its place, over the background. */
const line = (kind, d, label, x, y) => {
  const { color, dash, width } = LINES[kind];
  return `<path d="${d}" fill="none" stroke="${color}" stroke-width="${width}" stroke-dasharray="${dash}" stroke-linecap="round" class="${kind === "control" ? "" : "flow"}"/>`
    + (label ? `<text x="${x}" y="${y}" class="l" fill="${color}">${esc(label)}</text>` : "");
};

/** A place that holds several devices. */
const zone = (x, y, w, h, name) =>
  `<rect x="${x}" y="${y}" width="${w}" height="${h}" rx="10" fill="#1a1a1c" stroke="#3a3a3f"/><text x="${x + 12}" y="${y + 20}" class="z">${esc(name)}</text>`;

const MODES = {
  fm: (t) => [
    line("fm", "M106 130H196", "MPX + RDS", 151, 116), line("fm", "M284 130H366", "FM", 325, 116),
    node("app", 62, 130, "RIARS", t("en el estudio", "in the studio")),
    node("tower", 240, 130, t("Transmisor", "Transmitter"), t("entrada MPX", "MPX input")),
    node("radio", 412, 130, t("Oyentes", "Listeners"), t("nombre y canción", "name and song")),
  ],
  both: (t) => [
    line("fm", "M100 112C140 112 150 66 206 66", "MPX + RDS", 132, 66), line("fm", "M284 66H366", "FM", 325, 54),
    line("net", "M100 136C140 136 150 196 202 196", "MP3", 128, 188), line("net", "M284 196H376", "HTTPS", 330, 184),
    node("app", 60, 122, "RIARS", t("un solo programa", "one programme")),
    node("tower", 244, 66, t("Transmisor", "Transmitter")), node("radio", 412, 66, t("Radio FM", "FM radio")),
    node("cloud", 244, 196, "Icecast"), node("phone", 412, 196, t("Móvil y web", "Phone and web")),
  ],
  remote: (t) => [
    zone(206, 12, 262, 160, t("Junto al transmisor", "Next to the transmitter")),
    line("live", "M96 72H222", t("directo", "live"), 152, 60), line("control", "M100 206C170 206 190 140 226 110", t("gestión", "control"), 176, 204),
    line("fm", "M304 88H376", "MPX", 340, 76), line("fm", "M413 170C413 190 400 200 372 210", "", 0, 0),
    node("mic", 58, 66, t("Locutor en casa", "Presenter at home")), node("browser", 60, 200, t("Consola web", "Web console")),
    node("board", 262, 88, "RIARS Server", t("sin pantalla", "no screen")), node("tower", 412, 88, t("Transmisor", "Transmitter")),
    node("radio", 330, 212, t("Oyentes", "Listeners")),
  ],
  online: (t) => [
    line("net", "M106 88H196", "MP3", 151, 76), line("net", "M284 88H376", "HTTPS", 330, 76),
    line("control", "M62 160V196H196", t("gestión", "control"), 130, 188),
    node("server", 62, 88, "RIARS Server", t("sin tarjeta de sonido", "no sound card")), node("cloud", 240, 88, "Icecast"),
    node("phone", 412, 88, t("Oyentes", "Listeners")), node("browser", 240, 200, t("Consola web", "Web console")),
  ],
  cast: (t) => [
    zone(154, 12, 180, 246, t("Tu servidor, con Docker", "Your server, with Docker")),
    line("control", "M98 66H162", t("gestión", "control"), 124, 54), line("live", "M88 200H150", t("directo", "live"), 120, 188),
    line("net", "M328 66H388", "HTTPS", 360, 54), line("net", "M338 200H376", "HTTPS", 358, 188),
    ...[["Radio Norte", 44], [t("Onda Clásica", "Classic Wave"), 98], ["La Nit", 152]].map(([name, y]) =>
      `<rect x="166" y="${y}" width="156" height="44" rx="6" ${F}/><circle cx="182" cy="${y + 22}" r="4" fill="${RED}"/><text x="194" y="${y + 27}" class="c">${name}</text><path d="M291 ${y + 29}v-9M298 ${y + 29}v-15M305 ${y + 29}v-12M312 ${y + 29}v-6" stroke="#6cb0ff" stroke-width="3"/>`),
    `<text x="244" y="222" class="s">${esc(t("Icecast y HTTPS incluidos", "Icecast and HTTPS included"))}</text>`,
    node("browser", 60, 66, t("Equipos", "Teams"), t("cada cual, lo suyo", "each with its own")), node("mic", 56, 196, t("DJ remotos", "Remote DJs")),
    node("phone", 416, 66, t("Oyentes", "Listeners")), node("browser", 416, 196, t("Tu web", "Your website"), "widgets"),
  ],
  network: (t) => [
    line("net", "M104 122H176", "MP3", 140, 108),
    line("net", "M248 108C280 92 270 50 302 50", "", 0, 0), line("net", "M252 122H302", "", 0, 0), line("net", "M248 136C280 152 270 206 302 206", "", 0, 0),
    node("app", 60, 120, t("Emisora central", "Main station")), node("cloud", 214, 120, "Icecast"),
    ...[42, 124, 206].map((y, i) => `<g transform="translate(340 ${y}) scale(.8)">${ICONS.board}</g><path d="M372 ${y}H406" stroke="${RED}" stroke-width="3" stroke-dasharray="2 8" stroke-linecap="round" class="flow"/><g transform="translate(436 ${y + 2}) scale(.8)">${ICONS.tower}</g><text x="340" y="${y + 32}" class="s">${esc(t("Emisor", "Site"))} ${i + 1}</text>`),
  ],
  dj: (t) => [
    ...[[42, "RIARS Server"], [104, "RIARSCast"], [166, "AzuraCast"], [228, "Icecast"]].map(([y, name]) =>
      line("live", `M196 134C246 134 246 ${y} 296 ${y}`) + `<rect x="304" y="${y - 22}" width="164" height="44" rx="6" ${F}/><circle cx="324" cy="${y}" r="4" fill="${RED}"/><text x="340" y="${y + 5}" class="c">${name}</text>`),
    // The desktop DJ version and the Android app both go on air in any of them.
    line("live", "M112 70C160 70 150 134 196 134"), line("live", "M112 198C160 198 150 134 196 134"),
    node("app", 64, 72, t("Versión DJ", "DJ version"), t("su música y su micro", "their music and mic")),
    node("phone", 64, 196, t("App de Android", "Android app"), t("micro y 12 botones", "mic and 12 buttons")),
  ],
  agent: (t) => [
    line("control", "M110 122H186", "MCP", 148, 110), line("fm", "M284 108C320 96 330 62 372 62", "FM", 306, 78), line("net", "M284 138C320 150 330 200 376 200", "Icecast", 350, 160),
    node("agent", 62, 120, t("Claude u otro", "Claude or other"), t("«pon la noche»", "“play the night”")), node("app", 236, 120, "RIARS", t("app o servidor", "app or server")),
    node("radio", 416, 62, t("Radio FM", "FM radio")), node("phone", 416, 196, t("Internet", "Internet")),
  ],
};

// The map of the family (website/mapa.html): RIARS and its three pieces on the left, RIARSCast on the right.
const FAMILY = {
  w: 960,
  h: 500,
  draw: (t) => [
    zone(12, 12, 616, 476, "RIARS"),
    zone(648, 12, 300, 476, t("RIARSCast · tu servidor con Docker", "RIARSCast · your server, with Docker")),
    // Both RIARS pieces broadcast by FM and to Icecast.
    line("fm", "M134 92H252", "MPX + RDS", 192, 80), line("fm", "M134 262C200 262 196 112 254 104", "", 0, 0),
    line("net", "M134 108C200 108 196 262 252 266", "", 0, 0), line("net", "M134 278H252", "MP3", 192, 300),
    line("fm", "M346 92H446", "FM", 396, 80), line("net", "M346 278H456", "HTTPS", 400, 266),
    // The DJ goes on air in a RIARS Server, or in a station of RIARSCast.
    line("live", "M90 376V330", "", 0, 0), line("live", "M146 430H200", "", 0, 0),
    line("live", "M282 430H660C690 430 700 400 700 236", t("directo", "live"), 470, 418),
    node("app", 90, 92, t("App de estudio", "Studio app"), "Windows, macOS, Linux"),
    node("board", 90, 270, "RIARS Server", t("Linux y Raspberry Pi", "Linux and Raspberry Pi")),
    `<g transform="translate(46 424) scale(.8)">${ICONS.mic}</g>`, node("app", 104, 420, t("Versión DJ", "DJ version"), t("desde casa", "from home")),
    node("phone", 240, 424, t("App de Android", "Android app"), t("desde la calle", "from the street")),
    node("tower", 300, 92, t("Transmisor", "Transmitter")), node("radio", 496, 92, t("Radio FM", "FM radio")),
    node("cloud", 300, 274, "Icecast"), node("phone", 500, 278, t("Móvil y web", "Phone and web")),
    ...[["Radio Norte", 64], [t("Onda Clásica", "Classic Wave"), 124], ["La Nit", 184]].map(([name, y]) =>
      `<rect x="668" y="${y}" width="164" height="44" rx="6" ${F}/><circle cx="684" cy="${y + 22}" r="4" fill="${RED}"/><text x="696" y="${y + 27}" class="c">${name}</text><path d="M797 ${y + 29}v-9M804 ${y + 29}v-15M811 ${y + 29}v-12M818 ${y + 29}v-6" stroke="#6cb0ff" stroke-width="3"/>`),
    line("net", "M832 146H866", "", 0, 0),
    node("phone", 900, 146, t("Oyentes", "Listeners"), t("y su página", "and their page")),
    line("control", "M830 300V236", t("gestión", "control"), 862, 274),
    node("browser", 830, 340, t("Panel web", "Web panel"), t("equipos y permisos", "teams and permissions")),
    `<text x="798" y="470" class="s">${esc(t("Icecast, HTTPS, pódcast y peticiones", "Icecast, HTTPS, podcasts and requests"))}</text>`,
  ],
};

const STYLE = `text{font-family:system-ui,-apple-system,"Segoe UI",Roboto,Arial,sans-serif;text-anchor:middle;fill:#ececee}
.n{font-size:14px;font-weight:600}.s{font-size:12.500px;fill:#a9a9b0}.l{font-size:12.500px;font-weight:600}.z{font-size:12.500px;fill:#a9a9b0;text-anchor:start}.c{font-size:14px;font-weight:600;text-anchor:start}
.flow{animation:f 1.2s linear infinite}@keyframes f{to{stroke-dashoffset:-20}}@media (prefers-reduced-motion:reduce){.flow{animation:none}}`
  + Object.values(LINES).map(({ color }) => `.l[fill="${color}"]{fill:${color}}`).join("");

mkdirSync(OUT, { recursive: true });
for (const [mode, draw] of Object.entries(MODES)) {
  for (const lang of ["es", "en"]) {
    const body = draw((es, en) => (lang === "es" ? es : en)).join("\n");
    writeFileSync(join(OUT, `${mode}-${lang}.svg`), `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${W} ${H}" width="${W}" height="${H}"><style>${STYLE}</style>\n${body}\n</svg>\n`);
  }
}
const MAP_OUT = join(OUT, "..", "map");
mkdirSync(MAP_OUT, { recursive: true });
for (const lang of ["es", "en"]) {
  const body = FAMILY.draw((es, en) => (lang === "es" ? es : en)).join("\n");
  writeFileSync(join(MAP_OUT, `family-${lang}.svg`), `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${FAMILY.w} ${FAMILY.h}" width="${FAMILY.w}" height="${FAMILY.h}"><style>${STYLE}</style>\n${body}\n</svg>\n`);
}
console.log(`${Object.keys(MODES).length} diagrams and the family map in 2 languages`);
