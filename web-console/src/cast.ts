/** Commands that RIARSCast answers itself and not the station (docs/riarscast-console.md):
 *  the user's stations, the remote DJ and the upload, with its quota per station. */
import i18n from "i18next";
import type { Args } from "./commands";
import { csrf, slug } from "./hosted";
import { checked, http } from "./http";
import { folderHeader } from "../../src/web/uploadFiles";
import type { Answer } from "../../src/web/uploadQueue";

/** `folder` as RIARSCast wants it: inside the station's music, with no more of the disk. */
async function insideMedia(folder: string): Promise<string> {
  const roots = await http.get<{ path: string }[]>("/fs/roots");
  const root = roots.find((r) => folder === r.path || /^[\\/]/.test(folder.slice(r.path.length)) && folder.startsWith(r.path));
  return root ? folder.slice(root.path.length).split(/[\\/]/).filter(Boolean).join("/") : "";
}

async function ask<T>(method: "GET" | "POST" | "PUT" | "DELETE", path: string, body?: BodyInit): Promise<T> {
  const headers: Record<string, string> = method === "GET" ? {} : { "X-CSRF-Token": csrf() };
  const res = await checked(fetch(path, { method, headers, body }));
  const text = await res.text();
  return (text ? JSON.parse(text) : null) as T;
}

/** Whether the station added it to its library. XMLHttpRequest, for the progress. */
function upload(folder: string, file: File, onProgress: (fraction: number) => void): Promise<Answer> {
  return new Promise((resolve) => {
    const xhr = new XMLHttpRequest();
    xhr.open("POST", `/api/stations/${slug}/upload`);
    xhr.setRequestHeader("X-CSRF-Token", csrf());
    xhr.setRequestHeader("X-File-Name", encodeURIComponent(file.name));
    xhr.setRequestHeader("X-Folder", folderHeader(folder));
    xhr.setRequestHeader("Content-Type", "application/octet-stream");
    xhr.upload.onprogress = (e) => { if (e.lengthComputable) onProgress(e.loaded / e.total); };
    xhr.onload = () => {
      let body: Record<string, unknown> = {};
      try { body = JSON.parse(xhr.responseText) as Record<string, unknown>; } catch { /* not JSON */ }
      if (xhr.status === 201) { resolve({ status: xhr.status, body }); return; }
      const known: Record<number, string> = {
        400: "web.upload.rejected", 413: "web.upload.too_large", 422: "web.upload.not_audio", 507: "cast.quota",
      };
      const key = known[xhr.status];
      const error = key ? i18n.t(key) : typeof body.error === "string" ? body.error : `HTTP ${xhr.status}`;
      resolve({ status: xhr.status, body: { ...body, error } });
    };
    xhr.onerror = () => resolve({ status: 0, body: { error: i18n.t("web.lost") } });
    xhr.send(file);
  });
}

/** A new DJ password, with the account's one. Here a 401 can be a wrong password, and then
 *  the session is still good. */
async function newDjPassword(current: string): Promise<unknown> {
  const headers = { "X-CSRF-Token": csrf(), "Content-Type": "application/json" };
  const res = await fetch("/api/account/dj", { method: "POST", headers, body: JSON.stringify({ current }) });
  if (res.status === 401) {
    const body = await res.clone().json().catch(() => null) as { error?: unknown } | null;
    if (body?.error === "Incorrect password") throw i18n.t("cast.dj.wrongCurrent");
  }
  if (res.status === 429) throw i18n.t("cast.dj.wait", { seconds: res.headers.get("Retry-After") ?? 1 });
  if (res.status === 503) throw i18n.t("cast.dj.busy");
  return (await checked(Promise.resolve(res))).json();
}

export const castCommands: Record<string, (args: Args) => Promise<unknown>> = {
  cast_stations: () => ask("GET", "/api/stations"),
  cast_dj: () => ask("GET", `/api/stations/${slug}/dj`),
  cast_dj_login: () => ask("GET", "/api/account/dj"),
  cast_dj_new: (args) => newDjPassword(args.current as string),
  cast_dj_remove: () => ask("DELETE", "/api/account/dj"),
  cast_page: () => ask("GET", `/listen/${slug}/now`),
  cast_page_save: (args) => ask("PUT", `/api/stations/${slug}/page`, JSON.stringify(args)),
  cast_logo: (args) => ask("PUT", `/api/stations/${slug}/logo`, args.png as Blob),
  cast_logo_remove: () => ask("DELETE", `/api/stations/${slug}/logo`),
  library_upload: async (args) => {
    const folder = [await insideMedia(args.folder as string), args.inside as string].filter(Boolean).join("/");
    return upload(folder, args.file as File, args.progress as (fraction: number) => void);
  },
};
