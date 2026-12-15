/** Requests to riars-server's API (`/api/v1`), with the token of this browser. */

type Query = Record<string, string | number | boolean | null | undefined>;

export interface Http {
  get<T = unknown>(path: string, query?: Query): Promise<T>;
  send<T = unknown>(method: "POST" | "PUT" | "PATCH" | "DELETE", path: string, body?: unknown): Promise<T>;
}

// The simple panel (/simple) uses the same key: signing in to one signs in to both.
const KEY = "riars.token";
let token: string | null = null;
try { token = localStorage.getItem(KEY); } catch { /* private window: asked on every visit */ }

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
  return `/api/v1${path}${text ? `?${text}` : ""}`;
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
  const headers: Record<string, string> = { Authorization: `Bearer ${token ?? ""}` };
  if (body !== undefined) headers["Content-Type"] = "application/json";
  return fetch(url(path, query), { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
}

async function checked(answer: Promise<Response>): Promise<Response> {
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
export function upload(folder: string, file: File, onProgress: (fraction: number) => void): Promise<unknown> {
  return new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    xhr.open("POST", url("/library/upload", { folder }));
    xhr.setRequestHeader("Authorization", `Bearer ${token ?? ""}`);
    xhr.setRequestHeader("X-File-Name", encodeURIComponent(file.name));
    xhr.upload.onprogress = (e) => { if (e.lengthComputable) onProgress(e.loaded / e.total); };
    xhr.onload = () => {
      if (xhr.status === 201) { resolve(null); return; }
      refused(xhr.status);
      reject(errorText(xhr.status, xhr.responseText));
    };
    xhr.onerror = () => reject("The upload was interrupted");
    xhr.send(file);
  });
}
