/** Requests to riars-server's API (`/api/v1`), with the token of this browser; in RIARSCast,
 *  to the station's (`/api/stations/<short-name>/v1`), with the session's cookie. */
import { folderHeader } from "../../src/web/uploadFiles";
import type { Answer } from "../../src/web/uploadQueue";
import { csrf, readSession, slug } from "./hosted";

type Query = Record<string, string | number | boolean | null | undefined>;

export interface Http {
  get<T = unknown>(path: string, query?: Query): Promise<T>;
  send<T = unknown>(method: "POST" | "PUT" | "PATCH" | "DELETE", path: string, body?: unknown): Promise<T>;
}

// The simple panel (/simple) uses the same key: signing in to one signs in to both.
const KEY = "riars.token";
let token: string | null = null;
try { if (!slug) token = localStorage.getItem(KEY); } catch { /* private window: asked on every visit */ }

export const getToken = (): string | null => token;

export function setToken(next: string | null): void {
  token = next;
  try {
    if (next) localStorage.setItem(KEY, next);
    else localStorage.removeItem(KEY);
  } catch { /* kept in memory only */ }
}

/** Sent on `window` when the server refuses the token: the page asks for it again. */
export const SIGNED_OUT = "riars-signed-out";

function url(path: string, query?: Query): string {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(query ?? {})) {
    if (value !== null && value !== undefined) params.set(key, String(value));
  }
  const text = params.toString();
  return `${slug ? `/api/stations/${slug}/v1` : "/api/v1"}${path}${text ? `?${text}` : ""}`;
}

/** The text of an error answer. The interface shows errors with String(e), so they are
 *  thrown as plain strings, as Tauri does. */
function errorText(status: number, body: string): string {
  try {
    const parsed: unknown = JSON.parse(body);
    if (parsed && typeof parsed === "object" && "error" in parsed) return String(parsed.error);
  } catch { /* not JSON */ }
  return body || `HTTP ${status}`;
}

function refused(status: number): void {
  if (status === 401) window.dispatchEvent(new Event(SIGNED_OUT));
}

function ask(method: string, path: string, query?: Query, body?: unknown): Promise<Response> {
  const headers: Record<string, string> = slug ? {} : { Authorization: `Bearer ${token ?? ""}` };
  if (body !== undefined) headers["Content-Type"] = "application/json";
  if (!slug) return fetch(url(path, query), { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  if (method !== "GET") headers["X-CSRF-Token"] = csrf();
  return inTurn(() => fetch(url(path, query), { method, headers, body: body === undefined ? undefined : JSON.stringify(body) }));
}

// RIARSCast answers four requests of a user at a time (proxy.rs, `Limits`) and the console
// makes a dozen when it opens: they wait here for their turn, and one stays free for
// another page of the same user.
const AT_ONCE = 3;
const RETRIES = 5;
let running = 0;
const waiting: (() => void)[] = [];

async function inTurn(send: () => Promise<Response>): Promise<Response> {
  if (running >= AT_ONCE) await new Promise<void>((go) => waiting.push(go));
  else running += 1;
  try {
    for (let attempt = 1; ; attempt += 1) {
      const res = await send();
      // Refused before it reached the station, so it can be sent again.
      const busy = res.status === 503 && (await res.clone().text()).includes("Too many requests");
      if (!busy || attempt === RETRIES) return res;
      await new Promise((done) => setTimeout(done, 250 * attempt));
    }
  } finally {
    // The place goes to the next one waiting, or is given back.
    const next = waiting.shift();
    if (next) next();
    else running -= 1;
  }
}

/** Keep the session alive, and find out when it has ended (the console may only listen). */
export async function touchSession(): Promise<void> {
  if (await readSession() === null) window.dispatchEvent(new Event(SIGNED_OUT));
}

/** The answer, or its error thrown as text; a 401 ends the session. */
export async function checked(answer: Promise<Response>): Promise<Response> {
  const res = await answer;
  if (res.ok) return res;
  refused(res.status);
  throw errorText(res.status, await res.text());
}

async function parsed<T>(res: Response): Promise<T> {
  // Some routes answer a plain "ok", or nothing.
  const json = res.headers.get("content-type")?.startsWith("application/json");
  return (json ? await res.json() : null) as T;
}

export const http: Http = {
  get: async <T,>(path: string, query?: Query) => parsed<T>(await checked(ask("GET", path, query))),
  send: async <T,>(method: string, path: string, body?: unknown) => parsed<T>(await checked(ask(method, path, undefined, body))),
};

/** `null` when the API answers 404: the track has no cues yet, the bank is gone… */
export async function getOrNull<T = unknown>(path: string): Promise<T | null> {
  const res = await ask("GET", path);
  return res.status === 404 ? null : parsed<T>(await checked(Promise.resolve(res)));
}

/** Save a file the API makes (a CSV) through the browser; returns its size. */
export async function download(path: string, query: Query, name: string): Promise<number> {
  const blob = await (await checked(ask("GET", path, query))).blob();
  const link = document.createElement("a");
  link.href = URL.createObjectURL(blob);
  link.download = name;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 60_000);
  return blob.size;
}

/** Upload one file; XMLHttpRequest, because fetch does not report upload progress. */
export function upload(folder: string, inside: string, file: File, onProgress: (fraction: number) => void): Promise<Answer> {
  return new Promise((resolve) => {
    const xhr = new XMLHttpRequest();
    xhr.open("POST", url("/library/upload", { folder }));
    xhr.setRequestHeader("Authorization", `Bearer ${token ?? ""}`);
    xhr.setRequestHeader("X-File-Name", encodeURIComponent(file.name));
    xhr.setRequestHeader("X-Folder", folderHeader(inside));
    xhr.upload.onprogress = (e) => { if (e.lengthComputable) onProgress(e.loaded / e.total); };
    xhr.onload = () => {
      if (xhr.status === 201) { resolve({ status: xhr.status, body: {} }); return; }
      refused(xhr.status);
      resolve({ status: xhr.status, body: { error: errorText(xhr.status, xhr.responseText) } });
    };
    xhr.onerror = () => resolve({ status: 0, body: { error: "The upload was interrupted" } });
    xhr.send(file);
  });
}
