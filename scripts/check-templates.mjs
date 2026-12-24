// The looks in riarscast-web/templates/ (docs/riarscast-templates.md): every one complete,
// its colours complementary, and every text on it easy to read.
import { readdirSync, readFileSync } from "node:fs";
import { apart, asStyle, colours, contrast, matches, neutral, wheel } from "../src/web/look/style.ts";

const folder = new URL("../riarscast-web/templates/", import.meta.url);
const [names, looks, wrong] = [new Set(), new Set(), []];
const files = readdirSync(folder);
for (const file of files) {
  const say = (what) => wrong.push(`${file}: ${what}`);
  const template = JSON.parse(readFileSync(new URL(file, folder), "utf8"));
  const style = asStyle(template);
  if (!style) { say("a colour is not #rrggbb, or a choice is not in the lists of style.ts"); continue; }
  if (typeof template.name !== "string" || !template.name.trim() || template.name.length > 40) say("it needs a name of at most 40 characters");
  if (Object.keys(template).length !== Object.keys(style).length + 1) say("it has something no template has");
  if (names.has(template.name)) say("another has its name");
  names.add(template.name);
  if (looks.has(JSON.stringify(style))) say("another looks the same");
  looks.add(JSON.stringify(style));
  if (!matches(style)) {
    say(`its colours are not complementary: accent and second are ${Math.round(apart(style.accent, style.second))} degrees apart, not 180`
      + (neutral(style.ground) ? "" : `; the ground is at ${Math.round(wheel(style.ground))}, the accent at ${Math.round(wheel(style.accent))}`));
  }
  const c = colours(style);
  for (const [text, behind, least] of [
    ["text", "ground", 4.5], ["text", "panel", 4.5], ["text", "mark", 4.5],
    ["soft", "ground", 4.5], ["soft", "panel", 4.5], ["soft", "mark", 4.5],
    ["on-accent", "accent", 4.5], ["on-second", "second", 4.5], ["soft-second", "second", 4.5],
    ["accent", "ground", 3],
  ]) {
    const got = contrast(c[text], c[behind]);
    if (got < least) say(`${text} on ${behind} has a contrast of ${got.toFixed(1)}, less than ${least}`);
  }
}
if (wrong.length) {
  console.error(wrong.join("\n"));
  process.exit(1);
}
console.log(`${files.length} templates, all complementary and easy to read`);
