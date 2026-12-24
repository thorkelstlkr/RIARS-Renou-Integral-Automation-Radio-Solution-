export class ApiError extends Error {
  constructor(public status: number, message: string, public retryAfter?: number) {
    super(message);
    this.name = "ApiError";
  }
}

export interface Session {
  username: string;
  is_admin: boolean;
  csrf: string;
  /** The stations' console is served at `/station/<short-name>`. */
  console: boolean;
}

/** A role's name: `admin` for a global administrator, a built-in role or a custom one. */
export type Role = string;

/** The roles every server has; their names are translated (`roles.<name>`), custom ones are not. */
export const BUILTIN_ROLES = ["admin", "manager", "viewer", "dj"];

/** What a user may do in a station, as `GET /api/stations` says (docs/riarscast-2b.md). */
export type Permission =
  | "view"
  | "playback"
  | "playlists"
  | "library"
  | "automation"
  | "schedule"
  | "ads"
  | "rds"
  | "upload"
  | "users"
  | "dj"
  | "podcasts";

export interface Station {
  slug: string;
  name: string;
  lang: string;
  enabled: boolean;
  running: boolean;
  role: Role;
  permissions: Permission[];
}

export type PlaybackState = "Stopped" | "Playing" | "Paused";

export interface EngineState {
  state: PlaybackState;
  volume: number;
  current_track: string | null;
  position_ms: number;
  duration_ms: number;
  dead_air: boolean;
  /** What a remote DJ now on air plays. */
  remote_dj: string | null;
  /** A DJ is connected but the station keeps the air. */
  dj_held_back: boolean;
}

export interface PlaylistItem {
  title: string;
  artist: string | null;
  duration_ms: number;
}

export interface Playlist {
  items: PlaylistItem[];
  current_index: number | null;
}

export interface StationUser {
  username: string;
  role: Role;
}

/** A role as `GET /api/roles` gives it; `users` only for administrators. */
export interface RoleInfo {
  name: string;
  builtin: boolean;
  permissions: Permission[];
  users: number | null;
}

let csrf = "";
let onUnauthorized: (() => void) | null = null;

export function setCsrf(token: string): void {
  csrf = token;
}

export function setUnauthorizedHandler(handler: (() => void) | null): void {
  onUnauthorized = handler;
}

async function request(method: "GET" | "POST" | "PUT" | "DELETE", path: string, body?: unknown): Promise<Response> {
  const headers: Record<string, string> = {};
  if (body !== undefined) headers["Content-Type"] = "application/json";
  if (method !== "GET" && csrf) headers["X-CSRF-Token"] = csrf;

  const response = await fetch(path, {
    method,
    credentials: "same-origin",
    headers,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  });

  if (response.ok) return response;

  let message = response.statusText;
  try {
    const parsed = (await response.json()) as { error?: unknown };
    if (typeof parsed.error === "string") message = parsed.error;
  } catch {
    /* not JSON */
  }

  const retryHeader = response.headers.get("Retry-After");
  const retry = retryHeader === null ? undefined : Number(retryHeader);

  // A wrong current password is a 401 too, but then the session is still good.
  const checksPassword =
    method === "POST" && ["/api/account/password", "/api/account/totp", "/api/account/keys", "/api/account/dj", "/api/backup"].includes(path) &&
    message !== "Not signed in";
  if (response.status === 401 && onUnauthorized && !checksPassword) onUnauthorized();

  throw new ApiError(response.status, message, Number.isFinite(retry) ? retry : undefined);
}

export async function api<T>(
  method: "GET" | "POST" | "PUT" | "DELETE",
  path: string,
  body?: unknown,
): Promise<T | undefined> {
  const text = await (await request(method, path, body)).text();
  return text ? (JSON.parse(text) as T) : undefined;
}

/** A `POST` that answers with a file. */
export async function download(path: string, body: unknown): Promise<Blob> {
  return (await request("POST", path, body)).blob();
}

/** A file to `path`, with its progress from 0 to 1. Resolves with status 0 on a network error. */
export function sendFile(method: "POST" | "PUT", path: string, file: Blob, headers: Record<string, string>, onProgress: (fraction: number) => void): Promise<{ status: number; body: Record<string, unknown> }> {
  return new Promise((resolve) => {
    const request = new XMLHttpRequest();
    request.open(method, path);
    request.withCredentials = true;
    request.setRequestHeader("X-CSRF-Token", csrf);
    request.setRequestHeader("Content-Type", "application/octet-stream");
    for (const [name, value] of Object.entries(headers)) request.setRequestHeader(name, value);
    request.upload.onprogress = (event) => {
      if (event.lengthComputable) onProgress(event.loaded / event.total);
    };
    request.onload = () => {
      let body: Record<string, unknown> = {};
      try {
        body = JSON.parse(request.responseText) as Record<string, unknown>;
      } catch {
        /* not JSON */
      }
      resolve({ status: request.status, body });
    };
    request.onerror = () => resolve({ status: 0, body: {} });
    request.send(file);
  });
}

export function eventsUrl(slug: string): string {
  const scheme = location.protocol === "https:" ? "wss" : "ws";
  return `${scheme}://${location.host}/api/stations/${encodeURIComponent(slug)}/ws/events`;
}
