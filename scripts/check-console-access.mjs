#!/usr/bin/env node
// Checks web-console/src/access.ts, which says what each command of the console needs in
// RIARSCast, against the two sources: the requests in web-console/src/commands.ts and
// RIARSCast's route table (crates/riarscast/src/authz/routes.rs).
import { readFileSync } from "node:fs";

const read = (path) => readFileSync(path, "utf8").replaceAll("\r\n", "\n");
let errors = 0;
const fail = (message) => { errors += 1; console.error(`error: ${message}`); };

const routes = [...read("crates/riarscast/src/authz/routes.rs").matchAll(/^ {4}\("([A-Z]+)", "\/api\/v1([^"]*)", ([A-Z]+)\),$/gm)]
  .map(([, method, path, rule]) => ({ method, parts: path.split("/"), rule: rule === "HIDDEN" ? "none" : rule.toLowerCase() }));
if (routes.length < 100) fail(`only ${routes.length} routes read from routes.rs`);

/** As axum: a fixed part wins over a parameter. */
function ruleOf(method, path) {
  const parts = path.split("/");
  const score = (route) => route.parts.map((part) => (part.startsWith("{") ? 0 : 1)).join("");
  return routes
    .filter((r) => r.method === method && r.parts.length === parts.length
      && r.parts.every((part, i) => (part.startsWith("{") ? parts[i] === "*" : part === parts[i])))
    .sort((a, b) => score(b).localeCompare(score(a)))[0]?.rule;
}

const access = read("web-console/src/access.ts");
const table = new Map();
const body = access.slice(access.indexOf("const NEEDS"), access.indexOf("\n};"));
for (const [, need, , long, short] of body.matchAll(/^ {2}(\w+): (`([^`]*)`|"([^"]*)"),$/gm)) {
  for (const name of (long ?? short).trim().split(/\s+/)) {
    if (table.has(name)) fail(`${name} is twice in access.ts`);
    table.set(name, need);
  }
}
table.set("automation_export_csv", "view");

const source = read("web-console/src/commands.ts");
const start = source.indexOf("export const commands");
const found = [...source.slice(start).matchAll(/^ {2}([a-z]\w*): /gm)];
let requests = 0;
found.forEach((match, i) => {
  const name = match[1];
  const code = source.slice(start + match.index, start + (found[i + 1]?.index ?? source.length));
  const need = table.get(name);
  table.delete(name);
  if (!need) { fail(`${name} is not in access.ts`); return; }
  if (name === "automation_export_csv") return; // its file name is made when it runs
  const calls = [...code.matchAll(/(?:http\s*\.\s*(get|send)|(getOrNull|upload))(?:<(?:[^<>]|<[^<>]*>)*>)?\(\s*(?:"([A-Z]+)",\s*)?([`"])(.*?)\4/gs)]
    .map(([, get, other, method, , path]) => [get === "send" ? method : other === "upload" ? "POST" : "GET",
      path.replace(/\$\{(?:[^{}]|\{[^{}]*\})*\}/g, "*").split("?")[0]]);
  if (name === "library_upload") calls.push(["POST", "/library/upload"]);
  const rules = new Set(calls.map(([method, path]) => {
    requests += 1;
    const rule = ruleOf(method, path);
    if (!rule) fail(`${name}: RIARSCast has no route for ${method} ${path}`);
    return rule;
  }));
  if (calls.length === 0 && !["set_locale", "live_mic_open", "live_mic_close"].includes(name)) fail(`${name}: no request found`);
  // Reading first is fine: every role may.
  if (rules.size > 1) rules.delete("view");
  if (rules.size > 1) fail(`${name} needs several permissions: ${[...rules].join(", ")}`);
  const [rule = "view"] = rules;
  if (rule !== need) fail(`${name} needs ${rule}, and access.ts says ${need}`);
});
for (const name of table.keys()) fail(`${name} is in access.ts and not in commands.ts`);

console.log(`${found.length} commands, ${requests} requests, ${errors} errors`);
process.exit(errors ? 1 : 0);
