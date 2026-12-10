#!/usr/bin/env node
// Checks the translations against English, for every folder of interface texts:
// one file per language of src/i18n/languages.ts, valid JSON without repeated keys,
// no key English lacks (plural forms aside), the same {{placeholders}}, and text where
// English has text. Missing keys are allowed (they show in English) and only counted.
// Plural keys must have every form the language uses (Intl.PluralRules).
//   node scripts/check-locales.mjs [--missing] [--only=ru,uk]   (--missing lists them)

import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";

const FOLDERS = ["src/i18n/locales", "riarscast-web/src/locales", "crates/riars-core/locales", "crates/riars-api/src/panel-locales"];
const PLURALS = ["zero", "one", "two", "few", "many", "other"];
const listMissing = process.argv.includes("--missing");
const onlyArg = process.argv.find((a) => a.startsWith("--only="));
const only = onlyArg ? onlyArg.slice("--only=".length).split(",") : null;

const codes = [...readFileSync("src/i18n/languages.ts", "utf8").matchAll(/code: "([^"]+)"/g)].map((m) => m[1]);
let errors = 0;
const fail = (message) => {
  errors += 1;
  console.error(`error: ${message}`);
};

// JSON.parse keeps the last of two equal keys without a word: find them first.
function repeatedKeys(text) {
  const found = [];
  const stack = [];
  let i = 0;
  const skipString = () => {
    let out = "";
    i += 1;
    while (text[i] !== '"') {
      if (text[i] === "\\") {
        out += text[i] + text[i + 1];
        i += 2;
      } else {
        out += text[i];
        i += 1;
      }
    }
    i += 1;
    return out;
  };
  while (i < text.length) {
    const c = text[i];
    if (c === "{") {
      stack.push({ keys: new Set(), expectKey: true });
      i += 1;
    } else if (c === "[") {
      stack.push(null);
      i += 1;
    } else if (c === "}" || c === "]") {
      stack.pop();
      i += 1;
    } else if (c === ",") {
      const top = stack[stack.length - 1];
      if (top) top.expectKey = true;
      i += 1;
    } else if (c === '"') {
      const top = stack[stack.length - 1];
      const value = skipString();
      if (top && top.expectKey) {
        if (top.keys.has(value)) found.push(value);
        top.keys.add(value);
        top.expectKey = false;
      }
    } else {
      i += 1;
    }
  }
  return found;
}

function flatten(value, prefix = "", out = new Map()) {
  for (const [key, v] of Object.entries(value)) {
    const path = prefix ? `${prefix}.${key}` : key;
    if (v && typeof v === "object" && !Array.isArray(v)) flatten(v, path, out);
    else out.set(path, v);
  }
  return out;
}

const placeholders = (text) => new Set([...String(text).matchAll(/\{\{\s*([\w.]+)[^}]*\}\}/g)].map((m) => m[1]));

/** The English key a translated key answers to: itself, or the base of a plural form. */
function englishKey(key, english) {
  if (english.has(key)) return key;
  const m = key.match(/^(.*)_(zero|one|two|few|many|other)$/);
  if (m && PLURALS.some((form) => english.has(`${m[1]}_${form}`))) return `${m[1]}_other`;
  return null;
}

for (const folder of FOLDERS) {
  const files = readdirSync(folder).filter((f) => f.endsWith(".json"));
  const present = files.map((f) => f.replace(/\.json$/, ""));
  for (const code of codes) if (!present.includes(code)) fail(`${folder}: no file for ${code}`);
  for (const code of present) if (!codes.includes(code)) fail(`${folder}/${code}.json: not a language of RIARS`);

  const parse = (code) => {
    const text = readFileSync(join(folder, `${code}.json`), "utf8");
    for (const key of repeatedKeys(text)) fail(`${folder}/${code}.json: key "${key}" appears twice`);
    try {
      return flatten(JSON.parse(text));
    } catch (e) {
      fail(`${folder}/${code}.json: ${e.message}`);
      return new Map();
    }
  };
  const english = parse("en");
  const summary = [];
  for (const code of present.filter((c) => c !== "en" && (!only || only.includes(c)))) {
    const table = parse(code);
    // Every form this language needs, for each plural key it translates.
    // (the forms a count from 0 to 1100 can take: "many" in Spanish or French is only
    // for millions written in compact form, which the interface never shows).
    const rules = new Intl.PluralRules(code);
    const forms = new Set(Array.from({ length: 1101 }, (_, n) => rules.select(n)));
    const bases = new Set([...table.keys()].map((k) => k.match(/^(.*)_(zero|one|two|few|many|other)$/)?.[1]).filter(Boolean));
    for (const base of bases) {
      if (!english.has(`${base}_other`)) continue;
      for (const form of forms) {
        if (!table.has(`${base}_${form}`)) fail(`${folder}/${code}.json: "${base}" lacks the plural form _${form}`);
      }
    }
    for (const [key, value] of table) {
      const base = englishKey(key, english);
      if (!base) {
        fail(`${folder}/${code}.json: "${key}" is not an English key`);
        continue;
      }
      if (typeof value !== "string") {
        fail(`${folder}/${code}.json: "${key}" is not text`);
        continue;
      }
      if (!value.trim()) fail(`${folder}/${code}.json: "${key}" is empty`);
      const plural = base !== key || /_(one|other)$/.test(key);
      // A plural form may use what any English form of the key uses: the Russian "one"
      // form also counts 21, so it shows {{count}} where English "one" does not.
      const want = plural
        ? new Set(["_one", "_other", ""].flatMap((f) => [...placeholders(english.get(base.replace(/_(one|other)$/, f)) ?? "")]))
        : placeholders(english.get(base));
      const got = placeholders(value);
      for (const name of got) if (!want.has(name)) fail(`${folder}/${code}.json: "${key}" has {{${name}}}, English does not`);
      // A plural form may leave out {{count}} ("one file"); anything else must keep them all.
      for (const name of want) {
        if (!got.has(name) && !(plural && name === "count")) fail(`${folder}/${code}.json: "${key}" lacks {{${name}}}`);
      }
    }
    // Plural keys count as present when any form of them is.
    const missing = [...english.keys()].filter((key) => {
      if (table.has(key)) return false;
      const m = key.match(/^(.*)_(one|other)$/);
      return !(m && PLURALS.some((form) => table.has(`${m[1]}_${form}`)));
    });
    if (missing.length) {
      summary.push(`${code} ${missing.length}`);
      if (listMissing) console.log(`${folder}/${code}.json missing: ${missing.join(", ")}`);
    }
  }
  console.log(`${folder}: ${present.length} languages${summary.length ? `; missing keys (shown in English): ${summary.join(", ")}` : ", all complete"}`);
}

if (errors) {
  console.error(`${errors} error(s)`);
  process.exit(1);
}
